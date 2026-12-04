//! Explicit browser capabilities. Never dispatch through ui.invoke or plugin bridges.
use super::{resources, transport::HttpState, *};
use axum::http::HeaderMap;
use serde::de::DeserializeOwned;
use sha2::{Digest, Sha256};
use std::{path::Path, time::Instant};

pub const READ_COMMANDS: &[&str] = &[
    "shell_version",
    "engine_status",
    "assets_status",
    "provision_status",
    "onboarding_status",
    "config_get",
    "config_describe",
    "synth_characters",
    "synth_recent",
    "separate_status",
    "train_status",
    "train_output_dir",
    "train_queue_list",
    "train_scan_dataset",
    "train_inspect_dataset",
    "role_assets_get",
    "model_versions_list",
    "annot_load",
    "role_cover_data_url",
    "extra_list",
    "store_catalog",
    "store_staged",
    "community_links",
    "cover_resolve_many",
    "plaza_fetch",
];
pub const WRITE_COMMANDS: &[&str] = &[
    "lan_config_set",
    "synth_start",
    "synth_rename",
    "synth_delete",
    "lan_synth_cancel",
    "separate_start",
    "annot_generate",
    "annot_save",
    "annot_relocate",
    "lan_dataset_import",
    "role_import_pack",
    "role_import_weights",
    "role_update",
    "role_delete",
    "role_set_cover",
    "role_cover_save",
    "role_cover_reset",
    "role_export",
    "role_weight_replace",
    "role_list_associate",
    "role_list_unlink",
    "model_version_apply",
    "train_queue_add",
    "train_queue_action",
    "store_install",
    "store_install_staged",
    "store_cancel",
    "store_discard_staged",
];
pub const CONFIG_FIELDS: &[&str] = &[
    "synth_role",
    "synth_backend",
    "synth_streaming",
    "synth_speed",
    "synth_top_k",
    "synth_top_p",
    "synth_temperature",
    "synth_rep_penalty",
    "synth_text_lang",
    "synth_split",
    "synth_fragment_interval",
    "synth_seed",
    "synth_seed_fixed",
    "synth_sample_steps",
    "synth_super_sampling",
    "synth_batch_size",
    "synth_format",
];

pub fn access(command: &str) -> Result<bool> {
    if READ_COMMANDS.contains(&command) {
        Ok(false)
    } else if WRITE_COMMANDS.contains(&command) {
        Ok(true)
    } else {
        Err(Error::code("command_not_allowed"))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    pub cmd: String,
    pub args: Value,
    pub request_id: String,
}
pub struct RequestRecord {
    signature: String,
    created: Instant,
    result: watch::Receiver<Option<Result<Value>>>,
}
struct ActiveJob<'a>(&'a AtomicU64);
impl Drop for ActiveJob<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

