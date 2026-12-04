//! Optional, loopback-only OpenAI speech endpoint, separate from the local API.

use std::{
    collections::hash_map::RandomState,
    convert::Infallible,
    hash::BuildHasher,
    net::{Ipv4Addr, SocketAddr},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, OnceLock,
    },
    time::{Duration, Instant},
};

use http_body_util::{BodyExt, Full, Limited};
use hyper::{
    body::{Bytes, Incoming},
    header::{self, HeaderValue},
    server::conn::http1,
    service::service_fn,
    Method, Request, Response, StatusCode,
};
use hyper_util::rt::TokioIo;
use serde_json::{json, Map, Value};
use tokio::{net::TcpListener, sync::oneshot, task::JoinSet};

use crate::{config, diagnostics, paths, synth};

const DEFAULT_PORT: u16 = 9881;
const MAX_BODY: usize = 1024 * 1024;
const MAX_INPUT: usize = 4096;
const DEFAULT_BUSY_TIMEOUT_SECS: u64 = 120;
const POLL_INTERVAL: Duration = Duration::from_millis(50);
static SYNTHESIS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
static CONTROL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn max_body() -> usize {
    config::positive_limit("GSV_OPENAI_MAX_BODY_BYTES", MAX_BODY as u64).min(usize::MAX as u64)
        as usize
}
fn max_input() -> usize {
    config::positive_limit("GSV_OPENAI_MAX_INPUT_CHARS", MAX_INPUT as u64).min(usize::MAX as u64)
        as usize
}
fn busy_timeout() -> Duration {
    Duration::from_secs(config::positive_limit(
        "GSV_OPENAI_BUSY_TIMEOUT_SECS",
        DEFAULT_BUSY_TIMEOUT_SECS,
    ))
}
static API: OnceLock<Arc<Api>> = OnceLock::new();
static STATE: Mutex<ServiceState> = Mutex::new(ServiceState {
    enabled: false,
    port: DEFAULT_PORT,
    error: None,
    server: None,
});

type HttpResponse = Response<Full<Bytes>>;
type ApiResult<T> = Result<T, ApiError>;
type Render = dyn Fn(&PreparedSpeech, &Path, &Cancellation) -> ApiResult<PathBuf> + Send + Sync;

#[derive(Debug)]
struct ApiError {
    status: StatusCode,
    code: &'static str,
    message: &'static str,
}

impl ApiError {
    fn invalid(code: &'static str, message: &'static str) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            code,
            message,
        }
    }

    fn unavailable(code: &'static str, message: &'static str) -> Self {
        Self {
            status: StatusCode::SERVICE_UNAVAILABLE,
            code,
            message,
        }
    }

    fn busy() -> Self {
        Self {
            status: StatusCode::CONFLICT,
            code: "busy",
            message: "Speech synthesis is busy.",
        }
    }

    fn failed() -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            code: "synthesis_failed",
            message: "Speech synthesis failed.",
        }
    }

    fn cancelled() -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            code: "cancelled",
            message: "Speech synthesis was cancelled.",
        }
    }

    fn response(self) -> HttpResponse {
        let message = if self.message.starts_with("s.") {
            crate::i18n::t(self.message)
        } else {
            self.message.to_owned()
        };
        json_response(
            self.status,
            json!({"error": {
                "message": message,
                "type": if self.status.is_server_error() { "server_error" } else { "invalid_request_error" },
                "code": self.code,
            }}),
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum AudioFormat {
    Mp3,
    Wav,
    Flac,
    Opus,
    Aac,
    Pcm,
}

impl AudioFormat {
    fn parse(value: Option<&Value>) -> ApiResult<Self> {
        match value {
            None => Ok(Self::Mp3),
            Some(Value::String(s)) => match s.as_str() {
                "mp3" => Ok(Self::Mp3),
                "wav" => Ok(Self::Wav),
                "flac" => Ok(Self::Flac),
                "opus" => Ok(Self::Opus),
                "aac" => Ok(Self::Aac),
                "pcm" => Ok(Self::Pcm),
                _ => Err(ApiError::invalid(
                    "invalid_format",
                    "The response format is not supported.",
                )),
            },
            _ => Err(ApiError::invalid(
                "invalid_format",
                "The response format must be a string.",
            )),
        }
    }

    /// The synthesis worker writes only wav and flac; other formats are converted from wav.
    fn synthesis_format(self) -> &'static str {
        match self {
            Self::Flac => "flac",
            _ => "wav",
        }
    }

    fn content_type(self) -> &'static str {
        match self {
            Self::Mp3 => "audio/mpeg",
            Self::Wav => "audio/wav",
            Self::Flac => "audio/flac",
            Self::Opus => "audio/ogg",
            Self::Aac => "audio/aac",
            Self::Pcm => "audio/pcm",
        }
    }

    fn conversion_args(self) -> &'static [&'static str] {
        match self {
            Self::Mp3 => &["-c:a", "libmp3lame", "-b:a", "128k", "-f", "mp3"],
            Self::Opus => &["-c:a", "libopus", "-f", "ogg"],
            Self::Aac => &["-c:a", "aac", "-f", "adts"],
            Self::Pcm => &["-f", "s16le", "-ac", "1", "-ar", "24000"],
            _ => &[],
        }
    }
}

#[derive(Debug)]
struct SpeechRequest {
    input: String,
    voice: String,
    format: AudioFormat,
    speed: Option<f64>,
}

impl SpeechRequest {
    fn parse(body: &[u8]) -> ApiResult<Self> {
        let value: Value = serde_json::from_slice(body).map_err(|_| {
            ApiError::invalid("invalid_json", "The request body must be valid JSON.")
        })?;
        let input = value["input"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| {
                ApiError::invalid("invalid_input", "The input must be a nonempty string.")
            })?;
        if input.chars().count() > max_input() {
            return Err(ApiError::invalid("input_too_long", "s.openaiInputTooLong"));
        }
        let voice = value["voice"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| {
                ApiError::invalid("invalid_voice", "The voice must be a nonempty string.")
            })?;
        let speed = value
            .get("speed")
            .map(|v| {
                v.as_f64().map(|s| s.clamp(0.5, 2.0)).ok_or_else(|| {
                    ApiError::invalid("invalid_speed", "The speed must be a number.")
                })
            })
            .transpose()?;
        // Model and Authorization are compatibility metadata and are ignored.
        Ok(Self {
            input: input.into(),
            voice: voice.into(),
            format: AudioFormat::parse(value.get("response_format"))?,
            speed,
        })
    }
}

fn select_role<'a>(roles: &'a [Value], voice: &str) -> ApiResult<&'a Value> {
    roles
        .iter()
        .find(|role| role["id"].as_str() == Some(voice))
        .or_else(|| {
            roles.iter().find(|role| {
                role["name"]
                    .as_str()
                    .is_some_and(|name| name.to_lowercase() == voice.to_lowercase())
            })
        })
        .ok_or(ApiError {
            status: StatusCode::NOT_FOUND,
            code: "voice_not_found",
            message: "The requested voice was not found.",
        })
}

fn normalize_wav(wav: &str) -> String {
    wav.replace('\\', "/").trim_start_matches("./").to_string()
}

