use super::*;
use futures_util::StreamExt;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

#[test]
fn local_api_keys_and_legacy_launchers_are_not_lan_capabilities() {
    // Regression assertion only: these commands must stay OUT of the allowlist.
    for command in [
        "openai_api_status",
        "openai_api_set",
        "legacy_open_panel",
        "legacy_open_webui",
    ] {
        assert_eq!(
            rpc::access(command).unwrap_err().code,
            "command_not_allowed"
        );
    }
}

async fn json_response(response: reqwest::Response) -> Value {
    serde_json::from_str(&response.text().await.unwrap()).unwrap()
}

struct TestServer {
    lan: Arc<Lan>,
    base: String,
    client: reqwest::Client,
    stop: watch::Sender<bool>,
    task: tokio::task::JoinHandle<()>,
    root: PathBuf,
}
impl TestServer {
    async fn start() -> Self {
        let root = crate::testutil::scratch("lan-http");
        let frontend = root.join("frontend");
        std::fs::create_dir_all(frontend.join("assets")).unwrap();
        std::fs::write(frontend.join("index.html"), "<!doctype html>LAN").unwrap();
        std::fs::write(
            frontend.join("assets/app-CO_5Xo-i.js"),
            "console.log('LAN')",
        )
        .unwrap();
        let lan = Lan::open(root.clone(), frontend, None).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let base = origin("127.0.0.1", port);
        *lan.settings.lock().unwrap() = Settings {
            enabled: true,
            address: "127.0.0.1".into(),
            port,
        };
        let (stop, rx) = watch::channel(false);
        let router = transport::router(lan.clone(), base.clone(), rx.clone());
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let task = tokio::spawn(async move {
            transport::serve(listener, router, rx).await.unwrap();
        });
        Self {
            lan,
            base,
            client,
            stop,
            task,
            root,
        }
    }
    fn post(&self, path: &str, cookie: &str, csrf: &str, body: Value) -> reqwest::RequestBuilder {
        self.client
            .post(format!("{}{path}", self.base))
            .header("Origin", &self.base)
            .header("Cookie", cookie)
            .header("X-TRM-CSRF", csrf)
            .header("Content-Type", "application/json")
            .body(body.to_string())
    }
    async fn websocket(
        &self,
        request: tokio_tungstenite::tungstenite::http::Request<()>,
    ) -> tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>
    {
        tokio_tungstenite::connect_async(request).await.unwrap().0
    }
    async fn pair(&self) -> (String, Value) {
        let invite = self.lan.invite().unwrap();
        let response = self
            .post(
                "/lan/pair",
                "",
                "",
                json!({"code":invite["code"],"name":"Test browser"}),
            )
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let set = response.headers()["set-cookie"].to_str().unwrap();
        assert!(
            set.contains("HttpOnly")
                && !set.contains("Secure")
                && set.contains("SameSite=Strict")
                && !set.contains("Domain=")
        );
        let cookie = set.split(';').next().unwrap().to_owned();
        let response = self
            .client
            .get(format!("{}/lan/session", self.base))
            .header("Cookie", &cookie)
            .send()
            .await
            .unwrap();
        assert!(!response.headers().contains_key("set-cookie"));
        (cookie, json_response(response).await)
    }
    async fn rpc(&self, cookie: &str, csrf: &str, cmd: &str, args: Value, id: &str) -> Value {
        json_response(
            self.post(
                "/lan/rpc",
                cookie,
                csrf,
                json!({"cmd":cmd,"args":args,"requestId":id}),
            )
            .send()
            .await
            .unwrap(),
        )
        .await
    }
    async fn upload(&self, cookie: &str, csrf: &str, name: &str, data: &str) -> String {
        let response = self
            .client
            .post(format!("{}/lan/upload", self.base))
            .header("Origin", &self.base)
            .header("Cookie", cookie)
            .header("X-TRM-CSRF", csrf)
            .header("X-TRM-Filename", name)
            .body(data.to_owned())
            .send()
            .await
            .unwrap();
        let value = json_response(response).await;
        value["path"].as_str().unwrap().to_owned()
    }
    async fn close(self) {
        let _ = self.stop.send(true);
        tokio::time::timeout(Duration::from_secs(3), self.task)
            .await
            .unwrap()
            .unwrap();
        std::fs::remove_dir_all(self.root).unwrap();
    }
}

