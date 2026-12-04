//! Independent local synthesis capabilities.
use crate::{i18n, paths, synth};
use serde_json::{json, Value};
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};
use tauri::{AppHandle, Listener, Manager};
use tauri_plugin_opener::OpenerExt;
use trm_app_protocol::{discovery::Installation, jobs::JobContext, *};
// The pinned shared generator serializes both unit and non-unit command results.
#[allow(clippy::unit_arg)]
mod generated_ui {
    include!(concat!(env!("OUT_DIR"), "/ui_dispatch.rs"));
    pub(super) async fn invoke(
        app: tauri::AppHandle,
        command: &str,
        args: serde_json::Value,
    ) -> trm_app_protocol::ApiResult {
        dispatch_ui(app, command, args).await
    }
}
use generated_ui::invoke as dispatch_ui;
/// ffmpeg arguments for formats the synthesis worker cannot write itself (it writes wav and flac).
fn conversion_args(format: &str) -> Option<&'static [&'static str]> {
    match format {
        "mp3" => Some(&["-c:a", "libmp3lame", "-b:a", "192k"]),
        "m4a" => Some(&["-c:a", "aac", "-b:a", "192k"]),
        _ => None,
    }
}

/// Converts the synthesized file to the requested format and removes the intermediate file.
fn convert_output(
    root: &std::path::Path,
    path: PathBuf,
    format: &str,
) -> Result<PathBuf, ApiError> {
    let Some(codec) = conversion_args(format) else {
        return Ok(path);
    };
    if path.extension().and_then(|e| e.to_str()) == Some(format) {
        return Ok(path);
    }
    let ffmpeg = paths::audio_tool(root, "ffmpeg")
        .ok_or_else(|| ApiError::new("audio_tools_missing", "Audio conversion is unavailable"))?;
    let target = path.with_extension(format);
    let mut command = std::process::Command::new(ffmpeg);
    command
        .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-y", "-i"])
        .arg(&path)
        .arg("-vn")
        .args(codec)
        .arg(&target)
        .stdin(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let output = command.output()?;
    if !output.status.success() {
        let _ = std::fs::remove_file(&target);
        return Err(ApiError::new(
            "conversion_failed",
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        ));
    }
    let _ = std::fs::remove_file(&path);
    Ok(target)
}

pub fn headless() -> bool {
    std::env::args().any(|arg| arg == "--headless")
}
struct AudioApp {
    app: AppHandle,
    root: PathBuf,
    listened: std::sync::Mutex<std::collections::HashSet<String>>,
}
const REFERENCE_LANGUAGES: [&str; 10] = [
    "zh", "en", "ja", "ko", "yue", "all_zh", "all_ja", "all_ko", "all_yue", "auto",
];
const TEXT_LANGUAGES: [&str; 11] = [
    "auto", "auto_yue", "zh", "en", "ja", "ko", "yue", "all_zh", "all_ja", "all_ko", "all_yue",
];

/// Optional synthesis tuning; defaults match the engine's.
fn synthesis_parameters() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "text_lang": { "type": "string", "enum": TEXT_LANGUAGES, "default": "auto" },
            "speed": { "type": "number", "minimum": 0.25, "maximum": 4, "default": 1 },
            "top_k": { "type": "integer", "minimum": 1, "maximum": 100, "default": 15 },
            "top_p": { "type": "number", "exclusiveMinimum": 0, "maximum": 1, "default": 1 },
            "temperature": { "type": "number", "exclusiveMinimum": 0, "maximum": 2, "default": 1 },
            "repetition_penalty": { "type": "number", "minimum": 1, "maximum": 2, "default": 1.35 },
            "text_split_method": {
                "type": "string",
                "enum": ["cut0", "cut1", "cut2", "cut3", "cut4", "cut5"],
                "default": "cut1",
            },
            "fragment_interval": { "type": "number", "minimum": 0, "maximum": 2, "default": 0.3 },
            "seed": { "type": "integer", "minimum": -1, "default": -1 },
            "sample_steps": { "type": "integer", "minimum": 1, "maximum": 128, "default": 32 },
        },
    })
}