pub async fn invoke(
    state: HttpState,
    headers: HeaderMap,
    session: Arc<Session>,
    mut input: Request,
) -> Result<Value> {
    let write = access(&input.cmd)?;
    if !input.args.is_object() || input.request_id.is_empty() || input.request_id.len() > 160 {
        return Err(Error::code("invalid_request"));
    }
    if write {
        state.write(&headers, &session)?;
    }
    let signature = hex::encode(Sha256::digest(
        serde_json::to_vec(&json!([input.cmd, input.args])).unwrap(),
    ));
    state
        .lan
        .resources
        .decode_value(&mut input.args, &session.holder.device_id)?;
    let gate = if write {
        Some(state.lan.execute.clone().lock_owned().await)
    } else {
        None
    };
    state.auth(&headers)?;
    if write {
        state.lan.check_lease(&session)?;
    }
    let key = format!("{}:{}", session.holder.device_id, input.request_id);
    let previous = {
        let requests = state.lan.requests.lock().unwrap();
        requests
            .get(&key)
            .map(|record| (record.signature.clone(), record.result.clone()))
    };
    if let Some((stored, mut result)) = previous {
        if stored != signature {
            return Err(Error::code("request_conflict"));
        }
        drop(gate);
        loop {
            if let Some(value) = result.borrow().clone() {
                return value;
            }
            result
                .changed()
                .await
                .map_err(|_| Error::code("command_failed"))?;
        }
    }
    let (result_tx, mut result_rx) = watch::channel(None);
    if write {
        let mut requests = state.lan.requests.lock().unwrap();
        requests.retain(|_, r| {
            r.created.elapsed() < Duration::from_secs(24 * 60 * 60) || r.result.borrow().is_none()
        });
        if requests.len() >= 4096 {
            return Err(Error::code("rate_limited"));
        }
        requests.insert(
            key,
            RequestRecord {
                signature,
                created: Instant::now(),
                result: result_rx.clone(),
            },
        );
    }
    // Keep work alive if the browser disconnects. A duplicate request waits for this result.
    tokio::task::spawn_blocking(move || {
        let result = (|| {
            state.auth(&headers)?;
            if write {
                state.lan.check_lease(&session)?;
            }
            validate(&state.lan, &session, &input.cmd, &mut input.args)?;
            let long = matches!(
                input.cmd.as_str(),
                "synth_start"
                    | "separate_start"
                    | "annot_generate"
                    | "store_install"
                    | "store_install_staged"
            );
            let _job = if long {
                state.lan.active_jobs.fetch_add(1, Ordering::SeqCst);
                Some(ActiveJob(&state.lan.active_jobs))
            } else {
                None
            };
            // Admission is the write transition. Already accepted jobs survive lease changes.
            // Long jobs must allow control renewal and task-scoped cancellation while running.
            let gate = if long || !write {
                drop(gate);
                None
            } else {
                gate
            };
            let result = execute(
                &state.lan,
                &session,
                &input.cmd,
                &input.args,
                &input.request_id,
            );
            drop(gate);
            result
        })();
        let _ = result_tx.send(Some(result));
    });
    loop {
        if let Some(value) = result_rx.borrow().clone() {
            return value;
        }
        result_rx
            .changed()
            .await
            .map_err(|_| Error::code("command_failed"))?;
    }
}

pub fn filter_config_event(value: &mut Value) {
    if let Some(config) = value.get_mut("config").and_then(Value::as_object_mut) {
        config.retain(|key, _| CONFIG_FIELDS.contains(&key.as_str()));
    }
}
fn config_view(root: &Path) -> Value {
    let mut cfg = crate::config::read(root);
    cfg.retain(|key, _| CONFIG_FIELDS.contains(&key.as_str()));
    Value::Object(cfg)
}