fn select_reference<'a>(
    role: &'a Value,
    cfg: &Map<String, Value>,
    probe: Option<&Path>,
) -> ApiResult<&'a Value> {
    let primary = cfg
        .get(&format!(
            "synth_references:{}",
            role["id"].as_str().unwrap_or_default()
        ))
        .and_then(|v| v["primary"].as_str())
        .and_then(|v| serde_json::from_str::<Value>(v).ok())
        .and_then(|v| v.get(1)?.as_str().map(normalize_wav));
    let rows = || {
        role["lists"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|list| list["rows"].as_array().into_iter().flatten())
    };
    let usable = |row: &&Value| row["text"].as_str().is_some_and(|t| !t.trim().is_empty());
    primary
        .and_then(|wav| {
            rows().find(|row| row["wav"].as_str().is_some_and(|v| normalize_wav(v) == wav))
        })
        // Like the synthesis page, skip references the model rejects for their length.
        .or_else(|| {
            rows()
                .filter(usable)
                .take(PROBE_LIMIT)
                .find(|row| reference_fits(row["abs"].as_str().map(Path::new), probe))
        })
        .or_else(|| rows().find(usable))
        .or_else(|| rows().next())
        .ok_or_else(|| {
            ApiError::invalid(
                "no_reference",
                "The requested voice has no reference audio.",
            )
        })
}

/// The inference model accepts reference audio from 3 to 10 seconds.
const REF_SECONDS: std::ops::RangeInclusive<f64> = 3.0..=10.0;

/// How many candidate references are measured before falling back to the first one.
const PROBE_LIMIT: usize = 20;

/// A reference whose length cannot be read counts as usable, as on the synthesis page.
fn reference_fits(path: Option<&Path>, probe: Option<&Path>) -> bool {
    path.and_then(|p| wav_seconds(p).or_else(|| probe_seconds(probe?, p)))
        .is_none_or(|seconds| REF_SECONDS.contains(&seconds))
}

/// Reads the length of any audio file with ffprobe.
fn probe_seconds(probe: &Path, path: &Path) -> Option<f64> {
    let mut command = Command::new(probe);
    command
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "csv=p=0",
        ])
        .arg(path)
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let output = command.output().ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().parse().ok())
        .flatten()
}

/// Reads the length of a RIFF WAVE file from its header.
fn wav_seconds(path: &Path) -> Option<f64> {
    use std::io::Read;
    let mut head = Vec::with_capacity(4096);
    std::fs::File::open(path)
        .ok()?
        .take(4096)
        .read_to_end(&mut head)
        .ok()?;
    if head.get(0..4)? != b"RIFF" || head.get(8..12)? != b"WAVE" {
        return None;
    }
    let u32_at = |i: usize| Some(u32::from_le_bytes(head.get(i..i + 4)?.try_into().ok()?));
    let (mut at, mut byte_rate) = (12, None);
    while at + 8 <= head.len() {
        let (id, size) = (&head[at..at + 4], u32_at(at + 4)? as usize);
        if id == b"fmt " {
            byte_rate = u32_at(at + 16).filter(|r| *r > 0);
        } else if id == b"data" {
            return Some(size as f64 / f64::from(byte_rate?));
        }
        at += 8 + size + (size & 1);
    }
    None
}

fn merge_params(role: &Value, cfg: &Map<String, Value>, speed: Option<f64>) -> Value {
    let mut params = role["params"].as_object().cloned().unwrap_or_default();
    if let Some(saved) = cfg
        .get("synth_role_params")
        .and_then(|v| v.get(role["id"].as_str().unwrap_or_default()))
        .and_then(Value::as_object)
    {
        params.extend(saved.clone());
    }
    if let Some(speed) = speed {
        params.insert("speed".into(), json!(speed));
    }
    params.entry("text_lang").or_insert(json!("auto"));
    Value::Object(params)
}

fn configured_backend(cfg: &Map<String, Value>) -> &'static str {
    if cfg.get("synth_backend").and_then(Value::as_str) == Some("vulkan") {
        "vulkan"
    } else {
        "cuda"
    }
}

struct PreparedSpeech {
    request: SpeechRequest,
    id: String,
    name: String,
    version: String,
    role_dir: PathBuf,
    reference: String,
    ref_text: String,
    ref_lang: String,
    params: Value,
    backend: &'static str,
    ffmpeg: Option<PathBuf>,
}

fn prepare(root: &Path, request: SpeechRequest) -> ApiResult<PreparedSpeech> {
    let characters = synth::list_characters(root);
    let role = select_role(
        characters["roles"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or(&[]),
        &request.voice,
    )?;
    let id = role["id"].as_str().unwrap_or_default();
    let (role_dir, _) = synth::find_character_config(root, id).ok_or(ApiError {
        status: StatusCode::NOT_FOUND,
        code: "voice_not_found",
        message: "The requested voice was not found.",
    })?;
    let cfg = config::read(root);
    let probe = paths::audio_tool(root, "ffprobe");
    let row = select_reference(role, &cfg, probe.as_deref())?;
    if !paths::runtime_ready(root) {
        return Err(ApiError::unavailable(
            "runtime_missing",
            "The synthesis runtime is not installed.",
        ));
    }
    let ffmpeg = if request.format.conversion_args().is_empty() {
        None
    } else {
        Some(paths::audio_tool(root, "ffmpeg").ok_or_else(|| {
            ApiError::unavailable(
                "audio_tools_missing",
                "The audio conversion tools are not installed.",
            )
        })?)
    };
    Ok(PreparedSpeech {
        id: id.into(),
        name: role["name"].as_str().unwrap_or(id).into(),
        version: role["version"].as_str().unwrap_or("v2ProPlus").into(),
        role_dir,
        reference: row["abs"].as_str().unwrap_or_default().into(),
        ref_text: row["text"].as_str().unwrap_or_default().into(),
        ref_lang: row["lang"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or("auto")
            .into(),
        params: merge_params(role, &cfg, request.speed),
        backend: configured_backend(&cfg),
        request,
        ffmpeg,
    })
}

struct Cancellation {
    owner: String,
    cancelled: AtomicBool,
}

impl Cancellation {
    fn new() -> Self {
        Self {
            owner: format!(
                "openai-{:016x}",
                RandomState::new().hash_one(crate::role_assets::unique())
            ),
            cancelled: AtomicBool::new(false),
        }
    }

    fn check(&self) -> ApiResult<()> {
        if self.cancelled.load(Ordering::SeqCst) {
            Err(ApiError::cancelled())
        } else {
            Ok(())
        }
    }

    fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        synth::cancel_for(Some(&self.owner));
    }
}

// Dropping a Hyper request future (disconnect or server stop) cancels only its owner.
struct CancelOnDrop(Arc<Cancellation>);
impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

struct OutputDirectory(PathBuf);
impl OutputDirectory {
    fn create(root: &Path, owner: &str) -> ApiResult<Self> {
        let parent = paths::user_data(root).join("api/openai");
        std::fs::create_dir_all(&parent).map_err(|_| ApiError::failed())?;
        let path = parent.join(owner);
        std::fs::create_dir(&path).map_err(|_| ApiError::failed())?;
        Ok(Self(path))
    }
}
impl Drop for OutputDirectory {
    fn drop(&mut self) {
        if let Err(error) = std::fs::remove_dir_all(&self.0) {
            crate::logging::shell_log!("OpenAI audio cleanup failed: {error}");
        }
    }
}

fn wait_until_idle(
    deadline: Instant,
    cancel: &Cancellation,
    busy: impl Fn() -> bool,
) -> ApiResult<()> {
    loop {
        cancel.check()?;
        if !busy() {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(ApiError::busy());
        }
        std::thread::sleep(POLL_INTERVAL);
    }
}

fn synthesize(
    app: &tauri::AppHandle,
    root: &Path,
    job: &PreparedSpeech,
    output: &Path,
    cancel: &Cancellation,
) -> ApiResult<PathBuf> {
    let mut opts = json!({"owner": cancel.owner, "job_id": cancel.owner, "output_dir": output,
        "backend": job.backend, "format": job.request.format.synthesis_format(), "role_name": job.name});
    // SynthPage also falls back to CUDA when this request cannot use Vulkan.
    if job.backend == "vulkan"
        && crate::gsv_cpp::request_error(
            root,
            &job.version,
            &job.request.input,
            &job.ref_text,
            &job.ref_lang,
            &job.params,
            false,
            &opts,
        )
        .is_some()
    {
        opts["backend"] = json!("cuda");
    }
    let result = synth::synthesize(
        app,
        root,
        &job.id,
        &job.role_dir,
        &job.version,
        &job.request.input,
        &job.reference,
        &job.ref_text,
        &job.ref_lang,
        &job.params,
        false,
        &opts,
    )
    .map_err(|error| {
        // Another producer can take admission after our is_busy check.
        if error == crate::i18n::t("s.synthErrBusy") {
            ApiError::busy()
        } else if error.contains("synth.ref_length") {
            ApiError::invalid(
                "reference_length",
                "The reference audio must be 3 to 10 seconds long. Choose another reference for this voice on the synthesis page.",
            )
        } else {
            ApiError::failed()
        }
    })?;
    cancel.check()?;
    if result["cancelled"].as_bool().unwrap_or(false) {
        return Err(ApiError::cancelled());
    }
    result["out"]
        .as_str()
        .map(PathBuf::from)
        .ok_or_else(ApiError::failed)
}

fn convert_audio(
    ffmpeg: &Path,
    source: &Path,
    output: &Path,
    format: AudioFormat,
    cancel: &Cancellation,
) -> ApiResult<()> {
    let mut command = Command::new(ffmpeg);
    command
        .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-y", "-i"])
        .arg(source)
        .arg("-vn")
        .args(format.conversion_args())
        .arg(output)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let mut child = command.spawn().map_err(|_| ApiError::failed())?;
    loop {
        if cancel.check().is_err() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(ApiError::cancelled());
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                return if status.success() {
                    Ok(())
                } else {
                    Err(ApiError::failed())
                }
            }
            Ok(None) => std::thread::sleep(POLL_INTERVAL),
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(ApiError::failed());
            }
        }
    }
}

