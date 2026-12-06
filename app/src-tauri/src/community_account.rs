//! Native external-browser OIDC. Credentials never cross the webview IPC boundary.
use crate::i18n;
use openidconnect::{
    core::{
        CoreAuthenticationFlow, CoreClient, CoreProviderMetadata, CoreTokenResponse,
        CoreUserInfoClaims,
    },
    reqwest, AccessTokenHash, AuthorizationCode, ClientId, CsrfToken, IssuerUrl, Nonce,
    OAuth2TokenResponse, PkceCodeChallenge, RedirectUrl, RefreshToken, Scope, SubjectIdentifier,
    TokenResponse,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    OnceLock,
};
use tauri_plugin_opener::OpenerExt;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use trm_app_protocol::{ApiError, ApiResult};
static BUSY: AtomicBool = AtomicBool::new(false);
static CANCEL: AtomicBool = AtomicBool::new(false);
struct Session {
    profile: Value,
    access: String,
    expires: std::time::Instant,
    checked: std::time::Instant,
}
impl Session {
    fn new(profile: Value, token: &CoreTokenResponse) -> Self {
        let checked = std::time::Instant::now();
        let lifetime = token
            .expires_in()
            .unwrap_or(std::time::Duration::from_secs(60));
        let expires = checked + lifetime.saturating_sub(std::time::Duration::from_secs(10));
        Self {
            profile,
            access: token.access_token().secret().clone(),
            expires,
            checked,
        }
    }
}
static CACHE: OnceLock<tokio::sync::Mutex<Option<Session>>> = OnceLock::new();
const KEYRING_SERVICE: &str = "TuringMirror.GPTSoVITSFabric.Account";
const DEFAULT_CLIENT_ID: &str = "tm-gpt-sovits-fabric";
const LEGACY_CLIENT_ID: &str = "tm-desktop-v1";

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct Saved {
    issuer: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    client_id: Option<String>,
    refresh: String,
    profile: Value,
}

impl Saved {
    fn session_client_id(&self, fallback: &str) -> String {
        self.client_id
            .as_deref()
            .filter(|value| !value.is_empty())
            .unwrap_or(fallback)
            .to_owned()
    }
}

trait CredentialStore {
    fn get(&self, key: &str) -> ApiResult<Option<String>>;
    fn set(&self, key: &str, value: &str) -> ApiResult<()>;
    fn delete(&self, key: &str) -> ApiResult<()>;
}

struct KeyringStore;

impl KeyringStore {
    fn entry(key: &str) -> ApiResult<keyring::Entry> {
        keyring::Entry::new(KEYRING_SERVICE, key).map_err(|_| {
            ApiError::new(
                "credential_store_unavailable",
                i18n::t("s.accountCredentialStoreUnavailable"),
            )
        })
    }
}

impl CredentialStore for KeyringStore {
    fn get(&self, key: &str) -> ApiResult<Option<String>> {
        match Self::entry(key)?.get_password() {
            Ok(value) => Ok(Some(value)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(_) => Err(ApiError::new(
                "credential_store_unavailable",
                i18n::t("s.accountSessionReadFailed"),
            )),
        }
    }

    fn set(&self, key: &str, value: &str) -> ApiResult<()> {
        Self::entry(key)?.set_password(value).map_err(|_| {
            ApiError::new(
                "credential_store_unavailable",
                i18n::t("s.accountSessionSaveFailed"),
            )
        })
    }

    fn delete(&self, key: &str) -> ApiResult<()> {
        match Self::entry(key)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(_) => Err(ApiError::new(
                "credential_store_unavailable",
                i18n::t("s.accountSessionRemoveFailed"),
            )),
        }
    }
}
fn issuer() -> ApiResult<String> {
    let base = crate::community_catalog::account_setting();
    let url = url::Url::parse(&base).map_err(ApiError::invalid)?;
    if url.scheme() != "https"
        && !(cfg!(debug_assertions)
            && url.scheme() == "http"
            && matches!(url.host_str(), Some("localhost" | "127.0.0.1")))
    {
        return Err(ApiError::new(
            "account_url_invalid",
            i18n::t("s.accountHttpsRequired"),
        ));
    }
    if !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || !matches!(url.path(), "" | "/")
    {
        return Err(ApiError::new(
            "account_url_invalid",
            i18n::t("s.accountUrlInvalid"),
        ));
    }
    Ok(format!("{}/api/auth", base.trim_end_matches('/')))
}
fn resolve_client_id(env_override: Option<&str>, allow_override: bool) -> String {
    if allow_override {
        if let Some(value) = env_override
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            return value.to_owned();
        }
    }
    DEFAULT_CLIENT_ID.into()
}

fn client_id() -> String {
    let env_override = if cfg!(debug_assertions) {
        std::env::var("TRM_ACCOUNT_CLIENT_ID").ok()
    } else {
        None
    };
    resolve_client_id(env_override.as_deref(), cfg!(debug_assertions))
}

fn entry_key(issuer: &str, client_id: &str) -> String {
    format!("{issuer}|{client_id}")
}

fn parse_saved(raw: &str, fallback_client_id: &str) -> ApiResult<Saved> {
    let mut saved: Saved = serde_json::from_str(raw)
        .map_err(|_| ApiError::new("session_invalid", i18n::t("s.accountSessionInvalid")))?;
    let resolved = saved.session_client_id(fallback_client_id);
    saved.client_id = Some(resolved);
    Ok(saved)
}