fn characters_capability() -> Value {
    json!({
        "id": "gsv.characters",
        "description": "List installed character models and their reference recordings",
        "kind": "query",
        "contractVersion": 1,
        "inputSchema": {
            "type": "object",
            "title": i18n::t("s.apiCharactersTitle"),
            "description": i18n::t("s.apiCharactersDescription"),
            "properties": {},
            "additionalProperties": false,
        },
        "resultSchema": {
            "type": "object",
            "required": ["roles"],
            "properties": { "roles": { "type": "array" } },
        },
    })
}

fn synthesize_capability() -> Value {
    let properties = json!({
        "roleId": {
            "type": "string",
            "minLength": 1,
            "x-trm-kind": "resource",
            "x-trm-resource": "gsv.character",
        },
        "text": { "type": "string", "minLength": 1 },
        "referenceAudio": {
            "type": "string",
            "minLength": 1,
            "x-trm-kind": "file",
            "x-trm-media": "audio",
        },
        "referenceText": { "type": "string" },
        "referenceLanguage": { "type": "string", "enum": REFERENCE_LANGUAGES },
        "backend": { "type": "string", "enum": ["cuda", "vulkan"], "default": "cuda" },
        "parameters": synthesis_parameters(),
        "format": { "type": "string", "enum": ["wav", "flac", "mp3", "m4a"], "default": "wav" },
        "outputDirectory": { "type": "string", "x-trm-kind": "directory" },
    });
    json!({
        "id": "gsv.synthesize",
        "description": "Synthesize speech using an installed character and a local reference recording. \
                        Uses the requested CUDA or Vulkan engine. Returns a job ID.",
        "kind": "job",
        "contractVersion": 1,
        "cancelable": true,
        "effects": ["write_output", "gpu_inference"],
        "inputSchema": {
            "type": "object",
            "additionalProperties": false,
            "description": i18n::t("s.apiSynthesizeDescription"),
            "required": ["roleId", "text", "referenceAudio", "referenceText", "referenceLanguage"],
            "properties": properties,
            "title": i18n::t("s.apiSynthesizeTitle"),
        },
        "resultSchema": audio_result_schema(&["speech"]),
    })
}

/// Window commands the shared UI adapter may call, and the main-window events they map to.
fn ui_manifest() -> Value {
    json!({
        "protocol": 1,
        "entry": "index.html",
        "adapter": "tauri-v2",
        "windowCommands": {
            "tools_open": {
                "argument": "kind",
                "labels": {
                    "annot": crate::i18n::t("s.annot.title"),
                    "separate": crate::i18n::t("sep.title"),
                },
            },
            "tools_open_downloads": { "kind": "main", "event": "open-download-models" },
            "tools_open_help": { "kind": "main", "event": "open-help" },
        },
        "windows": [{ "id": "main" }],
    })
}

pub fn manifest() -> Manifest {
    let mut capabilities = [characters_capability(), synthesize_capability()];
    for capability in &mut capabilities {
        label_schema(&mut capability["inputSchema"]);
    }
    Manifest {
        product_id: "com.turingmirror.gpt-sovits-fabric".into(),
        name: "GPT-SoVITS Fabric".into(),
        version: env!("CARGO_PKG_VERSION").into(),
        protocol: PROTOCOL,
        channel: "neptune".into(),
        capabilities: serde_json::from_value(json!(capabilities)).expect("capabilities"),
        ui: Some(ui_manifest()),
    }
}

/// Files a character resource is made of, for clients that copy or inspect them.
fn character_files(row: &Value) -> Option<Vec<PathBuf>> {
    let dir = PathBuf::from(row["dir"].as_str()?);
    Some(vec![
        dir.join("config.json"),
        dir.join("models/gpt.ckpt"),
        dir.join("models/sovits.pth"),
    ])
}