struct Api {
    root: PathBuf,
    render: Arc<Render>,
}

const LEGACY_KEY_SERVICE: &str = "TuringMirror.GPTSoVITSFabric.OpenAI";

fn legacy_key_account(root: &Path) -> Result<String, &'static str> {
    use sha2::{Digest, Sha256};
    let root = root
        .canonicalize()
        .map_err(|_| "legacy_key_path_unavailable")?;
    // Match the exact account derivation used by v1b; never enumerate credentials.
    Ok(hex::encode(Sha256::digest(
        root.to_string_lossy().to_lowercase().as_bytes(),
    )))
}

fn credential_removed(result: Result<(), keyring::Error>) -> Result<(), &'static str> {
    match result {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(_) => Err("legacy_key_cleanup_failed"),
    }
}

fn remove_legacy_api_key(root: &Path) -> Result<(), &'static str> {
    let account = legacy_key_account(root)?;
    credential_removed(
        keyring::Entry::new(LEGACY_KEY_SERVICE, &account)
            .and_then(|entry| entry.delete_credential()),
    )
}

fn loopback_host(headers: &hyper::HeaderMap) -> bool {
    let mut values = headers.get_all(header::HOST).iter();
    let Some(value) = values.next().and_then(|v| v.to_str().ok()) else {
        return false;
    };
    if values.next().is_some() || value.contains('@') {
        return false;
    }
    let Ok(authority) = value.parse::<hyper::http::uri::Authority>() else {
        return false;
    };
    let host = authority.host();
    host.eq_ignore_ascii_case("localhost")
        || host
            .trim_start_matches('[')
            .trim_end_matches(']')
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

impl Api {
    async fn speech(self: &Arc<Self>, request: SpeechRequest) -> ApiResult<HttpResponse> {
        let deadline = Instant::now()
            .checked_add(busy_timeout())
            .ok_or_else(ApiError::busy)?;
        let job = prepare(&self.root, request)?;
        let format = job.request.format;
        let cancel = Arc::new(Cancellation::new());
        let _cancel_on_drop = CancelOnDrop(cancel.clone());
        let lock = tokio::time::timeout_at(deadline.into(), SYNTHESIS.lock())
            .await
            .map_err(|_| ApiError::busy())?;
        let api = self.clone();
        let audio = tokio::task::spawn_blocking(move || {
            // Keep serialization and the output directory until the worker has stopped,
            // even if the HTTP future disappears while the blocking call is running.
            let _lock = lock;
            cancel.check()?;
            let output = OutputDirectory::create(&api.root, &cancel.owner)?;
            std::thread::scope(|scope| {
                let (finished, rx) = std::sync::mpsc::channel::<()>();
                let cancellation = &cancel;
                scope.spawn(move || {
                    while matches!(
                        rx.recv_timeout(POLL_INTERVAL),
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout)
                    ) {
                        if cancellation.cancelled.load(Ordering::SeqCst) {
                            // Covers a disconnect just before synth::synthesize sets OWNER.
                            synth::cancel_for(Some(&cancellation.owner));
                        }
                    }
                });
                let result = (|| {
                    let source = loop {
                        wait_until_idle(deadline, &cancel, synth::is_busy)?;
                        match (api.render)(&job, &output.0, &cancel) {
                            Err(error) if error.code == "busy" => {
                                if Instant::now() >= deadline {
                                    return Err(ApiError::busy());
                                }
                                std::thread::sleep(POLL_INTERVAL);
                            }
                            result => break result?,
                        }
                    };
                    cancel.check()?;
                    let audio = if let Some(ffmpeg) = &job.ffmpeg {
                        let converted = output.0.join("converted.audio");
                        convert_audio(ffmpeg, &source, &converted, format, &cancel)?;
                        converted
                    } else {
                        source
                    };
                    std::fs::read(audio).map_err(|_| ApiError::failed())
                })();
                drop(finished);
                result
            })
        })
        .await
        .map_err(|_| ApiError::failed())??;
        let mut response = Response::new(Full::new(Bytes::from(audio)));
        response.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static(format.content_type()),
        );
        Ok(response)
    }

    async fn route(self: &Arc<Self>, request: Request<Incoming>) -> ApiResult<HttpResponse> {
        let (parts, body) = request.into_parts();
        if !loopback_host(&parts.headers) {
            return Err(ApiError {
                status: StatusCode::FORBIDDEN,
                code: "host_rejected",
                message: "s.openaiHostRejected",
            });
        }
        let path = parts.uri.path();
        let known = matches!(path, "/v1/models" | "/v1/audio/voices" | "/v1/audio/speech");
        if parts.method == Method::OPTIONS && known {
            return Ok(Response::builder()
                .status(StatusCode::NO_CONTENT)
                .body(Full::new(Bytes::new()))
                .expect("static response"));
        }
        // Authorization is optional compatibility metadata, as in the original API.
        if parts.method == Method::POST && path == "/v1/audio/speech" {
            let mut types = parts.headers.get_all(header::CONTENT_TYPE).iter();
            let json = types.next().and_then(|v| v.to_str().ok()).is_some_and(|v| {
                v.split(';')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .eq_ignore_ascii_case("application/json")
            });
            if !json || types.next().is_some() {
                return Err(ApiError {
                    status: StatusCode::UNSUPPORTED_MEDIA_TYPE,
                    code: "content_type_rejected",
                    message: "s.openaiJsonRequired",
                });
            }
        }
        let body = Limited::new(body, max_body())
            .collect()
            .await
            .map_err(|_| ApiError::invalid("invalid_body", "s.openaiBodyTooLarge"))?;
        match (&parts.method, path) {
            (&Method::GET, "/v1/models") => Ok(json_response(StatusCode::OK, models())),
            (&Method::GET, "/v1/audio/voices") => {
                let characters = synth::list_characters(&self.root);
                let voices: Vec<_> = characters["roles"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|role| json!({"id": role["id"], "name": role["name"]}))
                    .collect();
                Ok(json_response(StatusCode::OK, json!({"voices": voices})))
            }
            (&Method::POST, "/v1/audio/speech") => {
                self.speech(SpeechRequest::parse(&body.to_bytes())?).await
            }
            _ => Err(ApiError {
                status: StatusCode::NOT_FOUND,
                code: "not_found",
                message: "The requested endpoint was not found.",
            }),
        }
    }

    async fn handle(
        self: Arc<Self>,
        request: Request<Incoming>,
    ) -> Result<HttpResponse, Infallible> {
        let mut origins = request.headers().get_all(header::ORIGIN).iter();
        let origin = origins.next().cloned();
        let origin = if origins.next().is_none() {
            origin
        } else {
            None
        };
        let mut response = self.route(request).await.unwrap_or_else(ApiError::response);
        add_cors(&mut response, origin.as_ref());
        Ok(response)
    }
}