fn arg<T: DeserializeOwned>(args: &Value, key: &str) -> Result<T> {
    trm_app_protocol::argument(args, key).map_err(|_| Error::code("invalid_request"))
}
fn string<'a>(args: &'a Value, key: &str) -> Result<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| Error::code("invalid_request"))
}
fn safe_path(lan: &Lan, session: &Session, raw: &str) -> Result<PathBuf> {
    if !resources::absolute(raw) {
        return Err(Error::code("invalid_path"));
    }
    let token = lan
        .resources
        .encode(Path::new(raw), &session.holder.device_id)?;
    lan.resources.decode(&token, &session.holder.device_id)
}
fn validate(lan: &Lan, session: &Session, cmd: &str, args: &mut Value) -> Result<()> {
    let path_keys: &[&str] = match cmd {
        "annot_load"
        | "annot_save"
        | "train_scan_dataset"
        | "train_inspect_dataset"
        | "synth_rename"
        | "synth_delete"
        | "role_import_pack" => &["path"],
        "role_cover_data_url" | "role_weight_replace" | "role_list_associate" => &["src"],
        "role_set_cover" => &["path"],
        "role_import_weights" => &["gpt", "sovits", "reference"],
        "annot_generate" => &["source"],
        "annot_relocate" => &["path", "dir"],
        "synth_start" => &["roleDir", "refWav"],
        "separate_start" => &["input"],
        _ => &[],
    };
    for key in path_keys {
        safe_path(lan, session, string(args, key)?)?;
    }
    if matches!(cmd, "annot_load" | "annot_save" | "annot_relocate") {
        let path = Path::new(string(args, "path")?);
        if !path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("list"))
        {
            return Err(Error::code("invalid_path"));
        }
        if let Some(rows) = args["rows"].as_array() {
            for row in rows {
                let wav = string(row, "wav")?;
                if resources::absolute(wav) {
                    safe_path(lan, session, wav)?;
                } else {
                    let candidate = path
                        .parent()
                        .ok_or_else(|| Error::code("invalid_path"))?
                        .join(resources::relative(wav)?);
                    safe_path(lan, session, &candidate.to_string_lossy())?;
                }
            }
        }
    }
    if cmd == "lan_config_set" {
        let patch = args["patch"]
            .as_object()
            .ok_or_else(|| Error::code("invalid_request"))?;
        if patch
            .keys()
            .any(|key| !CONFIG_FIELDS.contains(&key.as_str()))
        {
            return Err(Error::code("config_field_not_allowed"));
        }
        let defaults = crate::config::defaults();
        if patch.iter().any(|(k, v)| match &defaults[k] {
            Value::Bool(_) => !v.is_boolean(),
            Value::Number(_) => !v.is_number(),
            Value::String(_) => !v.is_string(),
            _ => true,
        }) {
            return Err(Error::code("invalid_request"));
        }
    }
    if cmd == "train_queue_add" {
        let path = string(&args["req"], "dataset")?;
        safe_path(lan, session, path)?;
        if let Some(output) = args["req"]["output_dir"].as_str().filter(|s| !s.is_empty()) {
            safe_path(lan, session, output)?;
        }
    }
    if cmd == "synth_start" {
        let role = crate::characters::role_dir(&lan.root, string(args, "roleId")?)
            .map_err(|e| Error::command(cmd, e))?;
        if resources::resolve_existing(&role)? != safe_path(lan, session, string(args, "roleDir")?)?
        {
            return Err(Error::code("invalid_path"));
        }
        if let Some(output) = args["opts"]["output_dir"]
            .as_str()
            .filter(|s| !s.is_empty())
        {
            safe_path(lan, session, output)?;
        }
        if let Some(references) = args["opts"]["aux_refs"].as_array() {
            for reference in references {
                safe_path(
                    lan,
                    session,
                    reference
                        .as_str()
                        .ok_or_else(|| Error::code("invalid_path"))?,
                )?;
            }
        }
    }
    if cmd == "separate_start" {
        if let Some(output) = args["output"].as_str().filter(|s| !s.is_empty()) {
            safe_path(lan, session, output)?;
        } else {
            args["output"] = json!(crate::paths::user_data(&lan.root).join("separated"));
        }
    }
    if cmd == "store_cancel" {
        string(args, "voiceId")?;
    }
    if cmd == "train_queue_action" {
        string(args, "id")?;
        if !matches!(string(args, "action")?, "cancel" | "retry" | "remove") {
            return Err(Error::code("command_not_allowed"));
        }
    }
    if cmd == "role_delete" && args["confirmed"] != true {
        return Err(Error::code("confirmation_required"));
    }
    if matches!(
        cmd,
        "role_delete"
            | "role_weight_replace"
            | "model_version_apply"
            | "role_import_pack"
            | "role_list_unlink"
            | "annot_save"
    ) {
        let queued = crate::train_queue::list(&lan.root).map_err(|e| Error::command(cmd, e))?;
        let active = queued["jobs"].as_array().is_some_and(|jobs| {
            jobs.iter().any(|j| {
                matches!(
                    j["state"].as_str(),
                    Some("queued" | "running" | "cancelling")
                )
            })
        });
        if lan.active_jobs.load(Ordering::SeqCst) > 0
            || crate::synth::is_busy()
            || crate::train::busy()
            || crate::separate::busy()
            || active
        {
            return Err(Error::code("resource_busy"));
        }
    }
    Ok(())
}