fn load_from_store(
    store: &impl CredentialStore,
    issuer: &str,
    active_client_id: &str,
) -> ApiResult<Option<Saved>> {
    if let Some(raw) = store.get(&entry_key(issuer, active_client_id))? {
        return parse_saved(&raw, active_client_id).map(Some);
    }
    if active_client_id != LEGACY_CLIENT_ID {
        if let Some(raw) = store.get(&entry_key(issuer, LEGACY_CLIENT_ID))? {
            return parse_saved(&raw, LEGACY_CLIENT_ID).map(Some);
        }
    }
    Ok(None)
}

fn load(issuer: &str) -> ApiResult<Option<Saved>> {
    let active_client_id = client_id();
    load_from_store(&KeyringStore, issuer, &active_client_id)
}

fn save_to_store(
    store: &impl CredentialStore,
    saved: &Saved,
    fallback_client_id: &str,
) -> ApiResult<()> {
    let session_client_id = saved.session_client_id(fallback_client_id);
    let mut record = saved.clone();
    record.client_id = Some(session_client_id.clone());
    let encoded = serde_json::to_string(&record).map_err(ApiError::invalid)?;
    store.set(&entry_key(&record.issuer, &session_client_id), &encoded)
}

fn save_signed_in_session(
    store: &impl CredentialStore,
    saved: &Saved,
    active_client_id: &str,
) -> ApiResult<()> {
    let mut record = saved.clone();
    record.client_id = Some(active_client_id.to_owned());
    save_to_store(store, &record, active_client_id)?;
    if active_client_id != LEGACY_CLIENT_ID {
        store.delete(&entry_key(&record.issuer, LEGACY_CLIENT_ID))?;
    }
    Ok(())
}

fn clear_store_entries(
    store: &impl CredentialStore,
    issuer: &str,
    saved: Option<&Saved>,
    active_client_id: &str,
) -> ApiResult<()> {
    let mut ids = vec![active_client_id.to_owned()];
    if active_client_id != LEGACY_CLIENT_ID {
        ids.push(LEGACY_CLIENT_ID.to_owned());
    }
    if let Some(saved_id) = saved.and_then(|s| s.client_id.as_deref()) {
        if !saved_id.is_empty() && !ids.iter().any(|existing| existing == saved_id) {
            ids.push(saved_id.to_owned());
        }
    }
    for id in ids {
        store.delete(&entry_key(issuer, &id))?;
    }
    Ok(())
}
fn http() -> ApiResult<reqwest::Client> {
    reqwest::Client::builder()
        .user_agent(crate::community_catalog::USER_AGENT)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .map_err(|_| ApiError::new("account_unavailable", i18n::t("s.accountUnavailable")))
}

const DEFAULT_REVOKE_TIMEOUT_SECS: u64 = 10;

async fn revoke_refresh(
    issuer: &str,
    refresh: &str,
    session_client_id: &str,
) -> Result<(), &'static str> {
    let timeout = crate::config::positive_limit(
        "GSV_ACCOUNT_REVOKE_TIMEOUT_SECS",
        DEFAULT_REVOKE_TIMEOUT_SECS,
    );
    let response = http()
        .map_err(|_| "client_unavailable")?
        .post(format!("{issuer}/oauth2/revoke"))
        .timeout(std::time::Duration::from_secs(timeout))
        .form(&[
            ("token", refresh),
            ("token_type_hint", "refresh_token"),
            ("client_id", session_client_id),
        ])
        .send()
        .await
        .map_err(|_| "network_error")?;
    if response.status().is_success() {
        Ok(())
    } else {
        Err("http_error")
    }
}