fn models() -> Value {
    json!({
        "object": "list",
        "data": [{ "id": "gpt-sovits", "object": "model", "created": 0, "owned_by": "gpt-sovits-fabric" }],
    })
}

fn json_response(status: StatusCode, value: Value) -> HttpResponse {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Full::new(Bytes::from(value.to_string())))
        .expect("static response headers")
}

fn add_cors(response: &mut HttpResponse, origin: Option<&HeaderValue>) {
    let Some(origin) = origin else {
        return;
    };
    let allowed = origin.to_str().ok().is_some_and(|value| {
        let Ok(url) = url::Url::parse(value) else {
            return false;
        };
        matches!(url.scheme(), "http" | "https")
            && url.origin().ascii_serialization() == value
            && url.username().is_empty()
            && url.password().is_none()
            && url.path() == "/"
            && url.query().is_none()
            && url.fragment().is_none()
            && (matches!(url.host(), Some(url::Host::Domain("localhost")))
                || url.host() == Some(url::Host::Ipv4(Ipv4Addr::LOCALHOST))
                || url.host() == Some(url::Host::Ipv6(std::net::Ipv6Addr::LOCALHOST)))
    });
    if allowed {
        let headers = response.headers_mut();
        headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin.clone());
        headers.insert(
            header::ACCESS_CONTROL_ALLOW_METHODS,
            HeaderValue::from_static("POST, GET, OPTIONS"),
        );
        headers.insert(
            header::ACCESS_CONTROL_ALLOW_HEADERS,
            HeaderValue::from_static("Authorization, Content-Type"),
        );
        headers.insert(header::VARY, HeaderValue::from_static("Origin"));
    }
}

struct Server {
    stop: oneshot::Sender<()>,
    task: tokio::task::JoinHandle<()>,
    address: SocketAddr,
}

impl Server {
    async fn bind(port: u16, api: Arc<Api>) -> Result<Self, &'static str> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))
            .await
            .map_err(|error| {
                if error.kind() == std::io::ErrorKind::AddrInUse {
                    "port_in_use"
                } else {
                    "start_failed"
                }
            })?;
        let address = listener.local_addr().map_err(|_| "start_failed")?;
        let (stop, mut stopped) = oneshot::channel();
        let task = tokio::spawn(async move {
            let mut connections = JoinSet::new();
            loop {
                tokio::select! {
                    biased;
                    _ = &mut stopped => break,
                    Some(_) = connections.join_next(), if !connections.is_empty() => {},
                    accepted = listener.accept() => {
                        let Ok((stream, _)) = accepted else { break; };
                        let api = api.clone();
                        connections.spawn(async move {
                            // half_close(false) lets EOF drop the in-flight service future.
                            let service = service_fn(move |request| api.clone().handle(request));
                            let _ = http1::Builder::new()
                                .half_close(false)
                                .serve_connection(TokioIo::new(stream), service)
                                .await;
                        });
                    }
                }
            }
            drop(listener);
            connections.abort_all();
            while connections.join_next().await.is_some() {}
        });
        Ok(Self {
            stop,
            task,
            address,
        })
    }

    async fn stop(self) {
        let _ = self.stop.send(());
        let _ = self.task.await;
    }
}

struct ServiceState {
    enabled: bool,
    port: u16,
    error: Option<&'static str>,
    server: Option<Server>,
}

pub(crate) fn status() -> Value {
    let state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let running = state.server.as_ref().is_some_and(|s| !s.task.is_finished());
    let error = state.error.or(if state.enabled && !running {
        Some("start_failed")
    } else {
        None
    });
    json!({"enabled": state.enabled, "port": state.port, "running": running,
        "url": format!("http://127.0.0.1:{}/v1", state.port), "error": error})
}

async fn replace_server(api: Arc<Api>, enabled: bool, port: u16) -> Value {
    let old = STATE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .server
        .take();
    if let Some(server) = old {
        server.stop().await;
    }
    let server = if enabled {
        Some(Server::bind(port, api).await)
    } else {
        None
    };
    {
        let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
        state.enabled = enabled;
        state.port = port;
        state.error = None;
        match server {
            Some(Ok(server)) => {
                state.port = server.address.port();
                state.server = Some(server);
            }
            Some(Err(error)) => state.error = Some(error),
            None => {}
        }
    }
    status()
}

pub(crate) async fn set(enabled: bool, port: u16) -> Result<Value, diagnostics::CommandError> {
    if port < 1024 {
        return Err(diagnostics::CommandError::api(
            "openai_api_set",
            trm_app_protocol::ApiError::new(
                "port_invalid",
                "The port must be between 1024 and 65535.",
            ),
        ));
    }
    let _control = CONTROL.lock().await;
    let api = API
        .get()
        .cloned()
        .ok_or_else(|| diagnostics::CommandError::new("openai_api_set", "start_failed".into()))?;
    config::update(
        &api.root,
        json!({"openai_api_enabled": enabled, "openai_api_port": port})
            .as_object()
            .unwrap()
            .clone(),
    )
    .map_err(|e| diagnostics::CommandError::new("openai_api_set", e))?;
    Ok(replace_server(api, enabled, port).await)
}