fn revision(lan: &Lan, key: &str) -> Result<String> {
    let value = if key == "config" {
        serde_json::to_vec(&config_view(&lan.root)).unwrap()
    } else {
        std::fs::read(key).map_err(Error::io)?
    };
    Ok(hex::encode(Sha256::digest(value)))
}
fn observe(lan: &Lan, session: &Session, key: String) -> Result<()> {
    let current = revision(lan, &key)?;
    session
        .revisions
        .lock()
        .unwrap()
        .entry(key)
        .or_insert(current);
    Ok(())
}
fn check_revision(lan: &Lan, session: &Session, key: &str, args: &Value) -> Result<()> {
    let current = revision(lan, key)?;
    let mut revisions = session.revisions.lock().unwrap();
    let expected = args["revision"]
        .as_str()
        .or_else(|| revisions.get(key).map(String::as_str));
    if expected != Some(current.as_str()) {
        revisions.remove(key);
        return Err(Error::code("conflict"));
    }
    Ok(())
}

/// Runs the command if it belongs to this group; `None` otherwise.
type CommandGroup = fn(&Command) -> Result<Option<Value>>;

/// One LAN command call, shared by the command groups below.
#[derive(Clone, Copy)]
struct Command<'a> {
    lan: &'a Lan,
    session: &'a Session,
    cmd: &'a str,
    args: &'a Value,
    request_id: &'a str,
}

impl Command<'_> {
    /// Edits to a character are versioned by its config file.
    fn role_key(&self, id: &str) -> Result<String> {
        Ok(crate::characters::role_dir(&self.lan.root, id)
            .map_err(|e| Error::command(self.cmd, e))?
            .join("config.json")
            .to_string_lossy()
            .into_owned())
    }
}

fn execute(
    lan: &Lan,
    session: &Session,
    cmd: &str,
    args: &Value,
    request_id: &str,
) -> Result<Value> {
    let command = Command {
        lan,
        session,
        cmd,
        args,
        request_id,
    };
    let edit_key = match cmd {
        "lan_config_set" => Some("config".to_owned()),
        "annot_save" => Some(string(args, "path")?.to_owned()),
        "role_update"
        | "role_delete"
        | "role_set_cover"
        | "role_cover_save"
        | "role_cover_reset"
        | "role_weight_replace"
        | "role_list_associate"
        | "role_list_unlink" => Some(command.role_key(string(args, "id")?)?),
        "model_version_apply" => Some(command.role_key(string(args, "target")?)?),
        _ => None,
    };
    if let Some(key) = &edit_key {
        check_revision(lan, session, key, args)?;
    }
    let groups: [CommandGroup; 6] = [
        status_command,
        synthesis_command,
        training_command,
        role_command,
        annotation_command,
        catalog_command,
    ];
    let mut result = None;
    for group in groups {
        result = group(&command)?;
        if result.is_some() {
            break;
        }
    }
    let Some(result) = result else {
        return Err(Error::code("command_not_allowed"));
    };
    if let Some(key) = edit_key {
        session.revisions.lock().unwrap().remove(&key);
    }
    if access(cmd)? && (cmd.starts_with("role_") || cmd == "model_version_apply") {
        lan.emit("roles-changed", Value::Null);
    }
    Ok(result)
}
/// Engine, asset and settings state. `None` when the command belongs to another group.
fn status_command(c: &Command) -> Result<Option<Value>> {
    use crate::{config, synth, train};
    let Command {
        lan,
        session,
        args,
        cmd,
        ..
    } = *c;
    let root = &c.lan.root;
    let failure = |e: String| Error::command(c.cmd, e);
    let value = match cmd {
        "shell_version" => json!(crate::shell_version()),
        "engine_status" => {
            let busy = synth::is_busy() || train::busy() || crate::separate::busy();
            json!({
                "runtime_ready": crate::paths::runtime_ready(root),
                "state": if busy { "busy" } else { "idle" },
                "compute_backend": synth::last_device().split(':').next().unwrap_or(""),
            })
        }
        "assets_status" => {
            let mut value = crate::engine_assets::assets_status(root);
            if let (Some(a), Some(b)) = (
                value.as_object_mut(),
                crate::gsv_cpp::status(root).as_object(),
            ) {
                a.extend(b.clone());
            }
            value
        }
        "provision_status" => crate::provision::provision_status(root),
        "onboarding_status" => crate::link_check::onboarding(root),
        "config_get" => {
            observe(lan, session, "config".into())?;
            config_view(root)
        }
        "config_describe" => json!({"groups":{"synthesis":CONFIG_FIELDS}}),
        "lan_config_set" => {
            let mut value = config::update_checked(root, arg(args, "patch")?, || {
                check_revision(lan, session, "config", args).map_err(|_| "conflict".to_owned())
            })
            .map_err(|e| {
                if e == "conflict" {
                    Error::code("conflict")
                } else {
                    failure(e)
                }
            })?;
            filter_config_event(&mut value);
            lan.emit("config-changed", value.clone());
            value
        }
        _ => return Ok(None),
    };
    Ok(Some(value))
}