impl Application for AudioApp {
    fn manifest(&self) -> Manifest {
        manifest()
    }
    fn status(&self) -> ApiResult {
        Ok(json!({ "runtimeReady": paths::runtime_ready(&self.root), "busy": synth::is_busy() }))
    }
    fn resources(&self) -> ApiResult {
        let mut result = synth::list_characters(&self.root);
        let resources: Vec<Value> = result["roles"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|row| {
                json!({
                    "id": row["id"],
                    "kind": "gsv.character",
                    "name": row["name"],
                    "value": row["id"],
                    "metadata": row,
                    "files": character_files(row),
                })
            })
            .collect();
        result["resources"] = json!(resources);
        Ok(result)
    }
    fn query(&self, id: &str, _: Value) -> ApiResult {
        if id == "gsv.characters" {
            self.resources()
        } else {
            Err(ApiError::new("capability_not_found", id))
        }
    }
    fn ui_listen(&self, event: &str, events: tokio::sync::broadcast::Sender<Value>) -> ApiResult {
        let mut listened = self.listened.lock().unwrap_or_else(|e| e.into_inner());
        if !listened.contains(event) {
            let name = event.to_string();
            self.app.listen(event.to_string(), move |event| {
                let payload = serde_json::from_str::<Value>(event.payload()).unwrap_or(Value::Null);
                let _ = events.send(json!({
                    "jsonrpc": "2.0",
                    "method": "ui.event",
                    "params": { "event": name, "payload": payload },
                }));
            });
            listened.insert(event.to_string());
        }
        Ok(json!({}))
    }
    fn ui_file(&self, path: &str) -> ApiResult {
        let path = std::path::Path::new(path).canonicalize()?;
        if !path.is_file() || !self.app.asset_protocol_scope().is_allowed(&path) {
            return Err(ApiError::new(
                "file_not_allowed",
                "File is outside the application's media scope",
            ));
        }
        Ok(json!({"path":path}))
    }
    fn ui_attach(&self) -> ApiResult {
        if let Some(win) = self.app.get_webview_window("main") {
            win.hide().map_err(|e| ApiError::new("window_failed", e))?;
        }
        Ok(json!({}))
    }
    fn ui_invoke(&self, command: &str, args: Value) -> ApiResult {
        match command {
            "plugin:opener|open_url" => {
                self.app
                    .opener()
                    .open_url(
                        args["url"]
                            .as_str()
                            .ok_or_else(|| ApiError::invalid("Missing URL"))?,
                        None::<&str>,
                    )
                    .map_err(|e| ApiError::new("open_failed", e))?;
                Ok(json!({}))
            }
            "plugin:opener|open_path" => {
                self.app
                    .opener()
                    .open_path(
                        args["path"]
                            .as_str()
                            .ok_or_else(|| ApiError::invalid("Missing path"))?,
                        None::<&str>,
                    )
                    .map_err(|e| ApiError::new("open_failed", e))?;
                Ok(json!({}))
            }
            "plugin:event|emit" | "plugin:event|emit_to" => {
                use tauri::Emitter;
                self.app
                    .emit(
                        args["event"]
                            .as_str()
                            .ok_or_else(|| ApiError::invalid("Missing event"))?,
                        args["payload"].clone(),
                    )
                    .map_err(|e| ApiError::new("event_failed", e))?;
                Ok(json!({}))
            }
            _ => tauri::async_runtime::block_on(dispatch_ui(self.app.clone(), command, args)),
        }
    }
    fn show(&self) -> ApiResult {
        let app = self.app.clone();
        self.app
            .run_on_main_thread(move || show_window(&app))
            .map_err(|e| ApiError::new("window_failed", e))?;
        Ok(json!({}))
    }
    fn quit(&self) -> ApiResult {
        if synth::is_busy() {
            return Err(ApiError::new(
                "application_busy",
                "An operation is still running",
            ));
        }
        let app = self.app.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            app.exit(0);
        });
        Ok(json!({}))
    }
    fn execute(&self, ctx: JobContext, id: &str, args: Value) -> ApiResult {
        ctx.check()?;
        if id != "gsv.synthesize" {
            return Err(ApiError::new("capability_not_found", id));
        }
        if !paths::runtime_ready(&self.root) {
            return Err(ApiError::new(
                "runtime_missing",
                "Install the application's runtime first",
            ));
        }
        let role_id = args["roleId"].as_str().unwrap_or_default();
        let (role_dir, role) = synth::find_character_config(&self.root, role_id)
            .ok_or_else(|| ApiError::new("resource_missing", "Character is not installed"))?;
        let output = args["outputDirectory"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| paths::user_data(&self.root).join("api/outputs"))
            .join(&ctx.id);
        std::fs::create_dir_all(&output)?;
        crate::asset_scope::grant_dir(&self.app, &output);
        let mut params = role["params"].as_object().cloned().unwrap_or_default();
        if let Some(input) = args["parameters"].as_object() {
            params.extend(input.clone());
        }
        let backend = args["backend"].as_str().unwrap_or("cuda");
        let opts = json!({
            "owner": ctx.id, "job_id": ctx.id, "output_dir": output, "backend": backend,
            "format": args["format"].as_str().unwrap_or("wav"),
            "role_name": role["name"].as_str().unwrap_or(role_id),
        });
        let params = Value::Object(params);
        if backend == "vulkan" {
            if let Some(code) = crate::gsv_cpp::request_error(
                &self.root,
                role["version"].as_str().unwrap_or("v2ProPlus"),
                args["text"].as_str().unwrap_or_default(),
                args["referenceText"].as_str().unwrap_or_default(),
                args["referenceLanguage"].as_str().unwrap_or("zh"),
                &params,
                false,
                &opts,
            ) {
                return Err(ApiError::new(code, crate::gsv_cpp::message(code)));
            }
        }
        let mut listeners = Vec::new();
        for event in ["synth-chunk", "synth-done", "synth-error"] {
            let observer = ctx.clone();
            listeners.push(self.app.listen(event, move |event| {
                if let Ok(value) = serde_json::from_str::<Value>(event.payload()) {
                    if value["owner"].as_str() == Some(&observer.id) {
                        observer.progress(value);
                    }
                }
            }));
        }
        let ended = Arc::new(AtomicBool::new(false));
        let stop = ended.clone();
        let observer = ctx.clone();
        let watcher = std::thread::spawn(move || {
            while !stop.load(Ordering::Acquire) {
                if observer.canceled.load(Ordering::Acquire) {
                    synth::cancel_for(Some(&observer.id));
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        });
        let result = synth::synthesize(
            &self.app,
            &self.root,
            role_id,
            &role_dir,
            role["version"].as_str().unwrap_or("v2ProPlus"),
            args["text"].as_str().unwrap(),
            args["referenceAudio"].as_str().unwrap(),
            args["referenceText"].as_str().unwrap(),
            args["referenceLanguage"].as_str().unwrap(),
            &params,
            false,
            &opts,
        );
        ended.store(true, Ordering::Release);
        let _ = watcher.join();
        for listener in listeners {
            self.app.unlisten(listener);
        }
        let result = result.map_err(|e| {
            if ctx.canceled.load(Ordering::Acquire) {
                ApiError::canceled()
            } else {
                ApiError::new("synthesis_failed", e)
            }
        })?;
        if result["cancelled"].as_bool() == Some(true) {
            return Err(ApiError::canceled());
        }
        let path = PathBuf::from(
            result["out"]
                .as_str()
                .ok_or_else(|| ApiError::new("output_missing", "No speech output"))?,
        );
        let path = convert_output(&self.root, path, args["format"].as_str().unwrap_or("wav"))?;
        let probe = paths::audio_tool(&self.root, "ffprobe")
            .ok_or_else(|| ApiError::new("audio_tools_missing", "Audio probe is unavailable"))?;
        let artifact = trm_app_protocol::media::audio_artifact(
            &probe,
            &path,
            "speech",
            &format!("{}:0", ctx.id),
        )?;
        Ok(json!({"jobId":ctx.id,"artifacts":[artifact],"timing":result}))
    }
}
pub fn start(app: &AppHandle, root: PathBuf) -> Result<(), String> {
    let installation = Installation::new(
        manifest(),
        std::env::current_exe().map_err(|e| e.to_string())?,
        root.clone(),
        crate::ui_assets::external_dir(),
    );
    let service = Service::new(
        Arc::new(AudioApp {
            app: app.clone(),
            root: root.clone(),
            listened: std::sync::Mutex::new(std::collections::HashSet::new()),
        }),
        installation,
        paths::user_data(&root).join("api/jobs.json"),
    )
    .map_err(|e| e.to_string())?;
    service.start().map_err(|e| e.to_string())?;
    app.manage(service);
    Ok(())
}

pub fn main_url() -> String {
    if cfg!(windows) {
        format!("http://{}.localhost/index.html", crate::ui_assets::SCHEME)
    } else {
        format!("{}://localhost/index.html", crate::ui_assets::SCHEME)
    }
}
pub fn show_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        if win.url().ok().is_some_and(|url| url.scheme() == "about") {
            let _ = win.navigate(main_url().parse().expect("UI URL"));
        }
        crate::window_watch::rescue(&win);
        let _ = win.set_focus();
    }
}

