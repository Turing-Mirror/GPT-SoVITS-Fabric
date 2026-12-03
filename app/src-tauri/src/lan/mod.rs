//! In-process browser host. Pairing and authorization belong to trm-app-protocol.
mod files;
mod resources;
mod rpc;
#[cfg(test)]
mod tests;
mod transport;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    net::{IpAddr, SocketAddr},
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tauri::{AppHandle, Emitter, Listener, Manager};
use tokio::sync::{broadcast, watch};
use trm_app_protocol::lan::{
    devices::DeviceStore,
    invite::InviteManager,
    lease::{ControlCaller, Holder, Lease, LeaseManager},
    limit::{LimitConfig, RateLimiter},
    web::{cookie_name, CsrfSession},
    tls::TlsIdentity,
    ErrorCode,
};

pub type Result<T> = std::result::Result<T, Error>;
pub const DEFAULT_PORT: u16 = 9890;
pub const EVENTS: &[&str] = &[
    "train-progress",
    "train-queue",
    "roles-changed",
    "config-changed",
    "store-progress",
    "annot-progress",
    "annot-error",
    "synth-chunk",
    "synth-done",
    "synth-error",
    "separate-progress",
    "extra-progress",
];

#[derive(Clone, Debug, Serialize)]
pub struct Error {
    pub code: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diagnostic: Option<Value>,
}
impl Error {
    pub fn code(code: &str) -> Self {
        Self {
            code: code.into(),
            message: None,
            diagnostic: None,
        }
    }
    pub fn io(e: std::io::Error) -> Self {
        crate::logging::shell_log!("LAN storage: {e}");
        Self::code("storage_failed")
    }
    pub fn command(cmd: &str, message: String) -> Self {
        let e = crate::diagnostics::CommandError::new(cmd, message);
        Self {
            code: "command_failed".into(),
            message: Some(e.message),
            diagnostic: Some(json!(e.diagnostic)),
        }
    }
}
impl From<ErrorCode> for Error {
    fn from(e: ErrorCode) -> Self {
        Self::code(&e.to_string())
    }
}
impl From<trm_app_protocol::lan::LanError> for Error {
    fn from(e: trm_app_protocol::lan::LanError) -> Self {
        crate::logging::shell_log!("LAN protocol: {e}");
        e.code.into()
    }
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.code)
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Settings {
    pub enabled: bool,
    pub address: String,
    pub port: u16,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: false,
            address: String::new(),
            port: DEFAULT_PORT,
        }
    }
}

pub struct Session {
    pub holder: Holder,
    pub csrf: CsrfSession,
    pub lease: Mutex<Option<Lease>>,
    pub connected: AtomicU64,
    // First observed revision survives background polling until save/conflict.
    pub revisions: Mutex<HashMap<String, String>>,
}

#[derive(Clone)]
pub struct Event {
    pub name: String,
    pub payload: Value,
    pub seq: u64,
}
pub struct Lan {
    pub tls: TlsIdentity,
    pub root: PathBuf,
    pub app: Option<AppHandle>,
    pub frontend: PathBuf,
    pub devices: DeviceStore,
    pub invites: InviteManager,
    pub leases: LeaseManager,
    pub resources: resources::Resources,
    pub cookie: String,
    pub boot_id: String,
    pub sessions: Mutex<HashMap<String, Arc<Session>>>,
    pub writes: RateLimiter,
    pub uploads: RateLimiter,
    pub events: broadcast::Sender<Event>,
    pub seq: AtomicU64,
    pub generation: AtomicU64,
    pub active_jobs: AtomicU64,
    pub stopping: AtomicBool,
    // Control transitions, revocation and business admission share this sequence.
    pub execute: Arc<tokio::sync::Mutex<()>>,
    pub requests: Mutex<HashMap<String, rpc::RequestRecord>>,
    pub settings: Mutex<Settings>,
    pub error: Mutex<Option<String>>,
    listener: tokio::sync::Mutex<Option<Running>>,
}
struct Running {
    stop: watch::Sender<bool>,
    task: tokio::task::JoinHandle<()>,
}
pub struct Initialized(pub Result<Arc<Lan>>);

pub fn random_id() -> Result<String> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(|_| Error::code("storage_failed"))?;
    Ok(hex::encode(bytes))
}