/// Synthesis history, synthesis jobs and source separation. `None` when the command belongs to another group.
fn synthesis_command(c: &Command) -> Result<Option<Value>> {
    use crate::synth;
    let Command {
        lan,
        session,
        args,
        request_id,
        cmd,
        ..
    } = *c;
    let root = &c.lan.root;
    let failure = |e: String| Error::command(c.cmd, e);
    let app = || {
        c.lan
            .app
            .as_ref()
            .ok_or_else(|| Error::code("application_unavailable"))
    };
    let role_key = |id: &str| c.role_key(id);
    let value = match cmd {
        "synth_characters" => {
            let value = synth::list_characters(root);
            if let Some(roles) = value["roles"].as_array() {
                for role in roles {
                    if let Some(id) = role["id"].as_str() {
                        observe(lan, session, role_key(id)?)?;
                    }
                }
            }
            value
        }
        "synth_recent" => {
            synth::recent_outputs(root, args["limit"].as_u64().unwrap_or(8).min(500) as usize)
        }
        "synth_rename" => {
            json!(
                synth::rename_output(root, string(args, "path")?, string(args, "name")?)
                    .map_err(failure)?
            )
        }
        "synth_delete" => {
            synth::delete_output(root, string(args, "path")?).map_err(failure)?;
            Value::Null
        }
        "synth_start" => {
            let mut opts = args
                .get("opts")
                .filter(|v| v.is_object())
                .cloned()
                .unwrap_or(json!({}));
            opts["job_id"] = json!(request_id);
            opts["owner"] = json!(format!("lan:{}:{request_id}", session.holder.device_id));
            let reference = safe_path(lan, session, string(args, "refWav")?)?;
            let snapshot = crate::paths::user_data(root)
                .join("lan_jobs")
                .join(super::random_id()?);
            std::fs::create_dir_all(&snapshot).map_err(Error::io)?;
            let ref_copy = snapshot.join(
                reference
                    .file_name()
                    .ok_or_else(|| Error::code("invalid_path"))?,
            );
            std::fs::copy(reference, &ref_copy).map_err(Error::io)?;
            if let Some(references) = opts["aux_refs"].as_array_mut() {
                for (index, reference) in references.iter_mut().enumerate() {
                    let source = PathBuf::from(
                        reference
                            .as_str()
                            .ok_or_else(|| Error::code("invalid_path"))?,
                    );
                    let target = snapshot.join(format!(
                        "aux-{index}-{}",
                        source.file_name().unwrap_or_default().to_string_lossy()
                    ));
                    std::fs::copy(source, &target).map_err(Error::io)?;
                    *reference = json!(target);
                }
            }
            synth::synthesize(
                app()?,
                root,
                string(args, "roleId")?,
                Path::new(string(args, "roleDir")?),
                args["version"].as_str().unwrap_or("v2ProPlus"),
                string(args, "text")?,
                &ref_copy.to_string_lossy(),
                args["refText"].as_str().unwrap_or(""),
                args["refLang"].as_str().unwrap_or("zh"),
                args.get("params").unwrap_or(&json!({})),
                args["streaming"].as_bool().unwrap_or(true),
                &opts,
            )
            .map_err(failure)?
        }
        "lan_synth_cancel" => {
            let id = string(args, "id")?;
            synth::cancel_for(Some(&format!("lan:{}:{id}", session.holder.device_id)));
            Value::Null
        }
        "separate_status" => crate::separate::status(root),
        "separate_start" => crate::separate::run(
            app()?,
            root,
            string(args, "input")?,
            string(args, "output")?,
            string(args, "model")?,
            args["format"].as_str().unwrap_or("wav"),
            args["aggression"].as_u64().unwrap_or(10).min(20) as u32,
        )
        .map_err(failure)?,
        _ => return Ok(None),
    };
    Ok(Some(value))
}