async fn revoke_before_clear(
    issuer: &str,
    saved: Option<&Saved>,
    clear: impl FnOnce() -> ApiResult<()>,
) -> ApiResult<()> {
    if let Some(saved) = saved {
        let session_client_id = saved.session_client_id(&client_id());
        if let Err(reason) = revoke_refresh(issuer, &saved.refresh, &session_client_id).await {
            // Do not log the request, URL, provider response or credentials.
            crate::logging::shell_log!("Account token revocation failed: {reason}");
        }
    }
    clear()
}
fn cache() -> &'static tokio::sync::Mutex<Option<Session>> {
    CACHE.get_or_init(|| tokio::sync::Mutex::new(None))
}
async fn cancelable_request<T, E>(
    request: impl std::future::Future<Output = Result<T, E>>,
    cancel: &AtomicBool,
    code: &str,
    message: &str,
) -> ApiResult<T> {
    let canceled = async {
        while !cancel.load(Ordering::Acquire) {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    };
    tokio::select! {
        biased;
        _ = canceled => Err(ApiError::canceled()),
        result = request => result.map_err(|_| ApiError::new(code, message)),
    }
}
fn login_complete_html() -> String {
    let text = |key: &str| {
        i18n::t(key)
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    };
    format!(
        "<!doctype html><meta charset=utf-8><title>{}</title><p>{}</p>",
        text("s.accountLoginTitle"),
        text("s.accountLoginComplete"),
    )
}

/// The URL of an HTTP GET request read from the loopback callback connection.
async fn read_request_url(connection: &mut tokio::net::TcpStream) -> Option<url::Url> {
    let mut bytes = vec![0u8; 8192];
    let Ok(Ok(count)) = tokio::time::timeout(
        std::time::Duration::from_secs(3),
        connection.read(&mut bytes),
    )
    .await
    else {
        return None;
    };
    let line = String::from_utf8_lossy(&bytes[..count]);
    let request = line.lines().next().unwrap_or("");
    let target = request.strip_prefix("GET ")?.split(' ').next()?;
    url::Url::parse(&format!("http://127.0.0.1{target}")).ok()
}

/// Waits up to five minutes for the browser to return to the loopback redirect with a code.
/// Requests with the wrong path or state are answered and ignored.
async fn wait_for_callback(
    listener: &tokio::net::TcpListener,
    state: &CsrfToken,
    issuer: &str,
) -> Result<(String, tokio::net::TcpStream), ApiError> {
    let started = std::time::Instant::now();
    loop {
        if CANCEL.load(Ordering::Acquire) {
            return Err(ApiError::canceled());
        }
        if started.elapsed() > std::time::Duration::from_secs(300) {
            return Err(ApiError::new(
                "login_timeout",
                i18n::t("s.accountLoginTimeout"),
            ));
        }
        let incoming =
            tokio::time::timeout(std::time::Duration::from_millis(250), listener.accept()).await;
        let Ok(Ok((mut connection, peer))) = incoming else {
            continue;
        };
        if !peer.ip().is_loopback() {
            continue;
        }
        let Some(url) = read_request_url(&mut connection).await else {
            continue;
        };
        if url.path() != "/callback" {
            let _ = connection
                .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n")
                .await;
            continue;
        }
        let params = url
            .query_pairs()
            .collect::<std::collections::HashMap<_, _>>();
        if params
            .get("state")
            .is_none_or(|value| CsrfToken::new(value.to_string()) != *state)
        {
            let _ = connection
                .write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n")
                .await;
            continue;
        }
        if params
            .get("iss")
            .is_some_and(|value| value.as_ref() != issuer)
        {
            return Err(ApiError::new(
                "issuer_mismatch",
                i18n::t("s.accountIssuerMismatch"),
            ));
        }
        if params.contains_key("error") {
            let _ = connection
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
                .await;
            return Err(ApiError::new(
                "login_declined",
                i18n::t("s.accountLoginDeclined"),
            ));
        }
        let Some(code) = params.get("code").map(|s| s.to_string()) else {
            continue;
        };
        return Ok((code, connection));
    }
}

async fn sign_in(app: tauri::AppHandle) -> ApiResult {
    if BUSY.swap(true, Ordering::AcqRel) {
        return Err(ApiError::new(
            "login_pending",
            i18n::t("s.accountLoginPending"),
        ));
    }
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            BUSY.store(false, Ordering::Release);
        }
    }
    let _reset = Reset;
    CANCEL.store(false, Ordering::Release);
    let issuer = issuer()?;
    let http = http()?;
    let metadata = cancelable_request(
        CoreProviderMetadata::discover_async(
            IssuerUrl::new(issuer.clone()).map_err(ApiError::invalid)?,
            &http,
        ),
        &CANCEL,
        "account_unavailable",
        &i18n::t("s.accountUnavailable"),
    )
    .await?;
    let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await?;
    let redirect = format!(
        "http://127.0.0.1:{}/callback",
        listener.local_addr()?.port()
    );
    let active_client_id = client_id();
    let client =
        CoreClient::from_provider_metadata(metadata, ClientId::new(active_client_id.clone()), None)
            .set_redirect_uri(RedirectUrl::new(redirect.clone()).map_err(ApiError::invalid)?);
    let (challenge, verifier) = PkceCodeChallenge::new_random_sha256();
    let (authorize, state, nonce) = client
        .authorize_url(
            CoreAuthenticationFlow::AuthorizationCode,
            CsrfToken::new_random,
            Nonce::new_random,
        )
        .add_scope(Scope::new("profile".into()))
        .add_scope(Scope::new("email".into()))
        .add_scope(Scope::new("offline_access".into()))
        .set_pkce_challenge(challenge)
        .url();
    app.opener()
        .open_url(authorize.as_str(), None::<&str>)
        .map_err(|_| ApiError::new("browser_failed", i18n::t("s.accountBrowserFailed")))?;
    let (code, mut connection) = wait_for_callback(&listener, &state, &issuer).await?;
    let token_request = client
        .exchange_code(AuthorizationCode::new(code))
        .map_err(|_| ApiError::new("login_failed", i18n::t("s.accountLoginFailed")))?
        .set_pkce_verifier(verifier);
    let token = cancelable_request(
        token_request.request_async(&http),
        &CANCEL,
        "login_failed",
        &i18n::t("s.accountLoginFailed"),
    )
    .await?;
    let id_token = token
        .id_token()
        .ok_or_else(|| ApiError::new("identity_missing", i18n::t("s.accountIdentityMissing")))?;
    let verifier = client.id_token_verifier();
    let claims = id_token
        .claims(&verifier, &nonce)
        .map_err(|_| ApiError::new("identity_invalid", i18n::t("s.accountIdentityInvalid")))?;
    if let Some(expected) = claims.access_token_hash() {
        let actual = AccessTokenHash::from_token(
            token.access_token(),
            id_token.signing_alg().map_err(ApiError::invalid)?,
            id_token.signing_key(&verifier).map_err(ApiError::invalid)?,
        )
        .map_err(ApiError::invalid)?;
        if &actual != expected {
            return Err(ApiError::new(
                "identity_invalid",
                i18n::t("s.accountIdentityInvalid"),
            ));
        }
    }
    let info_request = client
        .user_info(token.access_token().clone(), Some(claims.subject().clone()))
        .map_err(|_| ApiError::new("account_unavailable", i18n::t("s.accountInfoFailed")))?;
    let info: CoreUserInfoClaims = cancelable_request(
        info_request.request_async(&http),
        &CANCEL,
        "account_unavailable",
        &i18n::t("s.accountInfoFailed"),
    )
    .await?;
    let default_name = i18n::t("s.accountDefaultName");
    let name = info.name().and_then(|n| n.get(None)).map(|s| s.as_str());
    let profile = json!({
        "id": info.subject().as_str(),
        "email": info.email().map(|s| s.as_str()),
        "emailVerified": info.email_verified(),
        "name": name.unwrap_or(&default_name),
    });
    let refresh = token
        .refresh_token()
        .ok_or_else(|| ApiError::new("refresh_missing", i18n::t("s.accountRefreshMissing")))?
        .secret()
        .clone();
    {
        let mut cached = cache().lock().await;
        if CANCEL.load(Ordering::Acquire) {
            return Err(ApiError::canceled());
        }
        // Revoke the old shared-client sign-in on the server too, not only locally.
        if active_client_id != LEGACY_CLIENT_ID {
            if let Ok(Some(raw)) = KeyringStore.get(&entry_key(&issuer, LEGACY_CLIENT_ID)) {
                if let Ok(legacy) = parse_saved(&raw, LEGACY_CLIENT_ID) {
                    if let Err(reason) =
                        revoke_refresh(&issuer, &legacy.refresh, LEGACY_CLIENT_ID).await
                    {
                        crate::logging::shell_log!("Legacy sign-in revocation failed ({reason})");
                    }
                }
            }
        }
        save_signed_in_session(
            &KeyringStore,
            &Saved {
                issuer,
                client_id: Some(active_client_id.clone()),
                refresh,
                profile: profile.clone(),
            },
            &active_client_id,
        )?;
        *cached = Some(Session::new(profile.clone(), &token));
    }
    let html = login_complete_html();
    let response = format!(
        "HTTP/1.1 200 OK\r\n\
         Content-Type: text/html; charset=utf-8\r\n\
         Content-Length: {}\r\n\
         Cache-Control: no-store\r\n\
         Connection: close\r\n\r\n{html}",
        html.len()
    );
    let _ = connection.write_all(response.as_bytes()).await;
    Ok(json!({"profile":profile,"offline":false}))
}
// Only transport and temporary service failures use the previously verified profile.
// Invalid credentials, malformed claims and subject mismatches remain errors.
fn profile_after_user_info<E: std::error::Error + 'static>(
    saved_profile: &Value,
    result: Result<CoreUserInfoClaims, openidconnect::UserInfoError<E>>,
) -> ApiResult {
    match result {
        Ok(info) => Ok(json!({"profile": {
            "id": info.subject().as_str(),
            "email": info.email().map(|value| value.as_str()),
            "emailVerified": info.email_verified(),
            "name": info.name().and_then(|value| value.get(None)).map(|value| value.as_str()).unwrap_or(&i18n::t("s.accountDefaultName"))
        }, "offline": false})),
        Err(openidconnect::UserInfoError::Request(_)) => {
            Ok(json!({"profile": saved_profile, "offline": true}))
        }
        Err(openidconnect::UserInfoError::Response(status, _, _))
            if status.is_server_error() || matches!(status.as_u16(), 408 | 429) =>
        {
            Ok(json!({"profile": saved_profile, "offline": true}))
        }
        Err(_) => Err(ApiError::new(
            "account_unavailable",
            i18n::t("s.accountInfoFailed"),
        )),
    }
}
async fn current() -> ApiResult {
    let mut cached = cache().lock().await;
    if let Some(session) = cached.as_ref() {
        if session.checked.elapsed() < std::time::Duration::from_secs(60) {
            return Ok(json!({"profile":session.profile,"offline":false}));
        }
    }
    refresh_session(issuer()?, &mut cached).await
}

