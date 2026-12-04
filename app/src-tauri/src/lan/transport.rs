use super::*;
use axum::{
    extract::{
        ws::{Message, WebSocket},
        ConnectInfo, State, WebSocketUpgrade,
    },
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use trm_app_protocol::lan::{
    devices::{validate_device, DeviceKind},
    web::{check_origin, set_cookie, verify_csrf},
};

#[derive(Clone)]
pub struct HttpState {
    pub lan: Arc<Lan>,
    pub origin: String,
    pub stop: watch::Receiver<bool>,
}

pub fn shutdown_grace() -> Duration {
    Duration::from_secs(crate::config::positive_limit(
        "GSV_LAN_SHUTDOWN_GRACE_SECS",
        3,
    ))
}

/// Same-origin HTTP transport; pairing and request authorization are unchanged.
pub async fn serve(
    listener: tokio::net::TcpListener,
    router: Router,
    mut stop: watch::Receiver<bool>,
) -> std::io::Result<()> {
    axum::serve(
        listener,
        router.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(async move {
        if !*stop.borrow() {
            let _ = stop.changed().await;
        }
    })
    .await
}

pub fn router(lan: Arc<Lan>, origin: String, stop: watch::Receiver<bool>) -> Router {
    Router::new()
        .route("/lan/pair", post(pair))
        .route("/lan/session", get(session))
        .route("/lan/control", post(control))
        .route("/lan/rpc", post(rpc_request))
        .route("/lan/events", get(events))
        .route("/lan/upload", post(files::upload))
        .route("/lan/file/{*path}", get(files::file))
        .route("/lan/download/{*path}", get(files::download))
        .route("/lan/{*path}", get(|| async { Error::code("not_found") }))
        .fallback(files::frontend)
        .layer(axum::extract::DefaultBodyLimit::max(4 * 1024 * 1024))
        .with_state(HttpState { lan, origin, stop })
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let status = match self.code.as_str() {
            "unauthorized" => StatusCode::UNAUTHORIZED,
            "rate_limited" => StatusCode::TOO_MANY_REQUESTS,
            "control_busy" | "control_lost" | "conflict" | "resource_busy" | "request_conflict" => {
                StatusCode::CONFLICT
            }
            "invalid_path" | "invalid_request" | "invalid_invite" => StatusCode::BAD_REQUEST,
            "not_found" => StatusCode::NOT_FOUND,
            "upload_too_large" => StatusCode::PAYLOAD_TOO_LARGE,
            "storage_failed" | "command_failed" => StatusCode::INTERNAL_SERVER_ERROR,
            _ => StatusCode::FORBIDDEN,
        };
        (
            status,
            [(header::CACHE_CONTROL, "no-store")],
            Json(json!({"error":self})),
        )
            .into_response()
    }
}
pub fn text<'a>(headers: &'a HeaderMap, key: &str) -> Option<&'a str> {
    let mut values = headers.get_all(key).iter();
    let value = values.next()?.to_str().ok()?;
    values.next().is_none().then_some(value)
}
pub fn cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let mut cookies = headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|h| h.to_str().ok())
        .flat_map(|s| s.split(';'))
        .filter_map(|p| p.trim().split_once('='))
        .filter_map(|(k, v)| (k == name).then_some(v));
    let token = cookies.next()?;
    cookies.next().is_none().then_some(token)
}
impl HttpState {
    pub fn origin(&self, headers: &HeaderMap) -> Result<()> {
        check_origin(
            text(headers, "host").unwrap_or(""),
            text(headers, "origin"),
            &[&self.origin],
        )
        .map_err(Into::into)
    }
    pub fn auth(&self, headers: &HeaderMap) -> Result<Arc<Session>> {
        if *self.stop.borrow() || self.lan.stopping.load(Ordering::Acquire) {
            return Err(Error::code("server_stopped"));
        }
        // Host is checked even for reads; Origin is required separately for browser writes/WS.
        check_origin(
            text(headers, "host").unwrap_or(""),
            Some(&self.origin),
            &[&self.origin],
        )?;
        let token = cookie(headers, &self.lan.cookie).ok_or_else(|| Error::code("unauthorized"))?;
        let caller = self
            .lan
            .devices
            .authorize(token)
            .ok_or_else(|| Error::code("unauthorized"))?;
        self.lan.devices.touch(&caller.device_id)?;
        self.lan.session(&caller.device_id)
    }
    pub fn write(&self, headers: &HeaderMap, session: &Session) -> Result<()> {
        self.origin(headers)?;
        verify_csrf(&session.csrf, text(headers, "x-trm-csrf"))?;
        self.lan
            .writes
            .check(&session.holder.device_id)
            .map_err(|_| Error::code("rate_limited"))?;
        Ok(())
    }
}