/// Training status, the training queue and dataset checks. `None` when the command belongs to another group.
fn training_command(c: &Command) -> Result<Option<Value>> {
    use crate::{config, train, train_queue};
    let Command {
        lan,
        session,
        cmd,
        args,
        ..
    } = *c;
    let root = &c.lan.root;
    let failure = |e: String| Error::command(c.cmd, e);
    let app = || {
        c.lan
            .app
            .as_ref()
            .ok_or_else(|| Error::code("application_unavailable"))
    };
    let value = match cmd {
        "train_status" => train::status(root),
        "train_output_dir" => json!(config::train_output_dir(root)),
        "train_queue_list" => train_queue::list(root).map_err(failure)?,
        "train_scan_dataset" | "train_inspect_dataset" => {
            let path = Path::new(string(args, "path")?);
            if path.is_file() {
                super::files::safe_annotation(lan, session, path)?;
            }
            if cmd == "train_scan_dataset" {
                train::scan_dataset(path)
            } else {
                train::inspect_dataset(root, path)
            }
        }
        "train_queue_add" => {
            let mut req: train::TrainReq = arg(args, "req")?;
            let source = train_queue::annotation_source(Path::new(&req.dataset))
                .map_err(failure)?
                .ok_or_else(|| Error::code("invalid_dataset"))?;
            let snapshot = super::files::snapshot_dataset(lan, session, &source)?;
            req.dataset = snapshot.to_string_lossy().into_owned();
            train_queue::enqueue(app()?.clone(), root.clone(), req).map_err(failure)?
        }
        "train_queue_action" => train_queue::action(
            app()?.clone(),
            root.clone(),
            string(args, "id")?.into(),
            string(args, "action")?.into(),
        )
        .map_err(failure)?,
        _ => return Ok(None),
    };
    Ok(Some(value))
}