pub(crate) async fn access_token() -> ApiResult<String> {
    let mut cached = cache().lock().await;
    if let Some(session) = cached
        .as_ref()
        .filter(|session| session.expires > std::time::Instant::now())
    {
        return Ok(session.access.clone());
    }
    let status = refresh_session(issuer()?, &mut cached).await?;
    if let Some(session) = cached
        .as_ref()
        .filter(|session| session.expires > std::time::Instant::now())
    {
        return Ok(session.access.clone());
    }
    if status["offline"] == true {
        return Err(ApiError::new(
            "unavailable",
            crate::i18n::t("s.accountUnavailable"),
        ));
    }
    Err(ApiError::new(
        "auth_required",
        crate::i18n::t("s.accountSignInRequired"),
    ))
}

/// The access token when an account is signed in, or None without one or offline.
pub(crate) async fn signed_in_token() -> Option<String> {
    access_token().await.ok()
}

/// Called after the Community rejected the cached token: the next request refreshes it.
pub(crate) async fn expire_access_token() {
    if let Some(session) = cache().lock().await.as_mut() {
        session.expires = std::time::Instant::now();
    }
}

async fn refresh_session(issuer: String, cached: &mut Option<Session>) -> ApiResult {
    let active_client_id = client_id();
    refresh_session_with_store(issuer, cached, &KeyringStore, &active_client_id).await
}