#[derive(Deserialize)]
struct Pair {
    ticket: Option<String>,
    code: Option<String>,
    name: String,
}
async fn pair(
    State(state): State<HttpState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    input: std::result::Result<Json<Pair>, axum::extract::rejection::JsonRejection>,
) -> Result<Response> {
    state
        .origin(&headers)
        .map_err(|_| Error::code("invalid_invite"))?;
    if *state.stop.borrow() {
        return Err(Error::code("invalid_invite"));
    }
    let Json(input) = input.map_err(|_| Error::code("invalid_invite"))?;
    let id = random_id().map_err(|_| Error::code("invalid_invite"))?;
    validate_device(&id, &input.name).map_err(|_| Error::code("invalid_invite"))?;
    let source = peer.ip().to_string();
    let proof = match (input.ticket, input.code) {
        (Some(t), None) => state.lan.invites.redeem_ticket(&t, &source),
        (None, Some(c)) => state.lan.invites.redeem_code(&c, &source),
        _ => return Err(Error::code("invalid_invite")),
    }
    .map_err(|e| Error::from(e.code()))?;
    let lan = state.lan.clone();
    let credential = tokio::task::spawn_blocking(move || {
        lan.devices
            .pair(proof, &id, &input.name, DeviceKind::Browser)
    })
    .await
    .map_err(|_| Error::code("invalid_invite"))?
    .map_err(|error| {
        crate::logging::shell_log!("LAN pairing: {error}");
        Error::code("invalid_invite")
    })?;
    let header = set_cookie(&state.lan.cookie, &credential.token, false)
        .map_err(|_| Error::code("invalid_invite"))?;
    state.lan.local_changed();
    Ok((
        [
            (header::SET_COOKIE, header),
            (header::CACHE_CONTROL, "no-store".into()),
        ],
        Json(json!({"device":{"id":credential.device.id,"name":credential.device.name}})),
    )
        .into_response())
}
async fn session(State(state): State<HttpState>, headers: HeaderMap) -> Result<Response> {
    let session = state.auth(&headers)?;
    let device = state
        .lan
        .devices
        .list()
        .into_iter()
        .find(|d| d.id == session.holder.device_id)
        .ok_or_else(|| Error::code("unauthorized"))?;
    let body = json!({
        "device": { "id": device.id, "name": device.name },
        "csrf": session.csrf.token(),
        "instance": state.lan.devices.instance(),
        "bootId": state.lan.boot_id,
        "control": state.lan.control(Some(&session)),
    });
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(body)).into_response())
}
#[derive(Deserialize)]
struct ControlRequest {
    action: String,
    #[serde(default)]
    takeover: bool,
    lease: Option<String>,
}
async fn control(
    State(state): State<HttpState>,
    headers: HeaderMap,
    input: std::result::Result<Json<ControlRequest>, axum::extract::rejection::JsonRejection>,
) -> Result<Json<Value>> {
    let session = state.auth(&headers)?;
    state.write(&headers, &session)?;
    let Json(input) = input.map_err(|_| Error::code("invalid_request"))?;
    // Renewal does not change ownership and must remain available during a large
    // import/export. Acquiring or releasing ownership shares the mutation sequence.
    let _gate = if input.action == "renew" {
        None
    } else {
        Some(state.lan.execute.lock().await)
    };
    state.auth(&headers)?;
    match input.action.as_str() {
        "acquire" => {
            let active = state
                .lan
                .leases
                .acquire(session.holder.clone(), input.takeover)
                .map_err(|e| Error::from(e.code()))?;
            *session.lease.lock().unwrap() = Some(active.clone());
            state
                .lan
                .generation
                .fetch_max(active.generation, Ordering::Relaxed);
        }
        "renew" | "release" => {
            state.lan.check_lease(&session)?;
            let bound = session.lease.lock().unwrap().clone().unwrap();
            if input.lease.as_deref() != Some(bound.id.as_str()) {
                return Err(Error::code("control_lost"));
            }
            if input.action == "renew" {
                let next = state
                    .lan
                    .leases
                    .renew(&bound.id)
                    .map_err(|e| Error::from(e.code()))?;
                *session.lease.lock().unwrap() = Some(next);
            } else {
                state
                    .lan
                    .leases
                    .release(&bound.id)
                    .map_err(|e| Error::from(e.code()))?;
                *session.lease.lock().unwrap() = None;
            }
        }
        _ => return Err(Error::code("invalid_request")),
    }
    Ok(Json(state.lan.control(Some(&session))))
}