/// Character settings, covers, weights, reference lists and model versions. `None` when the command belongs to another group.
fn role_command(c: &Command) -> Result<Option<Value>> {
    use crate::{characters, model_versions, role_assets};
    let Command {
        lan,
        session,
        args,
        cmd,
        ..
    } = *c;
    let root = &c.lan.root;
    let failure = |e: String| Error::command(c.cmd, e);
    let role_key = |id: &str| c.role_key(id);
    let value = match cmd {
        "role_assets_get" => {
            let id = string(args, "id")?;
            let v = role_assets::details(root, id).map_err(failure)?;
            observe(lan, session, role_key(id)?)?;
            v
        }
        "model_versions_list" => {
            let id = string(args, "target")?;
            let v = json!(model_versions::list(root, id).map_err(failure)?);
            observe(lan, session, role_key(id)?)?;
            v
        }
        "model_version_apply" => json!(model_versions::apply(
            root,
            string(args, "target")?,
            string(args, "kind")?,
            string(args, "file")?
        )
        .map_err(failure)?),
        "role_update" => characters::update_meta(
            root,
            string(args, "id")?,
            string(args, "name")?,
            args["author"].as_str().unwrap_or(""),
        )
        .map_err(failure)?,
        "role_delete" => {
            characters::delete(root, string(args, "id")?).map_err(failure)?;
            Value::Null
        }
        "role_cover_data_url" => {
            json!(characters::cover_data_url(string(args, "src")?).map_err(failure)?)
        }
        "role_set_cover" => {
            characters::set_cover(root, string(args, "id")?, Path::new(string(args, "path")?))
                .map_err(failure)?
        }
        "role_cover_save" => {
            characters::save_cover(root, string(args, "id")?, string(args, "dataUrl")?)
                .map_err(failure)?
        }
        "role_cover_reset" => {
            characters::reset_cover(root, string(args, "id")?).map_err(failure)?
        }
        "role_weight_replace" => role_assets::replace_weight(
            root,
            string(args, "id")?,
            string(args, "kind")?,
            Path::new(string(args, "src")?),
            args["version"].as_str(),
        )
        .map_err(failure)?,
        "role_list_associate" => {
            let src = super::files::safe_annotation(lan, session, Path::new(string(args, "src")?))?;
            role_assets::associate(root, string(args, "id")?, &src).map_err(failure)?
        }
        "role_list_unlink" => role_assets::unlink(
            root,
            string(args, "id")?,
            arg(args, "index")?,
            args["file"].as_str(),
        )
        .map_err(failure)?,
        "role_import_pack" => {
            let pack = super::files::safe_pack(lan, session, Path::new(string(args, "path")?))?;
            let metadata = characters::pack_metadata(root, &pack).map_err(failure)?;
            let declared = metadata["id"].as_str().filter(|s| !s.trim().is_empty());
            let fallback = pack.file_stem().unwrap_or_default().to_string_lossy();
            let id = characters::safe_id(declared.unwrap_or(fallback.trim_end_matches("_voice")));
            if let Ok(key) = role_key(&id) {
                check_revision(lan, session, &key, args)?;
            }
            characters::install_zip(root, &pack).map_err(failure)?
        }
        "role_import_weights" => {
            let reference = PathBuf::from(string(args, "reference")?);
            let reference = if reference.extension().is_some_and(|e| e == "list") {
                super::files::safe_annotation(lan, session, &reference)?
            } else {
                reference
            };
            role_assets::import_weights(
                root,
                string(args, "name")?,
                Path::new(string(args, "gpt")?),
                Path::new(string(args, "sovits")?),
                &reference,
                args["text"].as_str().unwrap_or(""),
                args["lang"].as_str().unwrap_or(""),
            )
            .map_err(failure)?
        }
        "role_export" => {
            let id = string(args, "id")?;
            let dest = crate::paths::user_data(root)
                .join("exports")
                .join(super::random_id()?)
                .join(format!("{}_voice.zip", characters::safe_id(id)));
            std::fs::create_dir_all(dest.parent().unwrap()).map_err(Error::io)?;
            characters::export_zip(root, id, &dest).map_err(failure)?
        }
        _ => return Ok(None),
    };
    Ok(Some(value))
}