#[tokio::test]
async fn normal_browser_transport_probe() {
    let server = TestServer::start().await;
    let normal = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(2))
        .build()
        .unwrap();
    let http = server.base.replace("https:", "http:");
    let http_status = normal
        .get(&http)
        .send()
        .await
        .ok()
        .map(|r| r.status().as_u16());
    let invite = server.lan.invite().unwrap();
    let response = server
        .post(
            "/lan/pair",
            "",
            "",
            json!({"code":invite["code"],"name":"Browser probe"}),
        )
        .send()
        .await
        .unwrap();
    let paired_status = response.status().as_u16();
    let set_cookie = response.headers()["set-cookie"]
        .to_str()
        .unwrap()
        .to_owned();
    let cookie = set_cookie.split(';').next().unwrap();
    let session_status = normal
        .get(format!("{}/lan/session", server.base))
        .header("Cookie", cookie)
        .send()
        .await
        .ok()
        .map(|r| r.status().as_u16());
    println!(
        "{}",
        json!({"probe":"lan-transport", "http_status":http_status,
        "pair_status":paired_status, "normal_session_status":session_status,
        "secure_cookie":set_cookie.split(';').any(|v| v.trim() == "Secure"),
        "tls_identity_created":crate::paths::user_data(&server.root).join("lan/tls-identity.json").exists(),
        "invite_has_ca":invite.get("fingerprint").is_some()})
    );
    server.close().await;
    assert_eq!(http_status, Some(200));
    assert_eq!(session_status, Some(200));
}