async fn refresh_session_with_store(
    issuer: String,
    cached: &mut Option<Session>,
    store: &impl CredentialStore,
    active_client_id: &str,
) -> ApiResult {
    let Some(mut saved) = load_from_store(store, &issuer, active_client_id)? else {
        *cached = None;
        return Ok(json!({"profile":null}));
    };
    let session_client_id = saved.session_client_id(active_client_id);
    saved.client_id = Some(session_client_id.clone());
    let http = http()?;
    let metadata = match CoreProviderMetadata::discover_async(
        IssuerUrl::new(issuer.clone()).map_err(ApiError::invalid)?,
        &http,
    )
    .await
    {
        Ok(value) => value,
        Err(_) => return Ok(json!({"profile":saved.profile,"offline":true})),
    };
    let client = CoreClient::from_provider_metadata(
        metadata,
        ClientId::new(session_client_id.clone()),
        None,
    );
    let token = match client
        .exchange_refresh_token(&RefreshToken::new(saved.refresh.clone()))
        .map_err(|_| ApiError::new("account_unavailable", i18n::t("s.accountRefreshFailed")))?
        .request_async(&http)
        .await
    {
        Ok(value) => value,
        Err(openidconnect::RequestTokenError::ServerResponse(error))
            if error.error() == &openidconnect::core::CoreErrorResponseType::InvalidGrant =>
        {
            let _ = store.delete(&entry_key(&issuer, &session_client_id));
            *cached = None;
            return Ok(json!({"profile":null}));
        }
        Err(_) => return Ok(json!({"profile":saved.profile,"offline":true})),
    };
    if let Some(refresh) = token.refresh_token() {
        saved.refresh = refresh.secret().clone();
        save_to_store(store, &saved, active_client_id)?;
    }
    let info = client
        .user_info(
            token.access_token().clone(),
            saved.profile["id"]
                .as_str()
                .map(|s| SubjectIdentifier::new(s.into())),
        )
        .map_err(|_| ApiError::new("account_unavailable", i18n::t("s.accountInfoFailed")))?
        .request_async(&http)
        .await;
    let current = profile_after_user_info(&saved.profile, info)?;
    if current["offline"] == true {
        // The refresh token was already rotated; keep its access token so the next call
        // does not rotate again. The profile is checked again on the next status read.
        let mut session = Session::new(saved.profile.clone(), &token);
        session.checked = std::time::Instant::now()
            .checked_sub(std::time::Duration::from_secs(61))
            .unwrap_or(session.checked);
        *cached = Some(session);
        return Ok(current);
    }
    saved.profile = current["profile"].clone();
    save_to_store(store, &saved, active_client_id)?;
    *cached = Some(Session::new(saved.profile.clone(), &token));
    Ok(current)
}

// The frontend receives only presentation fields, never native credentials.
fn public_status(current: Value) -> Value {
    let profile = &current["profile"];
    let id = profile["id"].as_str().filter(|id| !id.is_empty());
    json!({
        "signedIn": id.is_some(),
        "authorId": id,
        "displayName": profile["name"].as_str(),
        "email": profile["email"].as_str(),
        "offline": current["offline"].as_bool().unwrap_or(false)
    })
}

#[derive(Deserialize, Serialize)]
pub struct AuthorProfileUpdate {
    url: String,
    label: String,
}

#[tauri::command]
pub async fn community_account_author_profile(
    update: Option<AuthorProfileUpdate>,
) -> Result<serde_json::Value, crate::diagnostics::CommandError> {
    let result: ApiResult = async {
        let endpoint = url::Url::parse(&issuer()?)
            .and_then(|url| url.join("/api/account/author-profile"))
            .map_err(ApiError::invalid)?;
        let http = http()?;
        let token = access_token().await?;
        let request = match update {
            Some(link) => http
                .put(endpoint)
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .body(serde_json::to_string(&link).map_err(ApiError::invalid)?),
            None => http.get(endpoint),
        };
        let unavailable = || ApiError::new("unavailable", crate::i18n::t("s.accountUnavailable"));
        let response = request
            .bearer_auth(token)
            .send()
            .await
            .map_err(|_| unavailable())?;
        match response.status().as_u16() {
            200 => {
                let body = response.text().await.map_err(|_| unavailable())?;
                serde_json::from_str(&body).map_err(|_| unavailable())
            }
            400 => Err(ApiError::new(
                "invalid_author_link",
                crate::i18n::t("s.accountLinkInvalid"),
            )),
            401 => Err(ApiError::new(
                "unauthorized",
                crate::i18n::t("s.accountSignInRequired"),
            )),
            429 => Err(ApiError::new(
                "rate_limited",
                crate::i18n::t("s.accountRetryLater"),
            )),
            _ => Err(unavailable()),
        }
    }
    .await;
    result.map_err(|error| {
        crate::diagnostics::CommandError::api("community_account_author_profile", error)
    })
}

#[tauri::command]
pub async fn community_account_status(
) -> Result<serde_json::Value, crate::diagnostics::CommandError> {
    let result: ApiResult = async { current().await.map(public_status) }.await;
    result.map_err(|error| crate::diagnostics::CommandError::api("community_account_status", error))
}

#[tauri::command]
pub async fn community_account_sign_in(
    app: tauri::AppHandle,
) -> Result<serde_json::Value, crate::diagnostics::CommandError> {
    let result: ApiResult = async { sign_in(app).await.map(public_status) }.await;
    result
        .map_err(|error| crate::diagnostics::CommandError::api("community_account_sign_in", error))
}