/// Annotation files and dataset import. `None` when the command belongs to another group.
fn annotation_command(c: &Command) -> Result<Option<Value>> {
    use crate::annot;
    let Command {
        lan,
        session,
        args,
        cmd,
        ..
    } = *c;
    let root = &c.lan.root;
    let failure = |e: String| Error::command(c.cmd, e);
    let app = || {
        c.lan
            .app
            .as_ref()
            .ok_or_else(|| Error::code("application_unavailable"))
    };
    let value = match cmd {
        "annot_load" => {
            let path =
                super::files::safe_annotation(lan, session, Path::new(string(args, "path")?))?;
            let value = annot::load(&path.to_string_lossy()).map_err(failure)?;
            observe(lan, session, path.to_string_lossy().into_owned())?;
            value
        }
        "annot_save" => {
            let mut rows: Vec<annot::Row> = arg(args, "rows")?;
            let path = Path::new(string(args, "path")?);
            for row in &mut rows {
                let wav = if resources::absolute(&row.wav) {
                    safe_path(lan, session, &row.wav)?
                } else {
                    safe_path(
                        lan,
                        session,
                        &path
                            .parent()
                            .unwrap()
                            .join(resources::relative(&row.wav)?)
                            .to_string_lossy(),
                    )?
                };
                row.wav = wav.to_string_lossy().into_owned();
            }
            annot::save(&path.to_string_lossy(), &rows).map_err(failure)?
        }
        "annot_relocate" => annot::relocate_in(
            string(args, "path")?,
            arg(args, "rows")?,
            string(args, "dir")?,
        )
        .map_err(failure)?,
        "annot_generate" => annot::generate_for_app(
            root,
            Path::new(string(args, "source")?),
            args["speaker"].as_str(),
            args["lang"].as_str(),
            app()?,
            None,
        )
        .map_err(failure)?,
        "lan_dataset_import" => super::files::import_dataset(lan, session, args)?,
        _ => return Ok(None),
    };
    Ok(Some(value))
}

/// Downloads, the character store and the plaza feed. `None` when the command belongs to another group.
fn catalog_command(c: &Command) -> Result<Option<Value>> {
    use crate::store;
    let Command { cmd, args, .. } = *c;
    let root = &c.lan.root;
    let failure = |e: String| Error::command(c.cmd, e);
    let app = || {
        c.lan
            .app
            .as_ref()
            .ok_or_else(|| Error::code("application_unavailable"))
    };
    let value = match cmd {
        "extra_list" => crate::extra_assets::list(root),
        "store_catalog" => {
            store::fetch_store_catalog(root, args["preferRemote"].as_bool().unwrap_or(true))
        }
        "store_staged" => store::staged_status(root),
        "community_links" => crate::community_catalog::links(root),
        "cover_resolve_many" => Value::Object(store::resolve_covers(
            root,
            &arg::<Vec<String>>(args, "urls")?,
        )),
        "store_cancel" => {
            store::cancel_store_download(string(args, "voiceId")?);
            Value::Null
        }
        "store_discard_staged" => {
            store::discard_staged(root, string(args, "voiceId")?).map_err(failure)?;
            Value::Null
        }
        "store_install" | "store_install_staged" => {
            // Resolve the entry from the host's catalog; a client cannot supply arbitrary download instructions.
            let id = string(&args["entry"], "id")?;
            let catalog = store::fetch_store_catalog(root, false);
            let entry = find_entry(&catalog, id).ok_or_else(|| Error::code("invalid_request"))?;
            if cmd == "store_install" {
                store::install_voice_entry(app()?.clone(), root.clone(), entry).map_err(failure)?
            } else {
                store::install_staged(app()?.clone(), root.clone(), entry).map_err(failure)?
            }
        }
        "plaza_fetch" => {
            let app = app()?;
            use tauri::Manager;
            tauri::async_runtime::block_on(crate::plaza_fetch(app.state())).map_err(|e| Error {
                code: "command_failed".into(),
                message: Some(e.message),
                diagnostic: Some(json!(e.diagnostic)),
            })?
        }
        _ => return Ok(None),
    };
    Ok(Some(value))
}
fn find_entry(value: &Value, id: &str) -> Option<Value> {
    match value {
        Value::Object(map) if map.get("id").and_then(Value::as_str) == Some(id) => {
            Some(value.clone())
        }
        Value::Object(map) => map.values().find_map(|v| find_entry(v, id)),
        Value::Array(values) => values.iter().find_map(|v| find_entry(v, id)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn command_allowlist_is_closed_by_default() {
        for cmd in [
            "config_set",
            "train_cancel",
            "synth_cancel",
            "lan_set",
            "close_finish",
            "ui.invoke",
            "ui.file",
            "plugin:opener|open_path",
            "future_command",
        ] {
            assert_eq!(access(cmd).unwrap_err().code, "command_not_allowed");
        }
        assert!(!access("synth_recent").unwrap());
        assert!(access("synth_start").unwrap());
    }
}