impl Lan {
    pub fn open(root: PathBuf, frontend: PathBuf, app: Option<AppHandle>) -> Result<Arc<Self>> {
        let private = crate::paths::user_data(&root).join("lan");
        let resources = resources::Resources::open(&root)?;
        let devices = DeviceStore::open(private.join("devices.json"))?;
        let tls = TlsIdentity::open(private.join("tls-identity.json"))?;
        let invites = InviteManager::new(devices.instance());
        let cookie = cookie_name("gsv", &devices.instance())?;
        let settings = match std::fs::read(private.join("settings.json")) {
            Ok(bytes) => {
                serde_json::from_slice(&bytes).map_err(|_| Error::code("storage_failed"))?
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Settings::default(),
            Err(e) => return Err(Error::io(e)),
        };
        let (events, _) = broadcast::channel(256);
        Ok(Arc::new(Self {
            tls,
            root,
            app,
            frontend,
            devices,
            invites,
            leases: LeaseManager::default(),
            resources,
            cookie,
            boot_id: random_id()?,
            sessions: Mutex::new(HashMap::new()),
            writes: RateLimiter::new(LimitConfig {
                capacity: 120,
                refill_per_second: 20.0,
                ..Default::default()
            })
            .expect("valid write rate"),
            uploads: RateLimiter::new(LimitConfig {
                capacity: 12,
                refill_per_second: 1.0,
                ..Default::default()
            })
            .expect("valid upload rate"),
            events,
            seq: AtomicU64::new(0),
            generation: AtomicU64::new(0),
            active_jobs: AtomicU64::new(0),
            stopping: AtomicBool::new(false),
            execute: Arc::new(tokio::sync::Mutex::new(())),
            requests: Mutex::new(HashMap::new()),
            settings: Mutex::new(settings),
            error: Mutex::new(None),
            listener: tokio::sync::Mutex::new(None),
        }))
    }

    pub fn session(&self, id: &str) -> Result<Arc<Session>> {
        let mut sessions = self.sessions.lock().unwrap();
        if let Some(session) = sessions.get(id) {
            return Ok(session.clone());
        }
        let session = Arc::new(Session {
            holder: Holder {
                device_id: id.into(),
                session_id: random_id()?,
            },
            csrf: CsrfSession::new()?,
            lease: Mutex::new(None),
            connected: AtomicU64::new(0),
            revisions: Mutex::new(HashMap::new()),
        });
        sessions.insert(id.into(), session.clone());
        Ok(session)
    }

    pub fn check_lease(&self, session: &Session) -> Result<()> {
        let lease = session.lease.lock().unwrap();
        let lease = lease
            .as_ref()
            .ok_or_else(|| Error::code("control_required"))?;
        self.leases
            .check_caller(ControlCaller::Remote {
                holder: &session.holder,
                lease_id: &lease.id,
                generation: lease.generation,
            })
            .map_err(|e| e.code().into())
    }

    pub fn control(&self, session: Option<&Session>) -> Value {
        let active = self.leases.current();
        let Some(active) = active else {
            return json!({"holder":null,"mine":false,"generation":self.generation.load(Ordering::Relaxed)});
        };
        self.generation
            .fetch_max(active.lease.generation, Ordering::Relaxed);
        let mine = session.is_some_and(|s| s.holder == active.holder);
        let name = self
            .devices
            .list()
            .into_iter()
            .find(|d| d.id == active.holder.device_id)
            .map(|d| d.name)
            .unwrap_or_default();
        let mut value = json!({"holder":{"id":active.holder.device_id,"name":name,"local":false},
            "mine":mine,"generation":active.lease.generation,"expiresAt":active.lease.expires_at});
        if mine {
            value["lease"] = json!(active.lease.id);
        }
        value
    }

    pub fn publish(&self, name: &str, payload: Value) {
        let seq = self.seq.fetch_add(1, Ordering::SeqCst) + 1;
        let _ = self.events.send(Event {
            name: name.into(),
            payload,
            seq,
        });
    }

    pub fn emit(&self, name: &str, payload: Value) {
        if let Some(app) = &self.app {
            let _ = app.emit(name, &payload);
        } else {
            self.publish(name, payload);
        }
    }

    pub fn device_list(&self) -> Value {
        let sessions = self.sessions.lock().unwrap();
        json!(self
            .devices
            .list()
            .into_iter()
            .map(|d| json!({"id":d.id,"name":d.name,"kind":d.kind,
            "pairedAt":d.paired_at,"lastSeen":d.last_seen,
            "online":sessions.get(&d.id).is_some_and(|s| s.connected.load(Ordering::Relaxed)>0)}))
            .collect::<Vec<_>>())
    }

    pub fn status(&self) -> Value {
        let settings = self.settings.lock().unwrap().clone();
        let mut result = json!(settings);
        use sha2::{Digest, Sha256};
        result["tls"] = json!({
            "fingerprint": self.tls.fingerprint(),
            "certificateSha256": hex::encode(Sha256::digest(self.tls.ca_certificate().as_ref())),
        });
        result["addresses"] = json!(addresses());
        if settings.enabled && !settings.address.is_empty() {
            result["url"] = json!(origin(&settings.address, settings.port));
        }
        if let Some(error) = &*self.error.lock().unwrap() {
            result["error"] = json!(error);
        }
        result
    }

    pub fn invite(&self) -> Result<Value> {
        let s = self.settings.lock().unwrap();
        if !s.enabled || self.stopping.load(Ordering::Acquire) {
            return Err(Error::code("server_stopped"));
        }
        let fingerprint = self.tls.fingerprint();
        let invite = self.invites.create(Some(fingerprint.clone()))?;
        let mut fragment = url::form_urlencoded::Serializer::new(String::new());
        fragment.append_pair("pair", &invite.ticket).append_pair("ca", &fingerprint.base64);
        let url = format!("{}/#{}", origin(&s.address, s.port), fragment.finish());
        let qr = qrcode::QrCode::new(url.as_bytes())
            .map(|c| {
                c.render::<qrcode::render::svg::Color>()
                    .min_dimensions(256, 256)
                    .build()
            })
            .unwrap_or_default();
        Ok(json!({"url":url,"qr":qr,"code":invite.code,"expiresAt":invite.expires_at,
            "version":2,"tls":true,"instance":invite.instance,"fingerprint":fingerprint.base64}))
    }

    pub async fn revoke(&self, id: &str) -> Result<()> {
        let _gate = self.execute.lock().await;
        self.devices.revoke(id)?;
        if self
            .leases
            .current()
            .is_some_and(|a| a.holder.device_id == id)
        {
            self.leases.revoke_remote();
        }
        self.sessions.lock().unwrap().remove(id);
        self.publish("device.revoked", json!(id));
        self.local_changed();
        Ok(())
    }

    pub fn local_changed(&self) {
        if let Some(app) = &self.app {
            let _ = app.emit("lan-control-changed", self.control(None));
            let _ = app.emit("lan-devices-changed", self.device_list());
        }
    }

    pub async fn set(
        self: &Arc<Self>,
        enabled: bool,
        address: Option<String>,
        port: Option<u16>,
    ) -> Result<Value> {
        let mut running = self.listener.lock().await;
        let old = self.settings.lock().unwrap().clone();
        let next = Settings {
            enabled,
            address: address.unwrap_or_else(|| old.address.clone()),
            port: port.unwrap_or(old.port),
        };
        let mut listener = None;
        let mut tls = None;
        if enabled {
            let ip: IpAddr = next
                .address
                .parse()
                .map_err(|_| Error::code("invalid_address"))?;
            if ip.is_unspecified()
                || ip.is_multicast()
                || next.port == 0
                || !addresses().iter().any(|a| a.address == next.address)
            {
                return Err(Error::code("invalid_address"));
            }
            if !self.frontend.join("index.html").is_file() {
                return Err(Error::code("frontend_missing"));
            }
            if running.is_some()
                && old.enabled
                && old.address == next.address
                && old.port == next.port
            {
                return Ok(self.status());
            }
            tls = Some(self.tls.server_config(&[ip])?);
            listener = Some(
                tokio::net::TcpListener::bind(SocketAddr::new(ip, next.port))
                    .await
                    .map_err(|e| {
                        *self.error.lock().unwrap() = Some(crate::i18n::t_vars(
                            "s.lanListenFailed",
                            &HashMap::from([
                                ("address".into(), next.address.clone()),
                                ("port".into(), next.port.to_string()),
                                ("error".into(), e.to_string()),
                            ]),
                        ));
                        Error::command("lan_set", e.to_string())
                    })?,
            );
        }
        let path = crate::paths::user_data(&self.root).join("lan/settings.json");
        let bytes = serde_json::to_vec(&next).map_err(|_| Error::code("storage_failed"))?;
        let temp = path.with_extension("tmp");
        std::fs::write(&temp, bytes).map_err(Error::io)?;
        std::fs::rename(&temp, &path).map_err(Error::io)?;
        if let Some(previous) = running.take() {
            self.stopping.store(true, Ordering::Release);
            self.publish("server.stopping", Value::Null);
            let _ = previous.stop.send(true);
            let _ = tokio::time::timeout(transport::shutdown_grace(), previous.task).await;
            self.leases.revoke_remote();
        }
        *self.settings.lock().unwrap() = next.clone();
        *self.error.lock().unwrap() = None;
        if let Some(listener) = listener {
            self.stopping.store(false, Ordering::Release);
            let (stop, receiver) = watch::channel(false);
            let state = self.clone();
            let router = transport::router(
                state.clone(),
                origin(&next.address, next.port),
                receiver.clone(),
            );
            let task = tokio::spawn(async move {
                let shutdown = receiver.clone();
                let monitor = tokio::spawn(state.monitor(receiver));
                let _ = transport::serve_tls(listener, router, tls.expect("TLS required"), shutdown).await;
                monitor.abort();
            });
            *running = Some(Running { stop, task });
            let hint = firewall_hint(next.port).await;
            *self.error.lock().unwrap() = hint;
        }
        Ok(self.status())
    }

    async fn monitor(self: Arc<Self>, mut stop: watch::Receiver<bool>) {
        let mut changes = self.leases.subscribe();
        let mut timer = tokio::time::interval(Duration::from_millis(250));
        loop {
            tokio::select! {
                _ = stop.changed() => break,
                _ = timer.tick() => { self.leases.current(); }
                _ = changes.recv() => {
                    self.publish("control.changed", Value::Null);
                    self.local_changed();
                }
            }
        }
    }

    pub async fn shutdown(&self) {
        self.stopping.store(true, Ordering::Release);
        self.publish("server.stopping", Value::Null);
        if let Some(running) = self.listener.lock().await.take() {
            let _ = running.stop.send(true);
            // WebSocket tasks flush server.stopping before closing.
            tokio::time::sleep(Duration::from_millis(100)).await;
            let _ = tokio::time::timeout(Duration::from_secs(2), running.task).await;
        }
    }
}

#[derive(Serialize)]
pub struct Address {
    pub address: String,
    pub name: String,
}
pub fn addresses() -> Vec<Address> {
    let mut result = if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter(|a| !a.ip().is_unspecified() && !a.ip().is_multicast())
        .map(|a| Address {
            address: a.ip().to_string(),
            name: a.name,
        })
        .collect::<Vec<_>>();
    result.sort_by(|a, b| a.address.cmp(&b.address));
    result.dedup_by(|a, b| a.address == b.address);
    result
}
pub fn origin(address: &str, port: u16) -> String {
    match address.parse::<IpAddr>() {
        Ok(IpAddr::V6(ip)) => format!("https://[{ip}]:{port}"),
        _ => format!("https://{address}:{port}"),
    }
}

async fn firewall_hint(port: u16) -> Option<String> {
    #[cfg(windows)]
    {
        tokio::task::spawn_blocking(move || {
            use std::os::windows::process::CommandExt;
            let exe = std::env::current_exe().ok()?.to_string_lossy().replace('\'', "''");
            let script = format!("$r=Get-NetFirewallRule -Enabled True -Direction Inbound -Action Allow -ErrorAction Stop; $ok=$false; foreach($v in $r){{$p=$v|Get-NetFirewallPortFilter;$a=$v|Get-NetFirewallApplicationFilter;if(($p.Protocol -eq 'TCP' -or $p.Protocol -eq 'Any') -and ($p.LocalPort -contains '{port}' -or $p.LocalPort -contains 'Any') -and ($a.Program -eq '{exe}' -or $a.Program -eq 'Any')){{$ok=$true;break}}}};if($ok){{'allowed'}}");
            let out = std::process::Command::new("powershell.exe")
                .args(["-NoProfile", "-NonInteractive", "-Command", &script])
                .creation_flags(0x08000000).output();
            match out {
                Ok(out) if out.status.success() && String::from_utf8_lossy(&out.stdout).contains("allowed") => None,
                _ => Some(crate::i18n::t_vars(
                    "s.lanFirewallHint",
                    &HashMap::from([("port".into(), port.to_string())]),
                )),
            }
        }).await.ok().flatten()
    }
    #[cfg(not(windows))]
    {
        let _ = port;
        None
    }
}

pub fn get(app: &AppHandle) -> Result<Arc<Lan>> {
    app.state::<Initialized>().0.clone()
}
pub fn init(app: &AppHandle, root: PathBuf) {
    let frontend = crate::ui_assets::external_dir().unwrap_or_else(|| root.join("frontend"));
    let result = Lan::open(root, frontend, Some(app.clone()));
    if let Ok(lan) = &result {
        for &name in EVENTS {
            let weak = Arc::downgrade(lan);
            app.listen_any(name, move |e| {
                if let Some(lan) = weak.upgrade() {
                    if let Ok(payload) = serde_json::from_str(e.payload()) {
                        lan.publish(name, payload);
                    }
                }
            });
        }
        let state = lan.clone();
        tauri::async_runtime::spawn(async move {
            let settings = state.settings.lock().unwrap().clone();
            if settings.enabled {
                if let Err(error) = state.set(true, None, None).await {
                    *state.error.lock().unwrap() = Some(error.message.unwrap_or(error.code));
                }
            }
        });
    }
    app.manage(Initialized(result));
}