#[tauri::command]
pub async fn community_account_sign_out(
) -> Result<serde_json::Value, crate::diagnostics::CommandError> {
    let result: ApiResult = async {
        CANCEL.store(true, Ordering::Release);
        let issuer = issuer()?;
        let mut cached = cache().lock().await;
        let active_client_id = client_id();
        let saved = load(&issuer).unwrap_or_else(|_| {
            crate::logging::shell_log!("Account credential could not be read before sign-out");
            None
        });
        let result = revoke_before_clear(&issuer, saved.as_ref(), || {
            clear_store_entries(&KeyringStore, &issuer, saved.as_ref(), &active_client_id)
        })
        .await;
        *cached = None;
        result?;
        Ok(public_status(json!({"profile": null})))
    }
    .await;
    result
        .map_err(|error| crate::diagnostics::CommandError::api("community_account_sign_out", error))
}

#[cfg(test)]
mod cancellation_tests {
    use super::*;
    #[tokio::test]
    async fn cancellation_drops_a_pending_request() {
        let cancel = AtomicBool::new(false);
        let wait = cancelable_request(
            std::future::pending::<Result<(), ()>>(),
            &cancel,
            "offline",
            "Offline",
        );
        let stop = async {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            cancel.store(true, Ordering::Release);
        };
        let (result, _) = tokio::time::timeout(std::time::Duration::from_secs(1), async {
            tokio::join!(wait, stop)
        })
        .await
        .unwrap();
        assert_eq!(result.unwrap_err().code, "canceled");
    }
    #[tokio::test]
    async fn canceled_request_does_not_report_a_network_error() {
        let cancel = AtomicBool::new(true);
        let result =
            cancelable_request(async { Err::<(), ()>(()) }, &cancel, "offline", "Offline").await;
        assert_eq!(result.unwrap_err().code, "canceled");
    }
}

#[cfg(test)]
mod revocation_tests {
    use super::*;
    use std::sync::{atomic::AtomicBool, Arc};

    #[tokio::test]
    async fn revoke_posts_refresh_form_before_clearing_even_on_provider_failure() {
        for status in ["200 OK", "503 Service Unavailable"] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}/api/auth", listener.local_addr().unwrap());
            let received = Arc::new(AtomicBool::new(false));
            let seen = received.clone();
            let server = tokio::spawn(async move {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut bytes = Vec::new();
                loop {
                    let mut buf = [0u8; 1024];
                    let n = socket.read(&mut buf).await.unwrap();
                    assert!(n > 0);
                    bytes.extend_from_slice(&buf[..n]);
                    if let Some(end) = bytes.windows(4).position(|v| v == b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&bytes[..end]).to_lowercase();
                        let len: usize = head
                            .lines()
                            .find_map(|l| l.strip_prefix("content-length: "))
                            .unwrap()
                            .parse()
                            .unwrap();
                        if bytes.len() < end + 4 + len {
                            continue;
                        }
                        assert!(head.starts_with("post /api/auth/oauth2/revoke http/1.1"));
                        assert!(head.contains("content-type: application/x-www-form-urlencoded"));
                        let form: std::collections::HashMap<_, _> =
                            url::form_urlencoded::parse(&bytes[end + 4..])
                                .into_owned()
                                .collect();
                        assert_eq!(form["token"], "test-refresh+secret");
                        assert_eq!(form["token_type_hint"], "refresh_token");
                        assert_eq!(form["client_id"], "tm-desktop-v1");
                        seen.store(true, Ordering::SeqCst);
                        socket.write_all(format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes()).await.unwrap();
                        break;
                    }
                }
            });
            let saved = Saved {
                issuer: url.clone(),
                client_id: Some("tm-desktop-v1".into()),
                refresh: "test-refresh+secret".into(),
                profile: json!({}),
            };
            let mut cleared = false;
            revoke_before_clear(&url, Some(&saved), || {
                assert!(received.load(Ordering::SeqCst));
                cleared = true;
                Ok(())
            })
            .await
            .unwrap();
            assert!(cleared);
            server.await.unwrap();
        }
    }

    #[tokio::test]
    async fn disconnected_revoke_and_missing_session_still_clear_locally() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let issuer = format!("http://{}/api/auth", listener.local_addr().unwrap());
        drop(listener);
        let saved = Saved {
            issuer: issuer.clone(),
            client_id: Some(DEFAULT_CLIENT_ID.into()),
            refresh: "test-only".into(),
            profile: json!({}),
        };
        for session in [Some(&saved), None] {
            let mut cleared = false;
            revoke_before_clear(&issuer, session, || {
                cleared = true;
                Ok(())
            })
            .await
            .unwrap();
            assert!(cleared);
        }
    }
}

#[cfg(test)]
mod restoration_tests {
    use super::*;
    use openidconnect::UserInfoError;
    use std::io;

    #[test]
    fn transient_user_info_failure_keeps_the_verified_profile_offline() {
        let profile = json!({"id": "saved-subject", "name": "Saved account"});
        let disconnected = UserInfoError::Request(io::Error::from(io::ErrorKind::TimedOut));
        let result = profile_after_user_info(&profile, Err(disconnected)).unwrap();
        assert_eq!(result, json!({"profile": profile, "offline": true}));
        for status in [408, 429, 500, 503] {
            let failure = UserInfoError::<io::Error>::Response(
                reqwest::StatusCode::from_u16(status).unwrap(),
                Vec::new(),
                String::new(),
            );
            assert_eq!(
                profile_after_user_info(&profile, Err(failure)).unwrap(),
                result
            );
        }
    }