fn label_schema(schema: &mut Value) {
    if let Some(properties) = schema.get_mut("properties").and_then(Value::as_object_mut) {
        for (key, child) in properties {
            let title = [
                ("input", "s.apiInputAudio"),
                ("modelPath", "s.apiVoiceModel"),
                ("indexPath", "s.apiIndexFile"),
                ("pitch", "s.apiPitch"),
                ("f0method", "s.apiPitchMethod"),
                ("indexRate", "s.apiIndexRate"),
                ("protect", "s.apiProtect"),
                ("rmsMixRate", "s.apiRmsMixRate"),
                ("format", "s.apiOutputFormat"),
                ("outputDirectory", "sep.output"),
                ("model", "storage.separation"),
                ("aggression", "sep.agg"),
                ("tracks", "s.apiTracks"),
                ("path", "s.apiAudioFile"),
                ("gainDb", "s.apiGainDb"),
                ("offsetMs", "s.apiOffsetMs"),
                ("sampleRate", "s.apiSampleRate"),
                ("channels", "s.apiChannels"),
                ("limiter", "s.apiLimiter"),
                ("roleId", "synth.resultRole"),
                ("text", "s.apiSynthesisText"),
                ("referenceAudio", "synth.refTitle"),
                ("referenceText", "library.iwText"),
                ("referenceLanguage", "s.apiReferenceLanguage"),
                ("parameters", "synth.paramsTitle"),
                ("text_lang", "synth.textLang"),
                ("speed", "synth.pSpeed"),
                ("top_k", "s.apiTopK"),
                ("top_p", "s.apiTopP"),
                ("temperature", "s.apiTemperature"),
                ("repetition_penalty", "s.apiRepetitionPenalty"),
                ("text_split_method", "s.apiTextSplitMethod"),
                ("fragment_interval", "s.apiFragmentInterval"),
                ("seed", "synth.pSeed"),
                ("sample_steps", "synth.pSteps"),
            ]
            .into_iter()
            .find(|(name, _)| *name == key.as_str())
            .map(|(_, key)| i18n::t(key));
            if let Some(title) = title {
                child["title"] = json!(title);
            }
            label_schema(child);
        }
    }
    if let Some(items) = schema.get_mut("items") {
        label_schema(items);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_formats_are_not_converted() {
        let path = PathBuf::from("missing/job.wav");
        assert_eq!(
            convert_output(std::path::Path::new("."), path.clone(), "wav").unwrap(),
            path
        );
        assert_eq!(
            convert_output(std::path::Path::new("."), path.clone(), "flac").unwrap(),
            path
        );
        assert!(conversion_args("mp3").is_some() && conversion_args("m4a").is_some());
    }

    /// Uses the development product root when it has ffmpeg; skipped otherwise.
    #[test]
    fn mp3_is_converted_from_wav() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/dev-root");
        if paths::audio_tool(&root, "ffmpeg").is_none() {
            return;
        }
        let dir = crate::testutil::scratch("local-api-convert");
        std::fs::create_dir_all(&dir).unwrap();
        let wav = dir.join("job.wav");
        let mut writer = std::io::BufWriter::new(std::fs::File::create(&wav).unwrap());
        use std::io::Write;
        let (rate, samples) = (16_000u32, 16_000u32);
        let data = samples * 2;
        writer.write_all(b"RIFF").unwrap();
        writer.write_all(&(36 + data).to_le_bytes()).unwrap();
        writer.write_all(b"WAVEfmt ").unwrap();
        {
            let v = 16u32;
            writer.write_all(&v.to_le_bytes()).unwrap();
        }
        for v in [1u16, 1] {
            writer.write_all(&v.to_le_bytes()).unwrap();
        }
        for v in [rate, rate * 2] {
            writer.write_all(&v.to_le_bytes()).unwrap();
        }
        for v in [2u16, 16] {
            writer.write_all(&v.to_le_bytes()).unwrap();
        }
        writer.write_all(b"data").unwrap();
        writer.write_all(&data.to_le_bytes()).unwrap();
        writer.write_all(&vec![0u8; data as usize]).unwrap();
        drop(writer);
        let out = convert_output(&root, wav.clone(), "mp3").unwrap();
        assert_eq!(out, dir.join("job.mp3"));
        assert!(out.is_file() && !wav.exists());
        let head = std::fs::read(&out).unwrap();
        assert!(head.starts_with(b"ID3") || head.starts_with(&[0xFF]));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