async fn rpc_request(
    State(state): State<HttpState>,
    headers: HeaderMap,
    input: std::result::Result<Json<rpc::Request>, axum::extract::rejection::JsonRejection>,
) -> Result<Json<Value>> {
    let session = state.auth(&headers)?;
    let device_id = session.holder.device_id.clone();
    let result = match input {
        Ok(Json(input)) => rpc::invoke(state.clone(), headers, session, input).await,
        Err(_) => Err(Error::code("invalid_request")),
    };
    let mut body = match result {
        Ok(result) => json!({"ok":true,"result":result}),
        Err(error) => json!({"ok":false,"error":error}),
    };
    // Covers nested diagnostic fields as well as successful results.
    state.lan.resources.encode_value(&mut body, &device_id);
    Ok(Json(body))
}

async fn events(
    State(state): State<HttpState>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Result<Response> {
    let session = state.auth(&headers)?;
    state.origin(&headers)?;
    let receiver = state.lan.events.subscribe();
    Ok(ws
        .max_message_size(1024)
        .on_upgrade(move |socket| socket_loop(state, session, receiver, socket)))
}
async fn socket_loop(
    state: HttpState,
    session: Arc<Session>,
    mut events: broadcast::Receiver<Event>,
    mut socket: WebSocket,
) {
    session.connected.fetch_add(1, Ordering::Relaxed);
    state.lan.local_changed();
    let mut stop = state.stop.clone();
    let initial = Event {
        name: "control.changed".into(),
        payload: Value::Null,
        seq: state.lan.seq.load(Ordering::SeqCst),
    };
    let _ = send_event(&state, &session, &mut socket, initial).await;
    loop {
        tokio::select! {
            _ = stop.changed() => {
                let event = Event {
                    name: "server.stopping".into(),
                    payload: Value::Null,
                    seq: state.lan.seq.fetch_add(1, Ordering::SeqCst) + 1,
                };
                let _ = send_event(&state, &session, &mut socket, event).await;
                break;
            }
            incoming = socket.recv() => match incoming {
                Some(Ok(Message::Ping(data))) => {
                    if socket.send(Message::Pong(data)).await.is_err() {
                        break;
                    }
                }
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                _ => {}
            },
            // A lagged receiver ends the socket: the page reconnects and fetches a
            // snapshot, so state changes are never skipped silently.
            event = events.recv() => match event {
                Ok(event) => {
                    if !forward_event(&state, &session, &mut socket, event).await {
                        break;
                    }
                }
                Err(_) => break,
            },
        }
    }
    let _ = socket.send(Message::Close(None)).await;
    session.connected.fetch_sub(1, Ordering::Relaxed);
    state.lan.local_changed();
}
async fn send_event(
    state: &HttpState,
    session: &Session,
    socket: &mut WebSocket,
    mut event: Event,
) -> std::result::Result<(), axum::Error> {
    if event.name == "control.changed" {
        event.payload = state.lan.control(Some(session));
    }
    if event.name == "config-changed" {
        rpc::filter_config_event(&mut event.payload);
    }
    if event.name.starts_with("synth-")
        && event.payload["owner"]
            .as_str()
            .is_some_and(|owner| owner.starts_with(&format!("lan:{}:", session.holder.device_id)))
    {
        // Existing synthesis UI uses null owner for its own task; keep that wire semantic.
        event.payload["owner"] = Value::Null;
    }
    state
        .lan
        .resources
        .encode_value(&mut event.payload, &session.holder.device_id);
    let message = json!({
        "event": event.name,
        "payload": event.payload,
        "seq": event.seq,
        "bootId": state.lan.boot_id,
    });
    socket.send(Message::Text(message.to_string().into())).await
}

/// Sends one broadcast event to this device. Returns false when the socket should close:
/// the device was revoked, the server is stopping, or sending failed.
async fn forward_event(
    state: &HttpState,
    session: &Session,
    socket: &mut WebSocket,
    event: Event,
) -> bool {
    let device_id = &session.holder.device_id;
    if event.name == "device.revoked" {
        return event.payload.as_str() != Some(device_id);
    }
    if !state.lan.devices.list().iter().any(|d| &d.id == device_id) {
        return false;
    }
    let stopping = event.name == "server.stopping";
    send_event(state, session, socket, event).await.is_ok() && !stopping
}