    #[test]
    fn invalid_user_info_is_not_treated_as_an_offline_session() {
        let profile = json!({"id": "saved-subject"});
        let denied = UserInfoError::<io::Error>::Response(
            reqwest::StatusCode::UNAUTHORIZED,
            Vec::new(),
            String::new(),
        );
        assert!(profile_after_user_info(&profile, Err(denied)).is_err());
        let mismatched = CoreUserInfoClaims::from_json::<io::Error>(
            br#"{"sub":"different-subject"}"#,
            Some(&SubjectIdentifier::new("saved-subject".into())),
        );
        assert!(mismatched.is_err());
        assert!(profile_after_user_info(&profile, mismatched).is_err());
        let malformed = CoreUserInfoClaims::from_json::<io::Error>(b"{}", None);
        assert!(profile_after_user_info(&profile, malformed).is_err());
    }

    #[test]
    fn verified_user_info_replaces_the_offline_profile() {
        let info = CoreUserInfoClaims::from_json::<io::Error>(
            br#"{"sub":"saved-subject","name":"Updated name"}"#,
            Some(&SubjectIdentifier::new("saved-subject".into())),
        );
        let result = profile_after_user_info(&json!({"id": "saved-subject"}), info).unwrap();
        assert_eq!(result["offline"], false);
        assert_eq!(result["profile"]["id"], "saved-subject");
        assert_eq!(result["profile"]["name"], "Updated name");
    }
}

#[cfg(test)]
mod status_tests {
    use super::*;
    #[test]
    fn status_exposes_profile_fields_only() {
        assert_eq!(
            public_status(json!({"profile": null})),
            json!({
                "signedIn": false, "authorId": null, "displayName": null, "email": null, "offline": false
            })
        );
        let status = public_status(
            json!({"profile": {"id": "subject", "name": "Test", "email": "test@example.invalid"}, "offline": true, "refresh": "private"}),
        );
        assert_eq!(
            status,
            json!({"signedIn": true, "authorId": "subject", "displayName": "Test", "email": "test@example.invalid", "offline": true})
        );
    }
}