#[tokio::test]
async fn browser_pair_control_rpc_events_upload_revoke() {
    let server = TestServer::start().await;
    let ordinary_browser = reqwest::Client::builder().no_proxy().build().unwrap();
    assert_eq!(
        ordinary_browser
            .get(&server.base)
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    let invite = server.lan.invite().unwrap();
    assert!(invite.get("tls").is_none());
    assert!(invite.get("fingerprint").is_none());
    assert!(invite["url"].as_str().unwrap().starts_with("http://"));
    assert!(!invite["url"].as_str().unwrap().contains("&ca="));
    assert!(server.lan.status().get("tls").is_none());
    let page = server.client.get(&server.base).send().await.unwrap();
    assert_eq!(page.status(), 200);
    assert_eq!(page.headers()["cache-control"], "no-store");
    let asset = server
        .client
        .get(format!("{}/assets/app-CO_5Xo-i.js", server.base))
        .send()
        .await
        .unwrap();
    assert!(asset.headers()["cache-control"]
        .to_str()
        .unwrap()
        .contains("immutable"));
    let denied = server
        .client
        .get(format!("{}/lan/session", server.base))
        .send()
        .await
        .unwrap();
    assert_eq!(denied.status(), 401);
    let (cookie, session) = server.pair().await;
    let csrf = session["csrf"].as_str().unwrap();
    assert_eq!(session["control"]["mine"], false);
    let denied = server
        .rpc(
            &cookie,
            csrf,
            "lan_config_set",
            json!({"patch":{"synth_speed":1.2}}),
            "before-lease",
        )
        .await;
    assert_eq!(denied["error"]["code"], "control_required");
    let acquired = json_response(
        server
            .post("/lan/control", &cookie, csrf, json!({"action":"acquire"}))
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(acquired["mine"], true);
    let read = server
        .rpc(&cookie, csrf, "config_get", json!({}), "read")
        .await;
    assert_eq!(read["ok"], true);
    assert!(read["result"].get("wallpaper_path").is_none());
    let mut request = format!("{}/lan/events", server.base.replace("http:", "ws:"))
        .into_client_request()
        .unwrap();
    request
        .headers_mut()
        .insert("Origin", server.base.parse().unwrap());
    request
        .headers_mut()
        .insert("Cookie", cookie.parse().unwrap());
    let mut socket = server.websocket(request).await;
    let initial = socket.next().await.unwrap().unwrap().into_text().unwrap();
    assert!(initial.contains("control.changed"));
    let args = json!({"patch":{"synth_speed":1.2}});
    let changed = server
        .rpc(&cookie, csrf, "lan_config_set", args.clone(), "write-once")
        .await;
    assert_eq!(changed["ok"], true, "{changed}");
    assert_eq!(
        server
            .rpc(&cookie, csrf, "lan_config_set", args, "write-once")
            .await,
        changed
    );
    let event = tokio::time::timeout(Duration::from_secs(2), socket.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap()
        .into_text()
        .unwrap();
    let event: Value = serde_json::from_str(&event).unwrap();
    assert_eq!(event["event"], "config-changed");
    assert_eq!(event["bootId"], session["bootId"]);
    assert!(event["seq"].as_u64().unwrap() > 0);
    let audio = server
        .upload(&cookie, csrf, "voice.wav", "RIFF-test-audio")
        .await;
    let list = server
        .upload(
            &cookie,
            csrf,
            "test.list",
            "C:\\sender\\voice.wav|speaker|zh|test\n",
        )
        .await;
    let scan = server
        .rpc(
            &cookie,
            csrf,
            "train_scan_dataset",
            json!({"path":list}),
            "scan-upload",
        )
        .await;
    assert_eq!(scan["result"]["files"], 1, "{scan}");
    let loaded = server
        .rpc(
            &cookie,
            csrf,
            "annot_load",
            json!({"path":list}),
            "read-upload",
        )
        .await;
    assert_eq!(loaded["ok"], true, "{loaded}");
    assert!(loaded["result"]["rows"][0]["abs"]
        .as_str()
        .unwrap()
        .starts_with("res:"));
    let dataset = server
        .rpc(
            &cookie,
            csrf,
            "lan_dataset_import",
            json!({"files":[list, audio]}),
            "dataset-upload",
        )
        .await;
    assert_eq!(dataset["ok"], true, "{dataset}");
    let imported = server
        .rpc(
            &cookie,
            csrf,
            "annot_load",
            json!({"path":dataset["result"]["path"]}),
            "read-dataset",
        )
        .await;
    assert_eq!(imported["ok"], true, "{imported}");
    let ranged = server
        .client
        .get(format!("{}/lan/file/{audio}", server.base))
        .header("Cookie", &cookie)
        .header("Range", "bytes=0-3")
        .send()
        .await
        .unwrap();
    assert_eq!(ranged.status(), 206);
    assert_eq!(ranged.text().await.unwrap(), "RIFF");
    let file = server
        .client
        .get(format!("{}/lan/download/res%3A{audio}", server.base))
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(file.status(), 200);
    assert!(file.headers()["content-disposition"]
        .to_str()
        .unwrap()
        .starts_with("attachment;"));
    server
        .lan
        .revoke(session["device"]["id"].as_str().unwrap())
        .await
        .unwrap();
    let response = server
        .client
        .get(format!("{}/lan/session", server.base))
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 401);
    let close = tokio::time::timeout(Duration::from_secs(2), socket.next())
        .await
        .unwrap();
    assert!(close.is_none() || close.unwrap().unwrap().is_close());
    drop(socket);
    server.close().await;
}

#[tokio::test]
async fn guards_conflicts_takeover_and_device_isolation() {
    let server = TestServer::start().await;
    let (cookie, session) = server.pair().await;
    let csrf = session["csrf"].as_str().unwrap();
    let foreign_origin = server
        .client
        .post(format!("{}/lan/control", server.base))
        .header("Cookie", &cookie)
        .header("X-TRM-CSRF", csrf)
        .header("Origin", "http://evil.invalid")
        .header("Content-Type", "application/json")
        .body(json!({"action":"acquire"}).to_string())
        .send()
        .await
        .unwrap();
    assert_eq!(
        json_response(foreign_origin).await["error"]["code"],
        "origin_rejected"
    );
    // Repeated singleton headers must not silently select an acceptable first value.
    let bad_origin = server
        .post("/lan/control", &cookie, csrf, json!({"action":"acquire"}))
        .header("Origin", "http://evil.invalid")
        .send()
        .await
        .unwrap();
    assert_eq!(
        json_response(bad_origin).await["error"]["code"],
        "origin_rejected"
    );
    let bad_csrf = server
        .post("/lan/control", &cookie, "bad", json!({"action":"acquire"}))
        .send()
        .await
        .unwrap();
    assert_eq!(
        json_response(bad_csrf).await["error"]["code"],
        "csrf_rejected"
    );
    let denied = server
        .rpc(&cookie, csrf, "config_set", json!({}), "denied")
        .await;
    assert_eq!(denied["error"]["code"], "command_not_allowed");
    let invalid = server
        .rpc(
            &cookie,
            csrf,
            "annot_load",
            json!({"path":"C:/private/file"}),
            "path",
        )
        .await;
    assert_eq!(invalid["error"]["code"], "invalid_path");
    server
        .post("/lan/control", &cookie, csrf, json!({"action":"acquire"}))
        .send()
        .await
        .unwrap();
    server
        .rpc(&cookie, csrf, "config_get", json!({}), "snapshot")
        .await;
    crate::config::update(
        &server.root,
        serde_json::from_value(json!({"synth_speed":1.4})).unwrap(),
    )
    .unwrap();
    let conflict = server
        .rpc(
            &cookie,
            csrf,
            "lan_config_set",
            json!({"patch":{"synth_speed":1.1}}),
            "stale",
        )
        .await;
    assert_eq!(conflict["error"]["code"], "conflict");
    let path = server.upload(&cookie, csrf, "one.wav", "RIFF-audio").await;
    let (other, other_session) = server.pair().await;
    let response = server
        .client
        .get(format!("{}/lan/file/{path}", server.base))
        .header("Cookie", &other)
        .send()
        .await
        .unwrap();
    assert_eq!(
        json_response(response).await["error"]["code"],
        "invalid_path"
    );
    server
        .post(
            "/lan/control",
            &other,
            other_session["csrf"].as_str().unwrap(),
            json!({"action":"acquire","takeover":true}),
        )
        .send()
        .await
        .unwrap();
    let lost = server
        .rpc(
            &cookie,
            csrf,
            "lan_config_set",
            json!({"patch":{"synth_speed":1.2}}),
            "lost",
        )
        .await;
    assert_eq!(lost["error"]["code"], "control_lost");
    server.close().await;
}

#[test]
fn lease_required_and_bound_to_the_authenticated_device() {
    let root = crate::testutil::scratch("lan-lease");
    let lan = Lan::open(root.clone(), root.join("frontend"), None).unwrap();
    let a = lan.session("a").unwrap();
    let b = lan.session("b").unwrap();
    assert_eq!(lan.check_lease(&a).unwrap_err().code, "control_required");
    let lease = lan.leases.acquire(a.holder.clone(), false).unwrap();
    *a.lease.lock().unwrap() = Some(lease.clone());
    *b.lease.lock().unwrap() = Some(lease);
    assert!(lan.check_lease(&a).is_ok());
    assert_eq!(lan.check_lease(&b).unwrap_err().code, "control_lost");
    lan.leases.revoke_remote();
    assert_eq!(lan.check_lease(&a).unwrap_err().code, "control_lost");
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn obsolete_tls_identity_does_not_block_existing_lan_data() {
    let root = crate::testutil::scratch("lan-obsolete-tls");
    let private = crate::paths::user_data(&root).join("lan");
    std::fs::create_dir_all(&private).unwrap();
    let previous = private.join("tls-identity.json");
    std::fs::write(&previous, b"obsolete identity data").unwrap();
    let lan = Lan::open(root.clone(), root.join("frontend"), None).unwrap();
    assert!(lan.status().get("tls").is_none());
    assert_eq!(std::fs::read(previous).unwrap(), b"obsolete identity data");
    drop(lan);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn persisted_identity_survives_restart_without_persisting_session_secrets() {
    use trm_app_protocol::lan::devices::DeviceKind;
    let root = crate::testutil::scratch("lan-persistence");
    let lan = Lan::open(root.clone(), root.join("frontend"), None).unwrap();
    let invite = lan.invites.create(None).unwrap();
    let proof = lan
        .invites
        .redeem_ticket(&invite.ticket, "127.0.0.1")
        .unwrap();
    let credential = lan
        .devices
        .pair(proof, "browser-test", "Browser", DeviceKind::Browser)
        .unwrap();
    let session = lan.session("browser-test").unwrap();
    *session.lease.lock().unwrap() =
        Some(lan.leases.acquire(session.holder.clone(), false).unwrap());
    let boot = lan.boot_id.clone();
    let instance = lan.devices.instance();
    let csrf = session.csrf.token().to_owned();
    let saved =
        std::fs::read_to_string(crate::paths::user_data(&root).join("lan/devices.json")).unwrap();
    assert!(!saved.contains(&credential.token));
    assert!(!saved.contains(&csrf));
    drop(session);
    drop(lan);
    let reopened = Lan::open(root.clone(), root.join("frontend"), None).unwrap();
    assert_eq!(reopened.devices.instance(), instance);
    assert!(!crate::paths::user_data(&root)
        .join("lan/tls-identity.json")
        .exists());
    assert_ne!(reopened.boot_id, boot);
    assert!(reopened.devices.authorize(&credential.token).is_some());
    assert_ne!(reopened.session("browser-test").unwrap().csrf.token(), csrf);
    assert_eq!(reopened.control(None)["holder"], Value::Null);
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn occupied_port_fails_without_switching_and_shutdown_is_announced() {
    let server = TestServer::start().await;
    let port = server.lan.settings.lock().unwrap().port;
    let result = server
        .lan
        .set(true, Some("127.0.0.1".into()), Some(port))
        .await;
    assert!(result.is_err());
    assert_eq!(server.lan.status()["port"], port);
    assert!(server.lan.status()["error"].is_string());
    assert!(server
        .lan
        .set(true, Some("0.0.0.0".into()), Some(port))
        .await
        .is_err());
    let (cookie, _) = server.pair().await;
    let mut request = format!("{}/lan/events", server.base.replace("http:", "ws:"))
        .into_client_request()
        .unwrap();
    request
        .headers_mut()
        .insert("Origin", server.base.parse().unwrap());
    request
        .headers_mut()
        .insert("Cookie", cookie.parse().unwrap());
    let mut socket = server.websocket(request).await;
    socket.next().await.unwrap().unwrap();
    server.stop.send(true).unwrap();
    let stopping = tokio::time::timeout(Duration::from_secs(2), socket.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap()
        .into_text()
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&stopping).unwrap()["event"],
        "server.stopping"
    );
    drop(socket);
    server.close().await;
}