pub(crate) fn start(app: &tauri::AppHandle, root: PathBuf) {
    // Retire only this instance's old API key, even when the API is disabled.
    // Storage errors are logged without credentials and never gate the service.
    if let Err(reason) = remove_legacy_api_key(&root) {
        crate::logging::shell_log!("OpenAI legacy credential cleanup: {reason}");
    }
    let cfg = config::read(&root);
    let app = app.clone();
    let render_root = root.clone();
    let api = Arc::new(Api {
        root,
        render: Arc::new(move |job, output, cancel| {
            synthesize(&app, &render_root, job, output, cancel)
        }),
    });
    let _ = API.set(api.clone());
    let enabled = cfg
        .get("openai_api_enabled")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let port = cfg
        .get("openai_api_port")
        .and_then(Value::as_u64)
        .and_then(|v| u16::try_from(v).ok());
    if let Some(port) = port.filter(|v| *v >= 1024) {
        tauri::async_runtime::block_on(async {
            let _control = CONTROL.lock().await;
            replace_server(api, enabled, port).await;
        });
    } else {
        let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
        state.enabled = enabled;
        state.port = port.unwrap_or(DEFAULT_PORT);
        state.error = Some("port_invalid");
    }
}

pub(crate) fn stop() {
    tauri::async_runtime::block_on(async {
        let _control = CONTROL.lock().await;
        let server = STATE
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .server
            .take();
        if let Some(server) = server {
            server.stop().await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use tokio::io::AsyncWriteExt;

    #[test]
    fn legacy_key_cleanup_tolerates_missing_entries_and_reports_storage_failure() {
        assert!(credential_removed(Ok(())).is_ok());
        assert!(credential_removed(Err(keyring::Error::NoEntry)).is_ok());
        assert_eq!(
            credential_removed(Err(keyring::Error::NoDefaultStore)),
            Err("legacy_key_cleanup_failed")
        );
    }

    #[cfg(windows)]
    #[test]
    fn legacy_key_cleanup_deletes_only_the_v1b_instance_entry_in_windows_keyring() {
        use sha2::{Digest, Sha256};
        struct CredentialFixture(keyring::Entry);
        impl Drop for CredentialFixture {
            fn drop(&mut self) {
                let _ = self.0.delete_credential();
            }
        }
        // Seed the old namespace and account formula independently of migration.
        let old_entry = |root: &Path| {
            let canonical = root
                .canonicalize()
                .unwrap()
                .to_string_lossy()
                .to_lowercase();
            CredentialFixture(
                keyring::Entry::new(
                    "TuringMirror.GPTSoVITSFabric.OpenAI",
                    &hex::encode(Sha256::digest(canonical.as_bytes())),
                )
                .unwrap(),
            )
        };
        let fixture = Fixture::new();
        let other = Fixture::new();
        let saved = old_entry(&fixture.0);
        let unrelated = old_entry(&other.0);
        saved.0.set_password("migration-test-fixture").unwrap();
        unrelated.0.set_password("other-instance-fixture").unwrap();
        remove_legacy_api_key(&fixture.0).unwrap();
        assert!(matches!(
            saved.0.get_password(),
            Err(keyring::Error::NoEntry)
        ));
        assert_eq!(
            unrelated.0.get_password().unwrap(),
            "other-instance-fixture"
        );
        remove_legacy_api_key(&fixture.0).unwrap();
    }

    #[test]
    fn only_single_loopback_hosts_are_accepted() {
        for host in [
            "localhost",
            "LOCALHOST:9881",
            "127.0.0.1:9881",
            "127.2.3.4",
            "[::1]:9881",
        ] {
            let mut headers = hyper::HeaderMap::new();
            headers.insert(header::HOST, host.parse().unwrap());
            assert!(loopback_host(&headers), "{host}");
        }
        for host in [
            "evil.invalid",
            "localhost.evil.invalid",
            "192.168.1.2:9881",
            "0.0.0.0",
            "127.0.0.1@evil.invalid",
            "localhost/path",
            "localhost,evil.invalid",
        ] {
            let mut headers = hyper::HeaderMap::new();
            headers.insert(header::HOST, host.parse().unwrap());
            assert!(!loopback_host(&headers), "{host}");
        }
        let mut headers = hyper::HeaderMap::new();
        assert!(!loopback_host(&headers));
        headers.append(header::HOST, HeaderValue::from_static("localhost"));
        headers.append(header::HOST, HeaderValue::from_static("evil.invalid"));
        assert!(!loopback_host(&headers));
    }

    #[tokio::test]
    async fn http_requests_work_without_or_with_arbitrary_authorization() {
        let fixture = Fixture::new();
        fixture.runtime();
        let server = Server::bind(0, fixture.api(fake_audio)).await.unwrap();
        let client = reqwest::Client::new();
        let base = format!("http://{}", server.address);
        for path in ["/v1/models", "/v1/audio/voices"] {
            let response = client.get(format!("{base}{path}")).send().await.unwrap();
            assert_eq!(response.status(), StatusCode::OK);
        }
        let body = json!({"input":"Hello","voice":"test-role","response_format":"wav"}).to_string();
        for authorization in [
            None,
            Some(""),
            Some("Bearer arbitrary-client-value"),
            Some("Basic ignored"),
            Some("not-a-bearer-token"),
        ] {
            let mut request = client
                .post(format!("{base}/v1/audio/speech"))
                .header("Content-Type", "application/json; charset=utf-8")
                .body(body.clone());
            if let Some(value) = authorization {
                request = request.header(header::AUTHORIZATION, value);
            }
            let response = request.send().await.unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            assert_eq!(response.bytes().await.unwrap(), "fake audio");
        }
        let response = client
            .post(format!("{base}/v1/audio/speech"))
            .header(header::AUTHORIZATION, "Bearer old-value")
            .header(header::AUTHORIZATION, "anything")
            .header("Content-Type", "application/json")
            .body(body)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert!(status().get("api_key").is_none());
        assert_eq!(fixture.output_count(), 0);
        server.stop().await;
    }

    #[tokio::test]
    async fn http_guards_reject_before_body_and_foreign_preflights_expose_no_data() {
        let fixture = Fixture::new();
        fixture.runtime();
        let server = Server::bind(
            0,
            fixture.api(|_, _, _| panic!("guards and preflights must not synthesize")),
        )
        .await
        .unwrap();
        let client = reqwest::Client::new();
        let base = format!("http://{}", server.address);
        let response = client
            .get(format!("{base}/v1/models"))
            .header("Host", "rebound.invalid")
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        let body = json!({"input":"Hello","voice":"test-role","response_format":"wav"}).to_string();
        for content_type in [
            None,
            Some("text/plain"),
            Some("application/x-www-form-urlencoded"),
        ] {
            let mut request = client
                .post(format!("{base}/v1/audio/speech"))
                .body(body.clone());
            if let Some(value) = content_type {
                request = request.header("Content-Type", value);
            }
            let response = request.send().await.unwrap();
            assert_eq!(response.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);
        }
        assert_eq!(fixture.output_count(), 0);
        let response = client
            .request(Method::OPTIONS, format!("{base}/v1/audio/speech"))
            .header("Origin", "http://localhost:3000")
            .header("Access-Control-Request-Method", "POST")
            .header(
                "Access-Control-Request-Headers",
                "authorization,content-type",
            )
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
        assert_eq!(
            response.headers()[header::ACCESS_CONTROL_ALLOW_HEADERS],
            "Authorization, Content-Type"
        );
        for origin in [
            "https://attacker.invalid",
            "http://localhost.attacker.invalid",
            "http://192.168.1.20",
            "null",
        ] {
            let response = client
                .request(Method::OPTIONS, format!("{base}/v1/audio/speech"))
                .header("Origin", origin)
                .header("Access-Control-Request-Method", "POST")
                .header("Access-Control-Request-Headers", "content-type")
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::NO_CONTENT);
            assert!(!response
                .headers()
                .contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN));
            assert!(!response
                .headers()
                .contains_key(header::ACCESS_CONTROL_ALLOW_HEADERS));
            assert!(response.bytes().await.unwrap().is_empty());
        }
        let response = client
            .request(Method::OPTIONS, format!("{base}/v1/audio/speech"))
            .header("Origin", "http://localhost:3000")
            .header("Origin", "https://attacker.invalid")
            .send()
            .await
            .unwrap();
        assert!(!response
            .headers()
            .contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN));
        // Both guards reject without waiting for the claimed request body.
        use tokio::io::AsyncReadExt;
        for (headers, expected) in [
            (
                "Host: rebound.invalid\r\nContent-Type: application/json",
                "403",
            ),
            ("Host: localhost\r\nContent-Type: text/plain", "415"),
        ] {
            let mut stream = tokio::net::TcpStream::connect(server.address)
                .await
                .unwrap();
            stream.write_all(format!("POST /v1/audio/speech HTTP/1.1\r\n{headers}\r\nContent-Length: 1000\r\n\r\n").as_bytes()).await.unwrap();
            let mut response = [0; 1024];
            let n = tokio::time::timeout(Duration::from_secs(2), stream.read(&mut response))
                .await
                .unwrap()
                .unwrap();
            assert!(String::from_utf8_lossy(&response[..n])
                .starts_with(&format!("HTTP/1.1 {expected}")));
        }
        server.stop().await;
    }

    fn parse(value: Value) -> ApiResult<SpeechRequest> {
        SpeechRequest::parse(value.to_string().as_bytes())
    }

    fn request() -> SpeechRequest {
        parse(json!({"input": "Hello", "voice": "test-role", "response_format": "wav"})).unwrap()
    }

    #[test]
    fn request_validation_and_speed_clamping() {
        for value in [
            json!({"voice":"test-role"}),
            json!({"input":"", "voice":"test-role"}),
            json!({"input":" \n\t", "voice":"test-role"}),
            json!({"input":"文".repeat(MAX_INPUT + 1), "voice":"test-role"}),
            json!({"input":"Hello", "voice":"test-role", "response_format":"unknown"}),
            json!({"input":"Hello"}),
            json!({"input":"Hello", "voice":42}),
            json!({"input":"Hello", "voice":"test-role", "speed":"fast"}),
            json!({"input":"Hello", "voice":"test-role", "speed":null}),
        ] {
            assert_eq!(parse(value).unwrap_err().status, StatusCode::BAD_REQUEST);
        }
        assert_eq!(
            parse(json!({"input":"文".repeat(MAX_INPUT), "voice":"test-role"}))
                .unwrap()
                .format,
            AudioFormat::Mp3
        );
        for (speed, expected) in [
            (-10.0, 0.5),
            (0.5, 0.5),
            (1.25, 1.25),
            (2.0, 2.0),
            (10.0, 2.0),
        ] {
            assert_eq!(
                parse(json!({"input":"Hello", "voice":"test-role", "speed":speed}))
                    .unwrap()
                    .speed,
                Some(expected)
            );
        }
        for model in [
            Value::Null,
            json!(0),
            json!(false),
            json!(["anything"]),
            json!({"name":"arbitrary"}),
        ] {
            assert!(parse(json!({"input":"Hello", "voice":"test-role", "model":model})).is_ok());
        }
    }

    #[test]
    fn role_id_precedes_case_insensitive_name() {
        let roles = vec![
            json!({"id":"first", "name":"target"}),
            json!({"id":"target", "name":"Second"}),
        ];
        assert_eq!(select_role(&roles, "target").unwrap()["id"], "target");
        assert_eq!(select_role(&roles, "sEcOnD").unwrap()["id"], "target");
        assert_eq!(select_role(&roles, "TARGET").unwrap()["id"], "first");
        assert_eq!(
            select_role(&roles, "missing").unwrap_err().status,
            StatusCode::NOT_FOUND
        );
    }

    fn role() -> Value {
        json!({"id":"test-role", "params":{"speed":0.8,"top_k":15,"temperature":1.0}, "lists":[
            {"rows":[{"wav":"audio/first.wav", "abs":"/first.wav", "text":"First", "lang":"zh"}]},
            {"rows":[{"wav":"audio/second.wav", "abs":"/second.wav", "text":"Second", "lang":""}]}
        ]})
    }

    #[test]
    fn reference_saved_primary_fallback_and_missing() {
        let role = role();
        let mut cfg = Map::new();
        assert_eq!(
            select_reference(&role, &cfg, None).unwrap()["text"],
            "First"
        );
        cfg.insert("synth_references:test-role".into(), json!({"primary":json!(["old.list", ".\\audio\\second.wav", "speaker", "en", "Old text"]).to_string()}));
        let selected = select_reference(&role, &cfg, None).unwrap();
        assert_eq!(selected["text"], "Second");
        assert_eq!(selected["lang"], "");
        cfg["synth_references:test-role"] =
            json!({"primary":json!(["list", "missing.wav", "", "", ""]).to_string()});
        assert_eq!(
            select_reference(&role, &cfg, None).unwrap()["text"],
            "First"
        );
        cfg["synth_references:test-role"] = json!({"primary":"broken JSON"});
        assert_eq!(
            select_reference(&role, &cfg, None).unwrap()["text"],
            "First"
        );
        let error = select_reference(&json!({"id":"empty", "lists":[{"rows":[]}]}), &cfg, None)
            .unwrap_err();
        assert_eq!(error.status, StatusCode::BAD_REQUEST);
        assert_eq!(error.code, "no_reference");
    }

    #[test]
    fn fallback_skips_references_outside_the_model_length() {
        let dir = std::env::temp_dir().join(format!("openai-ref-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let wav = |name: &str, seconds: u32| {
            let rate = 16_000u32;
            let data = rate * 2 * seconds;
            let mut bytes = b"RIFF".to_vec();
            bytes.extend((36 + data).to_le_bytes());
            bytes.extend(b"WAVEfmt ");
            bytes.extend(16u32.to_le_bytes());
            bytes.extend(1u16.to_le_bytes());
            bytes.extend(1u16.to_le_bytes());
            bytes.extend(rate.to_le_bytes());
            bytes.extend((rate * 2).to_le_bytes());
            bytes.extend(2u16.to_le_bytes());
            bytes.extend(16u16.to_le_bytes());
            bytes.extend(b"data");
            bytes.extend(data.to_le_bytes());
            bytes.resize(bytes.len() + data as usize, 0);
            let path = dir.join(name);
            std::fs::write(&path, bytes).unwrap();
            path.to_string_lossy().into_owned()
        };
        let (short, fit) = (wav("short.wav", 1), wav("fit.wav", 5));
        assert_eq!(wav_seconds(Path::new(&fit)), Some(5.0));
        let role = json!({"id":"r","lists":[{"rows":[
            {"wav":"short.wav","abs":short,"text":"Short"},
            {"wav":"fit.wav","abs":fit,"text":"Fit"}]}]});
        assert_eq!(
            select_reference(&role, &Map::new(), None).unwrap()["text"],
            "Fit"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn params_merge_author_saved_then_request_speed() {
        let role = role();
        let mut cfg = Map::new();
        cfg.insert(
            "synth_role_params".into(),
            json!({"test-role":{"speed":1.4,"top_k":30}}),
        );
        assert_eq!(
            merge_params(&role, &cfg, Some(1.8)),
            json!({"speed":1.8,"top_k":30,"temperature":1.0,"text_lang":"auto"})
        );
        assert_eq!(merge_params(&role, &cfg, None)["speed"], 1.4);
        cfg["synth_role_params"]["test-role"]["text_lang"] = json!("en");
        assert_eq!(merge_params(&role, &cfg, None)["text_lang"], "en");
        assert_eq!(merge_params(&role, &Map::new(), None)["speed"], 0.8);
    }

    #[test]
    fn config_defaults_and_synth_backend_match_page() {
        let mut cfg = config::defaults();
        assert_eq!(cfg["openai_api_enabled"], false);
        assert_eq!(cfg["openai_api_port"], DEFAULT_PORT);
        assert_eq!(configured_backend(&cfg), "cuda");
        cfg.insert("synth_backend".into(), json!("vulkan"));
        assert_eq!(configured_backend(&cfg), "vulkan");
        cfg.insert("synth_backend".into(), json!("unknown"));
        assert_eq!(configured_backend(&cfg), "cuda");
        assert_eq!(configured_backend(&Map::new()), "cuda");
    }

    #[test]
    fn cors_reflects_only_loopback_origins() {
        for origin in [
            "http://localhost:3000",
            "https://localhost",
            "http://127.0.0.1:9876",
            "http://[::1]:3000",
        ] {
            let origin = HeaderValue::from_str(origin).unwrap();
            let mut response = json_response(StatusCode::OK, json!({}));
            add_cors(&mut response, Some(&origin));
            assert_eq!(
                response.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN],
                origin
            );
            assert_eq!(
                response.headers()[header::ACCESS_CONTROL_ALLOW_METHODS],
                "POST, GET, OPTIONS"
            );
            assert_eq!(
                response.headers()[header::ACCESS_CONTROL_ALLOW_HEADERS],
                "Authorization, Content-Type"
            );
        }
        for origin in [
            "https://example.com",
            "http://localhost.evil.test",
            "http://192.168.1.2",
            "http://127.0.0.2",
            "null",
            "invalid",
            "http://user@localhost:3000",
            "http://localhost:3000/path",
            "http://localhost:3000?query=1",
            "http://localhost:3000#fragment",
            "ftp://localhost:3000",
        ] {
            let mut response = json_response(StatusCode::OK, json!({}));
            add_cors(&mut response, Some(&HeaderValue::from_str(origin).unwrap()));
            assert!(!response
                .headers()
                .contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN));
            assert!(!response
                .headers()
                .contains_key(header::ACCESS_CONTROL_ALLOW_HEADERS));
        }
    }

    #[test]
    fn formats_content_types_and_conversion_options() {
        for (name, expected) in [
            ("mp3", "audio/mpeg"),
            ("wav", "audio/wav"),
            ("flac", "audio/flac"),
            ("opus", "audio/ogg"),
            ("aac", "audio/aac"),
            ("pcm", "audio/pcm"),
        ] {
            let format = AudioFormat::parse(Some(&json!(name))).unwrap();
            assert_eq!(format.content_type(), expected);
            if matches!(format, AudioFormat::Wav | AudioFormat::Flac) {
                assert_eq!(format.synthesis_format(), name);
                assert!(format.conversion_args().is_empty());
            } else {
                assert_eq!(format.synthesis_format(), "wav");
            }
        }
        assert_eq!(
            AudioFormat::Mp3.conversion_args(),
            ["-c:a", "libmp3lame", "-b:a", "128k", "-f", "mp3"]
        );
        assert_eq!(
            AudioFormat::Opus.conversion_args(),
            ["-c:a", "libopus", "-f", "ogg"]
        );
        assert_eq!(
            AudioFormat::Aac.conversion_args(),
            ["-c:a", "aac", "-f", "adts"]
        );
        assert_eq!(
            AudioFormat::Pcm.conversion_args(),
            ["-f", "s16le", "-ac", "1", "-ar", "24000"]
        );
    }

    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let root = crate::testutil::scratch("openai");
            let role = synth::characters_dir(&root).join("test-role");
            std::fs::create_dir_all(role.join("dataset")).unwrap();
            std::fs::write(role.join("config.json"), json!({"name":"Test Voice", "version":"v2ProPlus", "params":{"speed":0.8}, "lists":[{"file":"dataset/refs.list"}]}).to_string()).unwrap();
            std::fs::write(
                role.join("dataset/refs.list"),
                "first.wav|speaker|zh|First text\nsecond.wav|speaker||Second text\n",
            )
            .unwrap();
            Self(root)
        }

        fn runtime(&self) {
            let runtime = self.0.join("Runtime");
            std::fs::create_dir_all(runtime.join("Lib/site-packages/torch")).unwrap();
            std::fs::write(runtime.join("python.exe"), []).unwrap();
            std::fs::write(runtime.join("Lib/site-packages/torch/__init__.py"), []).unwrap();
        }

        fn api(
            &self,
            render: impl Fn(&PreparedSpeech, &Path, &Cancellation) -> ApiResult<PathBuf>
                + Send
                + Sync
                + 'static,
        ) -> Arc<Api> {
            Arc::new(Api {
                root: self.0.clone(),
                render: Arc::new(render),
            })
        }

        fn output_count(&self) -> usize {
            std::fs::read_dir(paths::user_data(&self.0).join("api/openai"))
                .map(|entries| entries.count())
                .unwrap_or(0)
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn fake_audio(_: &PreparedSpeech, directory: &Path, _: &Cancellation) -> ApiResult<PathBuf> {
        let path = directory.join("speech.wav");
        std::fs::write(&path, b"fake audio").unwrap();
        std::fs::write(directory.join("speech.json"), b"{}").unwrap();
        Ok(path)
    }

    async fn json_body(response: reqwest::Response) -> Value {
        serde_json::from_slice(&response.bytes().await.unwrap()).unwrap()
    }

    #[test]
    fn preparation_uses_saved_reference_text_language_and_params() {
        let fixture = Fixture::new();
        fixture.runtime();
        config::update(&fixture.0, json!({"synth_backend":"vulkan", "synth_role_params":{"test-role":{"speed":1.4}},
            "synth_references:test-role":{"primary":json!(["unused.list", "second.wav", "different", "en", "Old text"]).to_string()}
        }).as_object().unwrap().clone()).unwrap();
        let mut request = request();
        request.speed = Some(1.9);
        let prepared = prepare(&fixture.0, request).unwrap();
        assert!(prepared.reference.ends_with("second.wav"));
        assert_eq!(prepared.ref_text, "Second text");
        assert_eq!(prepared.ref_lang, "auto");
        assert_eq!(prepared.params["speed"], 1.9);
        assert_eq!(prepared.backend, "vulkan");
    }

    #[test]
    fn preparation_reports_runtime_and_audio_tools_missing() {
        let fixture = Fixture::new();
        let error = prepare(&fixture.0, request()).err().unwrap();
        assert_eq!(
            (error.status, error.code),
            (StatusCode::SERVICE_UNAVAILABLE, "runtime_missing")
        );
        fixture.runtime();
        for format in [AudioFormat::Opus, AudioFormat::Aac, AudioFormat::Pcm] {
            let mut request = request();
            request.format = format;
            let error = prepare(&fixture.0, request).err().unwrap();
            assert_eq!(
                (error.status, error.code),
                (StatusCode::SERVICE_UNAVAILABLE, "audio_tools_missing")
            );
        }
    }

    #[test]
    fn busy_wait_times_out_or_cancels_without_claiming_another_owner() {
        let cancel = Cancellation::new();
        let error = wait_until_idle(Instant::now(), &cancel, || true).unwrap_err();
        assert_eq!((error.status, error.code), (StatusCode::CONFLICT, "busy"));
        assert!(wait_until_idle(Instant::now(), &cancel, || false).is_ok());
        cancel.cancel();
        assert_eq!(
            wait_until_idle(Instant::now(), &cancel, || false)
                .unwrap_err()
                .code,
            "cancelled"
        );
        assert_ne!(cancel.owner, Cancellation::new().owner);
    }

    #[tokio::test]
    async fn ephemeral_server_models_and_port_conflict() {
        let fixture = Fixture::new();
        let api = fixture.api(fake_audio);
        let server = Server::bind(0, api.clone()).await.unwrap();
        assert_eq!(server.address.ip(), Ipv4Addr::LOCALHOST);
        let response = reqwest::Client::new()
            .get(format!("http://{}/v1/models", server.address))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            json_body(response).await,
            json!({"object":"list","data":[{"id":"gpt-sovits","object":"model","created":0,"owned_by":"gpt-sovits-fabric"}]})
        );
        let port = server.address.port();
        assert_eq!(
            Server::bind(port, api.clone()).await.err(),
            Some("port_in_use")
        );
        server.stop().await;
        let rebound = Server::bind(port, api).await.unwrap();
        rebound.stop().await;
    }

    #[tokio::test]
    async fn http_voices_preflight_errors_and_body_limit() {
        let fixture = Fixture::new();
        let server = Server::bind(0, fixture.api(fake_audio)).await.unwrap();
        let client = reqwest::Client::new();
        let url = format!("http://{}", server.address);
        let response = client
            .get(format!("{url}/v1/audio/voices"))
            .send()
            .await
            .unwrap();
        assert_eq!(
            json_body(response).await,
            json!({"voices":[{"id":"test-role","name":"Test Voice"}]})
        );
        let response = client
            .request(Method::OPTIONS, format!("{url}/v1/audio/speech"))
            .header("Origin", "http://localhost:3000")
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
        assert_eq!(
            response.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN],
            "http://localhost:3000"
        );
        for (body, status, code) in [
            (
                json!({"voice":"test-role"}).to_string(),
                StatusCode::BAD_REQUEST,
                "invalid_input",
            ),
            (
                json!({"input":"Hello","voice":"missing"}).to_string(),
                StatusCode::NOT_FOUND,
                "voice_not_found",
            ),
            (
                json!({"input":"Hello","voice":"test-role"}).to_string(),
                StatusCode::SERVICE_UNAVAILABLE,
                "runtime_missing",
            ),
            (
                " ".repeat(MAX_BODY + 1),
                StatusCode::BAD_REQUEST,
                "invalid_body",
            ),
        ] {
            let response = client
                .post(format!("{url}/v1/audio/speech"))
                .header("Origin", "http://example.com")
                .header("Content-Type", "application/json")
                .body(body)
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), status);
            assert!(!response
                .headers()
                .contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN));
            let error = json_body(response).await;
            assert_eq!(error["error"]["code"], code);
            assert_eq!(
                error["error"]["type"],
                if status.is_server_error() {
                    "server_error"
                } else {
                    "invalid_request_error"
                }
            );
        }
        let response = client.get(format!("{url}/unknown")).send().await.unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        assert_eq!(json_body(response).await["error"]["code"], "not_found");
        server.stop().await;
    }

    #[tokio::test]
    async fn synthesis_success_and_failure_remove_all_output_files() {
        let fixture = Fixture::new();
        fixture.runtime();
        let api = fixture.api(fake_audio);
        let response = api.speech(request()).await.unwrap();
        assert_eq!(response.headers()[header::CONTENT_TYPE], "audio/wav");
        assert_eq!(
            response.into_body().collect().await.unwrap().to_bytes(),
            "fake audio"
        );
        assert_eq!(fixture.output_count(), 0);
        let api = fixture.api(|_, output, _| {
            std::fs::write(output.join("partial.wav"), []).unwrap();
            Err(ApiError::failed())
        });
        assert_eq!(
            api.speech(request()).await.unwrap_err().status,
            StatusCode::INTERNAL_SERVER_ERROR
        );
        assert_eq!(fixture.output_count(), 0);
    }

    #[tokio::test]
    async fn synthesis_requests_are_serialized() {
        let fixture = Fixture::new();
        fixture.runtime();
        let active = Arc::new(AtomicUsize::new(0));
        let maximum = Arc::new(AtomicUsize::new(0));
        let (count, peak) = (active.clone(), maximum.clone());
        let api = fixture.api(move |job, output, cancel| {
            let count_now = count.fetch_add(1, Ordering::SeqCst) + 1;
            peak.fetch_max(count_now, Ordering::SeqCst);
            std::thread::sleep(POLL_INTERVAL);
            let result = fake_audio(job, output, cancel);
            count.fetch_sub(1, Ordering::SeqCst);
            result
        });
        let (a, b) = tokio::join!(api.speech(request()), api.speech(request()));
        assert!(a.is_ok() && b.is_ok());
        assert_eq!(maximum.load(Ordering::SeqCst), 1);
        assert_eq!(active.load(Ordering::SeqCst), 0);
        assert_eq!(fixture.output_count(), 0);
    }

    #[tokio::test]
    async fn disconnect_cancels_in_flight_synthesis_and_cleans_output() {
        let fixture = Fixture::new();
        fixture.runtime();
        let started = Arc::new(tokio::sync::Notify::new());
        let cancelled = Arc::new(AtomicBool::new(false));
        let (started_render, saw_cancel) = (started.clone(), cancelled.clone());
        let api = fixture.api(move |_, output, cancel| {
            std::fs::write(output.join("partial.wav"), []).unwrap();
            started_render.notify_one();
            let deadline = Instant::now() + Duration::from_secs(5);
            while cancel.check().is_ok() && Instant::now() < deadline {
                std::thread::sleep(POLL_INTERVAL);
            }
            saw_cancel.store(cancel.check().is_err(), Ordering::SeqCst);
            Err(ApiError::cancelled())
        });
        let server = Server::bind(0, api).await.unwrap();
        let mut stream = tokio::net::TcpStream::connect(server.address)
            .await
            .unwrap();
        let body =
            json!({"input":"Hello", "voice":"test-role", "response_format":"wav"}).to_string();
        stream.write_all(format!("POST /v1/audio/speech HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
        tokio::time::timeout(Duration::from_secs(5), started.notified())
            .await
            .unwrap();
        drop(stream);
        tokio::time::timeout(Duration::from_secs(5), async {
            while !cancelled.load(Ordering::SeqCst) || fixture.output_count() != 0 {
                tokio::time::sleep(POLL_INTERVAL).await;
            }
        })
        .await
        .expect("disconnect must cancel the worker and remove its directory");
        server.stop().await;
    }

    #[tokio::test]
    async fn setting_rejects_invalid_port_without_changing_config_or_server() {
        let before = status();
        for port in [0, 80, 1023] {
            let error = set(true, port).await.unwrap_err();
            assert_eq!(error.legacy["code"], "port_invalid");
        }
        assert_eq!(status(), before);
    }
}