#[cfg(test)]
mod client_id_migration_tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct MemoryStore {
        entries: Mutex<HashMap<String, String>>,
    }

    impl MemoryStore {
        fn get_raw(&self, key: &str) -> Option<String> {
            self.entries.lock().unwrap().get(key).cloned()
        }
    }

    impl CredentialStore for MemoryStore {
        fn get(&self, key: &str) -> ApiResult<Option<String>> {
            Ok(self.entries.lock().unwrap().get(key).cloned())
        }

        fn set(&self, key: &str, value: &str) -> ApiResult<()> {
            self.entries
                .lock()
                .unwrap()
                .insert(key.to_owned(), value.to_owned());
            Ok(())
        }

        fn delete(&self, key: &str) -> ApiResult<()> {
            self.entries.lock().unwrap().remove(key);
            Ok(())
        }
    }

    async fn read_http_request(socket: &mut tokio::net::TcpStream) -> (String, Vec<u8>) {
        let mut bytes = Vec::new();
        loop {
            let mut buf = [0u8; 2048];
            let n = socket.read(&mut buf).await.unwrap();
            assert!(n > 0);
            bytes.extend_from_slice(&buf[..n]);
            if let Some(end) = bytes.windows(4).position(|v| v == b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&bytes[..end]).to_string();
                let len: usize = head
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        name.eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse().ok())
                            .flatten()
                    })
                    .unwrap_or(0);
                if bytes.len() < end + 4 + len {
                    continue;
                }
                return (head, bytes[end + 4..end + 4 + len].to_vec());
            }
        }
    }

    #[test]
    fn new_install_uses_product_client_id_and_restricts_override_to_debug() {
        assert_eq!(resolve_client_id(None, true), "tm-gpt-sovits-fabric");
        assert_eq!(resolve_client_id(None, false), "tm-gpt-sovits-fabric");
        assert_eq!(
            resolve_client_id(Some("tm-custom-dev"), true),
            "tm-custom-dev"
        );
        assert_eq!(
            resolve_client_id(Some("tm-custom-dev"), false),
            "tm-gpt-sovits-fabric"
        );
        assert_eq!(resolve_client_id(Some("   "), true), "tm-gpt-sovits-fabric");

        let store = MemoryStore::default();
        let issuer = "https://account.turingmirror.com/api/auth";
        assert!(load_from_store(&store, issuer, DEFAULT_CLIENT_ID)
            .unwrap()
            .is_none());

        let saved = Saved {
            issuer: issuer.into(),
            client_id: None,
            refresh: "fresh-refresh".into(),
            profile: json!({"id": "user-1", "name": "Alice"}),
        };
        save_signed_in_session(&store, &saved, DEFAULT_CLIENT_ID).unwrap();

        let new_key = entry_key(issuer, "tm-gpt-sovits-fabric");
        assert!(store.get_raw(&new_key).is_some());
        let loaded = load_from_store(&store, issuer, DEFAULT_CLIENT_ID)
            .unwrap()
            .unwrap();
        assert_eq!(loaded.client_id.as_deref(), Some("tm-gpt-sovits-fabric"));
    }

    #[tokio::test]
    async fn legacy_entry_is_migrated_and_refreshed_with_legacy_client_id() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let issuer = format!("{base}/api/auth");
        let observed_client_id = Arc::new(Mutex::new(None::<String>));
        let observed_refresh = Arc::new(Mutex::new(None::<String>));
        let server_issuer = issuer.clone();
        let server_cid = observed_client_id.clone();
        let server_ref = observed_refresh.clone();

        let server = tokio::spawn(async move {
            for _ in 0..4 {
                let (mut socket, _) = listener.accept().await.unwrap();
                let (head, body) = read_http_request(&mut socket).await;
                let request_line = head.lines().next().unwrap_or("");
                let json_body = if request_line
                    .starts_with("GET /api/auth/.well-known/openid-configuration ")
                {
                    json!({
                        "issuer": server_issuer,
                        "authorization_endpoint": format!("{server_issuer}/oauth2/authorize"),
                        "token_endpoint": format!("{server_issuer}/oauth2/token"),
                        "userinfo_endpoint": format!("{server_issuer}/oauth2/userinfo"),
                        "jwks_uri": format!("{server_issuer}/oauth2/jwks"),
                        "response_types_supported": ["code"],
                        "subject_types_supported": ["public"],
                        "id_token_signing_alg_values_supported": ["RS256"]
                    })
                    .to_string()
                } else if request_line.starts_with("GET /api/auth/oauth2/jwks ") {
                    json!({ "keys": [] }).to_string()
                } else if request_line.starts_with("POST /api/auth/oauth2/token ") {
                    let form: HashMap<String, String> =
                        url::form_urlencoded::parse(&body).into_owned().collect();
                    *server_cid.lock().unwrap() = form.get("client_id").cloned();
                    *server_ref.lock().unwrap() = form.get("refresh_token").cloned();
                    json!({
                        "access_token": "new-access-token",
                        "token_type": "Bearer",
                        "expires_in": 3600,
                        "refresh_token": "legacy-refresh-rotated"
                    })
                    .to_string()
                } else if request_line.starts_with("GET /api/auth/oauth2/userinfo ") {
                    json!({
                        "sub": "legacy-user",
                        "name": "Legacy User",
                        "email": "legacy@example.invalid",
                        "email_verified": true
                    })
                    .to_string()
                } else {
                    panic!("unexpected request: {request_line}");
                };
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{json_body}",
                    json_body.len()
                );
                socket.write_all(response.as_bytes()).await.unwrap();
            }
        });

        let store = MemoryStore::default();
        let legacy_key = entry_key(&issuer, LEGACY_CLIENT_ID);
        // Simulate pre-migration entry without client_id field.
        store
            .set(
                &legacy_key,
                &json!({
                    "issuer": issuer,
                    "refresh": "legacy-refresh-initial",
                    "profile": {"id": "legacy-user", "name": "Old Name"}
                })
                .to_string(),
            )
            .unwrap();

        let mut cached = None;
        let status =
            refresh_session_with_store(issuer.clone(), &mut cached, &store, DEFAULT_CLIENT_ID)
                .await
                .unwrap();
        server.await.unwrap();

        assert_eq!(status["offline"], false);
        assert_eq!(status["profile"]["id"], "legacy-user");
        assert_eq!(status["profile"]["name"], "Legacy User");
        assert_eq!(
            observed_client_id.lock().unwrap().as_deref(),
            Some("tm-desktop-v1")
        );
        assert_eq!(
            observed_refresh.lock().unwrap().as_deref(),
            Some("legacy-refresh-initial")
        );

        let reloaded = load_from_store(&store, &issuer, DEFAULT_CLIENT_ID)
            .unwrap()
            .unwrap();
        assert_eq!(reloaded.client_id.as_deref(), Some("tm-desktop-v1"));
        assert_eq!(reloaded.refresh, "legacy-refresh-rotated");
        assert!(store
            .get_raw(&entry_key(&issuer, DEFAULT_CLIENT_ID))
            .is_none());
    }

    #[test]
    fn sign_in_after_migration_saves_new_key_and_removes_old_entry() {
        let store = MemoryStore::default();
        let issuer = "https://account.turingmirror.com/api/auth";
        let legacy_key = entry_key(issuer, LEGACY_CLIENT_ID);
        let new_key = entry_key(issuer, DEFAULT_CLIENT_ID);

        store
            .set(
                &legacy_key,
                &json!({
                    "issuer": issuer,
                    "refresh": "legacy-refresh",
                    "profile": {"id": "legacy-user", "name": "Legacy"}
                })
                .to_string(),
            )
            .unwrap();

        let migrated = load_from_store(&store, issuer, DEFAULT_CLIENT_ID)
            .unwrap()
            .unwrap();
        assert_eq!(migrated.client_id.as_deref(), Some("tm-desktop-v1"));

        let new_session = Saved {
            issuer: issuer.into(),
            client_id: Some(DEFAULT_CLIENT_ID.into()),
            refresh: "new-product-refresh".into(),
            profile: json!({"id": "legacy-user", "name": "Updated"}),
        };
        save_signed_in_session(&store, &new_session, DEFAULT_CLIENT_ID).unwrap();

        assert!(store.get_raw(&legacy_key).is_none());
        assert!(store.get_raw(&new_key).is_some());

        let reloaded = load_from_store(&store, issuer, DEFAULT_CLIENT_ID)
            .unwrap()
            .unwrap();
        assert_eq!(reloaded.client_id.as_deref(), Some("tm-gpt-sovits-fabric"));
        assert_eq!(reloaded.refresh, "new-product-refresh");
    }
}
