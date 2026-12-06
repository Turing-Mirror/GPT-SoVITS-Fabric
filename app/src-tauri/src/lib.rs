//! GPT-SoVITS Fabric shell (Tauri).
//!
//! Stages 1–4: window/UI, worker bridge, Runtime provision, voice catalog & store.

mod annot;
mod asset_scope;
mod autostart;
pub mod catalog;
mod characters;
mod community_account;
mod community_catalog;
mod community_publish;
mod config;
mod crash;
mod diagnostics;
mod download;
#[cfg(test)]
#[path = "../tests/support/e2e_download.rs"]
mod e2e_download;
mod engine_assets;
mod extra_assets;
mod extract;
mod gpu_pref;
mod gsv_cpp;
mod hf;
mod i18n;
mod known_issues;
mod lan;
mod legacy;
mod link_check;
mod local_api;
mod logging;
mod mirrors;
mod model_versions;
mod openai_api;
pub mod paths;
pub mod plaza;
mod provision;
mod publication_packs;
mod role_assets;
mod selfcheck;
mod separate;
mod shell_extras;
mod signed_update;
mod store;
mod synth;
mod telemetry;
#[cfg(test)]
mod testutil;
mod tool_window;
mod train;
mod train_queue;
mod ui_assets;
pub mod update;
mod vcredist;
mod wallpaper;
mod window_watch;
mod worker;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde_json::{json, Map, Value};
use tauri::{AppHandle, Emitter, Manager, State};

struct AppState {
    root: PathBuf,
}

fn lan_error(error: lan::Error) -> diagnostics::CommandError {
    diagnostics::CommandError::new("lan_set", error.message.unwrap_or(error.code))
}

#[tauri::command]
fn lan_status(app: AppHandle) -> Value {
    match lan::get(&app) {
        Ok(lan) => lan.status(),
        Err(e) => {
            json!({
                "enabled": false,
                "address": "",
                "port": lan::DEFAULT_PORT,
                "addresses": lan::addresses(),
                "error": e.to_string(),
            })
        }
    }
}
#[tauri::command]
async fn lan_set(
    app: AppHandle,
    enabled: bool,
    address: Option<String>,
    port: Option<u16>,
) -> Result<Value, diagnostics::CommandError> {
    lan::get(&app)
        .map_err(lan_error)?
        .set(enabled, address, port)
        .await
        .map_err(lan_error)
}
#[tauri::command]
fn lan_invite(app: AppHandle) -> Result<Value, diagnostics::CommandError> {
    lan::get(&app)
        .map_err(lan_error)?
        .invite()
        .map_err(lan_error)
}
#[tauri::command]
fn lan_devices(app: AppHandle) -> Result<Value, diagnostics::CommandError> {
    Ok(lan::get(&app).map_err(lan_error)?.device_list())
}
#[tauri::command]
async fn lan_revoke(app: AppHandle, id: String) -> Result<(), diagnostics::CommandError> {
    lan::get(&app)
        .map_err(lan_error)?
        .revoke(&id)
        .await
        .map_err(lan_error)
}
#[tauri::command]
fn lan_control(app: AppHandle) -> Result<Value, diagnostics::CommandError> {
    Ok(lan::get(&app).map_err(lan_error)?.control(None))
}
#[tauri::command]
async fn lan_control_take(app: AppHandle) -> Result<Value, diagnostics::CommandError> {
    let lan = lan::get(&app).map_err(lan_error)?;
    let _gate = lan.execute.lock().await;
    lan.leases.revoke_remote();
    lan.local_changed();
    Ok(lan.control(None))
}

#[tauri::command]
fn openai_api_status() -> Value {
    openai_api::status()
}

#[tauri::command]
async fn openai_api_set(enabled: bool, port: u16) -> Result<Value, diagnostics::CommandError> {
    openai_api::set(enabled, port).await
}

fn root_clone(state: &State<'_, Mutex<AppState>>) -> Result<PathBuf, String> {
    let g = state.lock().map_err(|e| e.to_string())?;
    Ok(g.root.clone())
}

/// engine-core readiness for the first-run gate.
#[tauri::command]
fn assets_status(state: State<'_, Mutex<AppState>>) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = (|| {
        let root = root_clone(&state)?;
        let mut status = engine_assets::assets_status(&root);
        if let (Some(status), Some(vulkan)) =
            (status.as_object_mut(), gsv_cpp::status(&root).as_object())
        {
            status.extend(vulkan.clone());
        }
        Ok(status)
    })();
    result.map_err(|error| diagnostics::CommandError::new("assets_status", error))
}

#[tauri::command]
async fn assets_ensure_gsv_cpp(
    app: AppHandle,
    state: State<'_, Mutex<AppState>>,
) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> =
        async {
            let root = root_clone(&state)?;
            tauri::async_runtime::spawn_blocking(move || {
                let progress: download::ProgressFn =
                    Arc::new(move |done, total, _| {
                        let percent = (done as f64 / total.max(1) as f64 * 100.0).clamp(0.0, 100.0);
                        let _ = app.emit("provision-progress", json!({
                "phase": "gsv-cpp", "done": done, "total": total, "percent": percent,
            }));
                    });
                gsv_cpp::ensure(&root, progress)
            })
            .await
            .map_err(|error| error.to_string())?
        }
        .await;
    result.map_err(|error| diagnostics::CommandError::new("assets_ensure_gsv_cpp", error))
}

#[tauri::command]
fn assets_cancel_gsv_cpp() {
    gsv_cpp::cancel();
}

/// 下载进度文案用的体积格式（与 provision 侧保持一致）。
fn fmt_size(n: u64) -> String {
    if n >= 1_000_000_000 {
        format!("{:.2} GB", n as f64 / 1e9)
    } else if n >= 1_000_000 {
        format!("{:.1} MB", n as f64 / 1e6)
    } else if n >= 1_000 {
        format!("{:.0} KB", n as f64 / 1e3)
    } else {
        format!("{n} B")
    }
}

/// 补全引擎资源（engine-core：hubert / roberta / s1v3 / v2ProPlus 底模 / sv / g2pw）。
///
/// 下载进度转发到 `provision-progress` 事件（phase=engine-core）。以前这里
/// 不传进度回调，首次安装的进度条在 Runtime 下完后停在原地不动 —— 而引擎
/// 资源几百 MB 正在下载，看起来和卡死一模一样。
#[tauri::command]
async fn assets_ensure_engine_core(
    app: AppHandle,
    state: State<'_, Mutex<AppState>>,
) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = async {
        let root = root_clone(&state)?;
        tauri::async_runtime::spawn_blocking(move || {
            let cb: download::ProgressFn = Arc::new(move |done, total, phase| {
                let pct = ((done as f64 / total.max(1) as f64) * 100.0).clamp(0.0, 100.0);
                let m = match phase {
                    "verify" => crate::i18n::t("s.34e863a12e"),
                    other if other.starts_with("connecting:") => {
                        crate::i18n::te("s.727e8c1993", &(fmt_size(total)))
                    }
                    _ if done == 0 => crate::i18n::t("s.6bde20da46"),
                    _ => crate::i18n::tn(
                        "s.1342ffb704",
                        &[&fmt_size(done), &fmt_size(total), &format!("{:.1}", pct)],
                    ),
                };
                let _ = app.emit(
                    "provision-progress",
                    json!({
                        "phase": "engine-core",
                        "done": done,
                        "total": total.max(1),
                        "percent": pct,
                        "message": m,
                    }),
                );
            });
            engine_assets::ensure_engine_core(&root, Some(cb)).map(|_| json!({"ok": true}))
        })
        .await
        .map_err(|e| e.to_string())?
    }
    .await;
    result.map_err(|error| diagnostics::CommandError::new("assets_ensure_engine_core", error))
}

#[tauri::command]
fn assets_cancel_engine_core() {
    engine_assets::cancel_engine_core();
}

/// 机器上装没装 VC++ 运行库。补全页据此决定要不要显示那一步。
#[tauri::command]
fn vcredist_installed() -> bool {
    vcredist::installed()
}

/// 补全 VC++ 运行库安装包。进度走 `provision-progress`（phase=vcredist）。
#[tauri::command]
async fn assets_ensure_vcredist(
    app: AppHandle,
    state: State<'_, Mutex<AppState>>,
) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = async {
        let root = root_clone(&state)?;
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        tauri::async_runtime::spawn_blocking(move || {
            let cb: download::ProgressFn = Arc::new(move |done, total, phase| {
                let pct = ((done as f64 / total.max(1) as f64) * 100.0).clamp(0.0, 100.0);
                let m = match phase {
                    "verify" => crate::i18n::t("s.3b227dfa30"),
                    other if other.starts_with("connecting:") => {
                        crate::i18n::te("s.c86b0f4fc1", &(fmt_size(total)))
                    }
                    _ if done == 0 => crate::i18n::t("s.3a05d4d51e"),
                    _ => crate::i18n::tn(
                        "s.350261fb86",
                        &[&fmt_size(done), &fmt_size(total), &format!("{:.1}", pct)],
                    ),
                };
                let _ = app.emit(
                    "provision-progress",
                    json!({
                        "phase": "vcredist",
                        "done": done,
                        "total": total.max(1),
                        "percent": pct,
                        "message": m,
                    }),
                );
            });
            vcredist::ensure_pack(&root, cancel, Some(cb)).map(|_| json!({"ok": true}))
        })
        .await
        .map_err(|e| e.to_string())?
    }
    .await;
    result.map_err(|error| diagnostics::CommandError::new("assets_ensure_vcredist", error))
}

/// 静默安装 VC++ 运行库。要 UAC，用户点了才走到这里。
#[tauri::command]
async fn vcredist_install(
    state: State<'_, Mutex<AppState>>,
) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = async {
        let root = root_clone(&state)?;
        tauri::async_runtime::spawn_blocking(move || {
            vcredist::install(&root).map(|m| json!({"ok": true, "message": m}))
        })
        .await
        .map_err(|e| e.to_string())?
    }
    .await;
    result.map_err(|error| diagnostics::CommandError::new("vcredist_install", error))
}

/// Full effective settings (defaults overlaid with saved values).
#[tauri::command]
fn config_get(state: State<'_, Mutex<AppState>>) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> =
        (|| Ok(Value::Object(config::read(&root_clone(&state)?))))();
    result.map_err(|error| diagnostics::CommandError::new("config_get", error))
}

/// Switch shell locale (tray / status message_code). Frontend keeps its own pack.
#[tauri::command]
fn i18n_set_locale(locale: String) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = (|| {
        if !i18n::supported(&locale) {
            return Err(format!("unsupported locale: {locale}"));
        }
        i18n::set_locale(&locale);
        Ok(json!({"ok": true, "locale": locale}))
    })();
    result.map_err(|error| diagnostics::CommandError::new("i18n_set_locale", error))
}

#[tauri::command]
fn i18n_get_locale() -> String {
    i18n::current()
}

/// Which keys belong to which settings group, and which are hot vs cold.
#[tauri::command]
fn config_describe() -> Value {
    config::describe()
}

/// Merge a patch, persist, mirror into inuse, and push hot keys to a running
/// stream. Returns `needs_restart` for the cold keys the UI must warn about.
#[tauri::command]
fn config_set(
    app: AppHandle,
    state: State<'_, Mutex<AppState>>,
    patch: Map<String, Value>,
) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = (|| {
        let root = root_clone(&state)?;
        let out = config::update(&root, patch.clone())?;
        // 壁纸路径也可能由导入配置档案写进来（不是走选择框），同样要放行。
        if let Some(Value::String(p)) = patch.get("wallpaper_path") {
            asset_scope::grant_file(&app, p);
        }
        // 这里以前还会把补丁同步进「音色参数档案」（voices::persist_profile_patch）。
        // 那是 RVC 的按音色存一套变声参数的机制，这个产品没有档案这回事 ——
        // 角色的推荐参数在角色包自己的 config.json 里。
        let _ = app.emit("config-changed", &out);
        Ok(out)
    })();
    result.map_err(|error| diagnostics::CommandError::new("config_set", error))
}

/// 开机自启状态（读 HKCU Run 键）。状态以注册表为准，不走 app_config：
/// 自启是这台机器的行为，不该跟着配置档案走。
#[tauri::command]
fn autostart_get() -> autostart::AutostartStatus {
    autostart::get()
}

#[tauri::command]
fn autostart_set(enabled: bool) -> Result<(), diagnostics::CommandError> {
    let result: Result<(), String> = autostart::set(enabled);
    result.map_err(|error| diagnostics::CommandError::new("autostart_set", error))
}

/// 封面批量本地化（商店 / 模型页 / 首页共用）。返回 url → 本地缓存路径；
/// 失败的条目为空串，前端回退远程直连。
#[tauri::command]
async fn cover_resolve_many(
    state: State<'_, Mutex<AppState>>,
    urls: Vec<String>,
) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = async {
        let root = root_clone(&state)?;
        tauri::async_runtime::spawn_blocking(move || {
            Ok::<Value, String>(Value::Object(store::resolve_covers(&root, &urls)))
        })
        .await
        .map_err(|e| e.to_string())?
    }
    .await;
    result.map_err(|error| diagnostics::CommandError::new("cover_resolve_many", error))
}

/// Native image picker for the wallpaper setting. Returns the chosen path or
/// null when the user cancels. No size/dimension limits: the file is only
/// referenced by path and decoded by the webview on its own time — a huge
/// image merely loads slowly, it cannot break anything.
#[tauri::command]
fn pick_wallpaper(window: tauri::WebviewWindow) -> Option<String> {
    let picked = crate::shell_extras::dialog_on(Some(&window))
        .add_filter(
            crate::i18n::t("s.be8da62ea1"),
            &["jpg", "jpeg", "png", "webp", "bmp"],
        )
        .set_title(crate::i18n::t("s.501fdcd3ef"))
        .pick_file()
        .map(|p| p.to_string_lossy().into_owned());
    // 壁纸可以是盘上任何一张图，asset 协议只放行选中的这一个文件。
    if let Some(ref p) = picked {
        asset_scope::grant_file(window.app_handle(), p);
    }
    picked
}

/// Ask the catalog whether a newer build exists.
#[tauri::command]
async fn update_check() -> Result<Value, diagnostics::CommandError> {
    let result = tauri::async_runtime::spawn_blocking(|| update::check(12))
        .await
        .map_err(|e| e.to_string())
        .and_then(|r| r);
    result.map_err(|error| diagnostics::CommandError::new("update_check", error))
}

#[tauri::command]
fn diagnostic_navigate(app: AppHandle, target: String) -> Result<(), diagnostics::CommandError> {
    let result = (|| -> Result<(), String> {
        if !matches!(target.as_str(), "community" | "runtime") {
            return Err("unsupported diagnostic destination".into());
        }
        let main = app
            .get_webview_window("main")
            .ok_or("main window unavailable")?;
        main.unminimize().map_err(|e| e.to_string())?;
        main.show().map_err(|e| e.to_string())?;
        main.set_focus().map_err(|e| e.to_string())?;
        main.emit("diagnostic-navigate", &target)
            .map_err(|e| e.to_string())
    })();
    result.map_err(|error| diagnostics::CommandError::new("diagnostic_navigate", error))
}

#[tauri::command]
fn diagnostic_system_action(action: String) -> Result<(), diagnostics::CommandError> {
    let result = (|| -> Result<(), String> {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            let windows = std::env::var_os("SystemRoot").ok_or("Windows directory unavailable")?;
            let system = std::path::PathBuf::from(windows).join("System32");
            let mut command = match action.as_str() {
                "open_performance_options" => {
                    std::process::Command::new(system.join("SystemPropertiesPerformance.exe"))
                }
                "open_storage_cleanup" => {
                    let mut cmd = std::process::Command::new(system.join("cmd.exe"));
                    cmd.args(["/C", "start", "", "ms-settings:storagesense"]);
                    cmd
                }
                _ => return Err("unsupported system action".into()),
            };
            command
                .creation_flags(0x08000000)
                .spawn()
                .map_err(|e| e.to_string())?;
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = action;
            Err("system action unavailable".into())
        }
    })();
    result.map_err(|error| diagnostics::CommandError::new("diagnostic_system_action", error))
}

/// Download a gui_patch and swap the external frontend/ directory.
#[tauri::command]
async fn update_apply(
    state: State<'_, Mutex<AppState>>,
    url: String,
    sha256: String,
) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = async {
        let root = root_clone(&state)?;
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        tauri::async_runtime::spawn_blocking(move || {
            update::apply_gui_patch(&root, &url, &sha256, cancel)
                .map(|p| json!({"ok": true, "path": p.to_string_lossy(), "restart_required": true}))
        })
        .await
        .map_err(|e| e.to_string())?
    }
    .await;
    result.map_err(|error| diagnostics::CommandError::new("update_apply", error))
}

/// Register / unregister the global hotkeys.
#[tauri::command]
fn hotkeys_apply(app: AppHandle, enabled: bool) -> Value {
    let out = shell_extras::apply_hotkeys(&app, enabled);
    // 取消了「全局」的那些组合由前端的 keydown 接住，前端得知道改了什么。
    // 设置页每改一次快捷键都会调到这里，正好是通知的时机。
    let _ = app.emit("hotkeys://changed", ());
    out
}

/// 出包之前，把这个包里已经能看出来的问题先摆给用户看。
///
/// 支援收到的包里，相当一部分结论用户自己就能得出（选错模型、数据集没读进去、
/// 上次训练是被显存不足带走的）。这条命令只读盘，不改任何东西。
#[tauri::command]
async fn diagnostics_self_check(
    state: State<'_, Mutex<AppState>>,
) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = async {
        let root = root_clone(&state)?;
        tauri::async_runtime::spawn_blocking(move || json!(selfcheck::run(&root)))
            .await
            .map_err(|e| e.to_string())
    }
    .await;
    result.map_err(|error| diagnostics::CommandError::new("diagnostics_self_check", error))
}

/// 数据集抽样体检：总时长估计、采样率与声道分布。拿不到 ffprobe 就返回
/// available=false，界面不显示这一块。
#[tauri::command]
async fn train_inspect_dataset(
    state: State<'_, Mutex<AppState>>,
    path: String,
) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = async {
        let root = root_clone(&state)?;
        tauri::async_runtime::spawn_blocking(move || {
            train::inspect_dataset(&root, std::path::Path::new(&path))
        })
        .await
        .map_err(|e| e.to_string())
    }
    .await;
    result.map_err(|error| diagnostics::CommandError::new("train_inspect_dataset", error))
}

/// 每个实验、每一类可清理的产物各占多少。只扫不删。
#[tauri::command]
async fn train_cleanup_scan(
    state: State<'_, Mutex<AppState>>,
) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = async {
        let root = root_clone(&state)?;
        tauri::async_runtime::spawn_blocking(move || train::cleanup_scan(&root))
            .await
            .map_err(|e| e.to_string())
    }
    .await;
    result.map_err(|error| diagnostics::CommandError::new("train_cleanup_scan", error))
}

/// 删掉指定实验的指定几类。类别必须明确勾选，没有「一键清理全部」。
#[tauri::command]
async fn train_cleanup_apply(
    state: State<'_, Mutex<AppState>>,
    exp: String,
    kinds: Vec<String>,
) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = async {
        let root = root_clone(&state)?;
        tauri::async_runtime::spawn_blocking(move || {
            train::cleanup_apply(&root, &exp, &kinds).map(|freed| {
                json!({
                    "freed_bytes": freed,
                    "freed_mb": format!("{:.1}", freed as f64 / (1024.0 * 1024.0)),
                })
            })
        })
        .await
        .map_err(|e| e.to_string())?
    }
    .await;
    result.map_err(|error| diagnostics::CommandError::new("train_cleanup_apply", error))
}

/// 各个目录各占多少磁盘。
#[tauri::command]
async fn storage_usage(
    state: State<'_, Mutex<AppState>>,
) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = async {
        let root = root_clone(&state)?;
        tauri::async_runtime::spawn_blocking(move || shell_extras::storage_usage(&root))
            .await
            .map_err(|e| e.to_string())
    }
    .await;
    result.map_err(|error| diagnostics::CommandError::new("storage_usage", error))
}

#[tauri::command]
async fn gsv_cpp_clear_cache(
    state: State<'_, Mutex<AppState>>,
) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = async {
        let root = root_clone(&state)?;
        tauri::async_runtime::spawn_blocking(move || shell_extras::clear_gsv_cpp_cache(&root))
            .await
            .map_err(|err| err.to_string())?
    }
    .await;
    result.map_err(|error| diagnostics::CommandError::new("gsv_cpp_clear_cache", error))
}

/// 选完数据集立刻数一遍：这个目录里到底有几个音频。
#[tauri::command]
async fn train_scan_dataset(path: String) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = async {
        tauri::async_runtime::spawn_blocking(move || {
            train::scan_dataset(std::path::Path::new(&path))
        })
        .await
        .map_err(|e| e.to_string())
    }
    .await;
    result.map_err(|error| diagnostics::CommandError::new("train_scan_dataset", error))
}

/// 这台机器踩到哪些我们已经知道的坑。开机后台校验一次，命中就在底栏上方提示。
#[tauri::command]
async fn known_issues_check(
    state: State<'_, Mutex<AppState>>,
) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = async {
        let root = root_clone(&state)?;
        tauri::async_runtime::spawn_blocking(move || json!(known_issues::hits(&root)))
            .await
            .map_err(|e| e.to_string())
    }
    .await;
    result.map_err(|error| diagnostics::CommandError::new("known_issues_check", error))
}

/// 随包附带的 MCP 程序的完整路径。开发环境里找不到时返回 None。
#[tauri::command]
fn api_mcp_path() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    let mcp = exe.parent()?.join("gpt-sovits-fabric-mcp.exe");
    mcp.is_file().then(|| mcp.to_string_lossy().into_owned())
}

/// 一段可以直接粘进群里的环境信息。
#[tauri::command]
async fn diagnostics_summary_text(
    state: State<'_, Mutex<AppState>>,
) -> Result<String, diagnostics::CommandError> {
    let result: Result<String, String> = async {
        let root = root_clone(&state)?;
        tauri::async_runtime::spawn_blocking(move || shell_extras::summary_text(&root))
            .await
            .map_err(|e| e.to_string())
    }
    .await;
    result.map_err(|error| diagnostics::CommandError::new("diagnostics_summary_text", error))
}

/// 新手进度的三步状态（见 link_check.rs 的 onboarding）。
#[tauri::command(async)]
fn onboarding_status(
    state: State<'_, Mutex<AppState>>,
) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = (|| Ok(link_check::onboarding(&root_clone(&state)?)))();
    result.map_err(|error| diagnostics::CommandError::new("onboarding_status", error))
}

/// 出包之前，把包里会有哪些文件、各自多大摆出来。
///
/// 用户是拿这个包去群里求助的。「里面只有日志和配置」是一句承诺，这份清单是
/// 这句承诺的凭据。
#[tauri::command]
async fn diagnostics_preview(
    state: State<'_, Mutex<AppState>>,
) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = async {
        let root = root_clone(&state)?;
        tauri::async_runtime::spawn_blocking(move || shell_extras::diagnostics_preview(&root))
            .await
            .map_err(|e| e.to_string())
    }
    .await;
    result.map_err(|error| diagnostics::CommandError::new("diagnostics_preview", error))
}

/// Zip logs + machine info + settings for support.
///
/// `with_perf`：前端先问用户是否跑约一分钟的性能测试。
/// `report`：用户填的群昵称 / QQ / 问题描述，可以整个不给（老前端、或用户
/// 什么都没填），那就不写 `report.json`。
#[tauri::command]
async fn diagnostics_build(
    state: State<'_, Mutex<AppState>>,
    report: Option<shell_extras::UserReport>,
) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = async {
        let root = root_clone(&state)?;
        let report = report.unwrap_or_default();
        tauri::async_runtime::spawn_blocking(move || {
            shell_extras::build_diagnostics(&root, &report).map(|(p, perf_note)| {
                let _ = shell_extras::reveal(&p);
                json!({
                    "ok": true,
                    "path": p.to_string_lossy(),
                    "perf_note": perf_note,
                })
            })
        })
        .await
        .map_err(|e| e.to_string())?
    }
    .await;
    result.map_err(|error| diagnostics::CommandError::new("diagnostics_build", error))
}

/// Bundle the current voice's config + profiles for paid tuning.
#[tauri::command]
async fn consult_build(
    state: State<'_, Mutex<AppState>>,
    note: String,
) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = async {
        let root = root_clone(&state)?;
        tauri::async_runtime::spawn_blocking(move || {
            shell_extras::build_consult_pack(&root, &note).map(|p| {
                let _ = shell_extras::reveal(&p);
                json!({"ok": true, "path": p.to_string_lossy()})
            })
        })
        .await
        .map_err(|e| e.to_string())?
    }
    .await;
    result.map_err(|error| diagnostics::CommandError::new("consult_build", error))
}

/// More page: how much regenerable cache is sitting on disk.
///
/// `(async)`: footprint 递归走 TEMP 与诊断目录，文件多时上百毫秒。同步命令
/// 跑在主线程上，「其他」页每次进存储区都会顿一下；挪到线程池只是加个词。
#[tauri::command(async)]
fn cache_status(state: State<'_, Mutex<AppState>>) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = (|| {
        let root = root_clone(&state)?;
        let bytes = paths::cache_footprint(&root);
        Ok(json!({
            "bytes": bytes,
            "mb": format!("{:.1}", bytes as f64 / (1024.0 * 1024.0)),
        }))
    })();
    result.map_err(|error| diagnostics::CommandError::new("cache_status", error))
}

/// More page: wipe logs + TEMP + leftover downloads. Confirm in the UI first.
///
/// `(async)` 同上：删除是成片的文件操作，不该占着主线程。
#[tauri::command(async)]
fn cache_clear(state: State<'_, Mutex<AppState>>) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = (|| {
        let root = root_clone(&state)?;
        let stats = paths::clear_user_cache(&root);
        paths::log_clean_stats(&crate::i18n::t("s.cacheClear"), &root, &stats);
        Ok(json!({
            "ok": true,
            "removed_files": stats.removed_files,
            "removed_dirs": stats.removed_dirs,
            "failed": stats.failed,
            "freed_bytes": stats.freed_bytes,
            "freed_mb": format!("{:.1}", stats.freed_bytes as f64 / (1024.0 * 1024.0)),
        }))
    })();
    result.map_err(|error| diagnostics::CommandError::new("cache_clear", error))
}

/// Open a folder under User_Data in the file manager.
#[tauri::command]
fn reveal_user_dir(
    state: State<'_, Mutex<AppState>>,
    name: String,
) -> Result<(), diagnostics::CommandError> {
    let result: Result<(), String> = (|| {
        let root = root_clone(&state)?;
        let dir = paths::user_data(&root).join(name);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        shell_extras::reveal(&dir.join("x"))
    })();
    result.map_err(|error| diagnostics::CommandError::new("reveal_user_dir", error))
}

/// Opt-in daily ping. No-op when the user has not agreed.
#[tauri::command]
async fn telemetry_tick(
    state: State<'_, Mutex<AppState>>,
) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = async {
        let root = root_clone(&state)?;
        let accel = provision::read_package_meta_variant(&root).unwrap_or_else(|| "unknown".into());
        tauri::async_runtime::spawn_blocking(move || {
            Ok(telemetry::tick(&root, update::APP_VERSION, &accel))
        })
        .await
        .map_err(|e| e.to_string())?
    }
    .await;
    result.map_err(|error| diagnostics::CommandError::new("telemetry_tick", error))
}

/// The UI answered the close prompt.
#[tauri::command]
fn close_finish(app: AppHandle, to_tray: bool) {
    shell_extras::finish_close(&app, to_tray);
}

/// Strategy B: replace the exe through the signed updater feed.
#[tauri::command]
async fn update_app(app: AppHandle) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = async { update::run_app_updater(&app).await }.await;
    result.map_err(|error| diagnostics::CommandError::new("update_app", error))
}

/// 打开一个独立工具窗口（人声分离 / 训练音色 / 语音转换）。
///
/// 必须是 async：同步 command 跑在 WebView2 的 IPC 消息回调里，在那里同步建
/// 第二个 webview，wry 会泵消息等 controller 创建完成（wait_with_pump），
/// 而完成回调要等外层 IPC 回调先返回才能送达——两边互等，窗口永远白屏，
/// 之后所有命令全部挂起（wry#583 同款死锁）。改成 async 后命令体跑在
/// tokio 线程上，建窗经事件循环顶层派发，回调能正常送达。
#[tauri::command]
async fn tools_open(app: AppHandle, kind: String) -> Result<(), diagnostics::CommandError> {
    let result: Result<(), String> = async { tool_window::open(&app, &kind) }.await;
    result.map_err(|error| diagnostics::CommandError::new("tools_open", error))
}

/// Shipping version. The 「其他」page had this typed in as a literal, so it
/// would quietly disagree with the binary after any bump.
#[tauri::command]
fn shell_version() -> &'static str {
    update::APP_VERSION
}

/// Reported by the UI on first paint. Turns "the window is blank" from an
/// unfalsifiable user report into a line in `shell.log`.
#[tauri::command]
fn ui_ready() {
    ui_assets::mark_ui_ready();
}

/// Anything the UI's own error screen wants to show, written to `shell.log`.
/// Frontend exceptions otherwise die inside the webview console, which nobody
/// on a user's machine can open.
#[tauri::command]
fn ui_log(line: String) {
    // Bound it: an error loop must not be able to fill the disk one message at
    // a time.
    let line: String = line.chars().take(2000).collect();
    // Rate-limit too. This command is synchronous, which means it runs inline
    // on the thread that receives IPC — the window's own UI thread on Windows —
    // and it touches the disk. A frontend stuck in an error loop calling it
    // would freeze the window rather than report the problem.
    static GATE: Mutex<Option<(std::time::Instant, u32)>> = Mutex::new(None);
    const PER_WINDOW: u32 = 30;
    let window = std::time::Duration::from_secs(10);
    let mut g = GATE.lock().unwrap_or_else(|e| e.into_inner());
    let (since, count) = match *g {
        Some((t, n)) if t.elapsed() < window => (t, n),
        _ => (std::time::Instant::now(), 0),
    };
    *g = Some((since, count + 1));
    drop(g);
    match count {
        n if n < PER_WINDOW => logging::shell_log!("[ui] {line}"),
        n if n == PER_WINDOW => {
            logging::shell_log!(crate::i18n::t("s.b76d1399ec"))
        }
        _ => {}
    }
}

/// Plaza feed + changelog, already filtered for this version and today's date.
///
/// `plaza.rs` had no caller at all: the page shipped hardcoded placeholder
/// cards and a stale 1.2.4 changelog while the parser, the cnb.cool image
/// restriction and the placement rules all sat unused.
#[tauri::command]
async fn plaza_fetch(
    state: State<'_, Mutex<AppState>>,
) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = async {
        let root = root_clone(&state)?;
        tauri::async_runtime::spawn_blocking(move || {
            let (items, changelog, errors) = plaza::fetch(12);
            let today = plaza::today_yymmdd();
            let dismissed = config::dismissed_ads(&root);
            // Plaza placements are never dismissible — that rule lives in the
            // parser, so an empty `dismissed` list here would be equivalent. Pass
            // it anyway so the two placements go through one code path.
            let feed = plaza::visible_items(
                &items,
                plaza::PLACEMENT_PLAZA,
                update::APP_VERSION,
                &today,
                &dismissed,
            );
            let banner = plaza::pick_models_banner(&items, update::APP_VERSION, &today, &dismissed);
            // Newest dated row decides the tab dot. Undated rows carry no "new"
            // signal — otherwise an evergreen sponsor slot would keep the dot lit
            // forever, which is exactly the old hardcoded behaviour.
            let newest = feed
                .iter()
                .map(|it| it.date.as_str())
                .filter(|d| !d.is_empty())
                .max()
                .unwrap_or("")
                .to_string();
            let unread = !newest.is_empty() && newest > config::plaza_seen(&root);
            Ok(json!({
                "items": feed,
                "banner": banner,
                "changelog": changelog,
                "errors": errors,
                "app_version": update::APP_VERSION,
                "newest": newest,
                "unread": unread,
            }))
        })
        .await
        .map_err(|e| e.to_string())?
    }
    .await;
    result.map_err(|error| diagnostics::CommandError::new("plaza_fetch", error))
}

/// The user opened the plaza — clear the tab dot up to `newest`.
#[tauri::command]
fn plaza_mark_seen(
    state: State<'_, Mutex<AppState>>,
    newest: String,
) -> Result<(), diagnostics::CommandError> {
    let result: Result<(), String> = (|| config::set_plaza_seen(&root_clone(&state)?, &newest))();
    result.map_err(|error| diagnostics::CommandError::new("plaza_mark_seen", error))
}

/// Remember a dismissed models-page banner so it stays gone across restarts.
#[tauri::command]
fn plaza_dismiss(
    state: State<'_, Mutex<AppState>>,
    id: String,
) -> Result<(), diagnostics::CommandError> {
    let result: Result<(), String> = (|| config::dismiss_ad(&root_clone(&state)?, &id))();
    result.map_err(|error| diagnostics::CommandError::new("plaza_dismiss", error))
}

/// Open a link in the user's own browser. Restricted to http/https so a feed
/// can never hand us a `file://` or a shell scheme to launch.
#[tauri::command]
fn open_external(app: AppHandle, url: String) -> Result<(), diagnostics::CommandError> {
    let result: Result<(), String> = (|| {
        let ok = url.starts_with("https://") || url.starts_with("http://");
        if !ok {
            return Err(crate::i18n::t("s.88d3b1cad9"));
        }
        use tauri_plugin_opener::OpenerExt;
        app.opener()
            .open_url(url, None::<&str>)
            .map_err(|e| e.to_string())
    })();
    result.map_err(|error| diagnostics::CommandError::new("open_external", error))
}

/// 「其他」page → 打开原版推理界面（inference_webui.py）。
#[tauri::command]
async fn legacy_open_panel(
    state: State<'_, Mutex<AppState>>,
) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = async {
        let root = root_clone(&state)?;
        tauri::async_runtime::spawn_blocking(move || legacy::open_infer_webui(&root))
            .await
            .map_err(|e| e.to_string())?
    }
    .await;
    result.map_err(|error| diagnostics::CommandError::new("legacy_open_panel", error))
}

/// 「其他」page → 打开原版 WebUI（webui.py）。
#[tauri::command]
async fn legacy_open_webui(
    state: State<'_, Mutex<AppState>>,
) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = async {
        let root = root_clone(&state)?;
        tauri::async_runtime::spawn_blocking(move || legacy::open_webui(&root))
            .await
            .map_err(|e| e.to_string())?
    }
    .await;
    result.map_err(|error| diagnostics::CommandError::new("legacy_open_webui", error))
}

/// Path of the shell log, for the 「其他」page's "打开日志" action.
#[tauri::command]
fn log_path() -> Option<String> {
    logging::path().map(|p| p.to_string_lossy().into_owned())
}

#[tauri::command]
fn product_root(state: State<'_, Mutex<AppState>>) -> Result<String, diagnostics::CommandError> {
    let result: Result<String, String> =
        (|| Ok(root_clone(&state)?.to_string_lossy().into_owned()))();
    result.map_err(|error| diagnostics::CommandError::new("product_root", error))
}

/// 界面顶上那点状态。
///
/// 以前这里回的是实时 worker 的整份 status.json（麦克风电平、往返延迟、
/// 声卡列表、pid……）。那份东西是 RVC 实时链路的，这个产品没有实时链路，
/// 字段永远是空的或者假的。现在只回三件真事：运行时装好了没、有没有活在跑、
/// 引擎资源齐不齐。
#[tauri::command]
fn engine_status(state: State<'_, Mutex<AppState>>) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = (|| {
        let root = root_clone(&state)?;
        let busy = synth::is_busy() || train::busy() || separate::busy();
        // worker 的 ready 报的是 "cuda:0" / "mps" / "cpu"；界面分节只要家族名。
        let device = synth::last_device();
        let backend = device.split(':').next().unwrap_or("");
        Ok(json!({
            "runtime_ready": paths::runtime_ready(&root),
            "state": if busy { "busy" } else { "idle" },
            "compute_backend": backend,
        }))
    })();
    result.map_err(|error| diagnostics::CommandError::new("engine_status", error))
}

#[tauri::command]
fn separate_status(state: State<'_, Mutex<AppState>>) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = (|| Ok(separate::status(&root_clone(&state)?)))();
    result.map_err(|error| diagnostics::CommandError::new("separate_status", error))
}

/// 选音频文件 / 选输出目录。原生对话框要主线程，所以留在同步命令里 ——
/// 它本来就只阻塞到用户点完为止。
///
/// 挂在主窗口上（`shell_extras::dialog`）：不挂的话它是个无归属的顶层窗口，
/// 而事件循环这会儿被堵着，用户点主窗口关闭没反应、也弹不出任何提示解释原因
/// （提示要渲染，渲染线程正被这个对话框占着）。挂上之后 Windows 自己会用
/// 「标题栏变灰 + 点父窗口时对话框闪动」把这件事讲明白。
#[tauri::command]
fn separate_pick(
    window: tauri::WebviewWindow,
    dir: bool,
    input_folder: Option<bool>,
) -> Option<String> {
    let d = shell_extras::dialog_on(Some(&window));
    let folder = dir || input_folder.unwrap_or(false);
    let picked = if folder {
        d.set_title(crate::i18n::t("s.cb12ce77e7")).pick_folder()
    } else {
        d.add_filter(
            crate::i18n::t("s.461189f186"),
            &["wav", "mp3", "flac", "m4a", "ogg", "wma", "aac"],
        )
        .set_title(crate::i18n::t("s.7ba52d2bf3"))
        .pick_file()
    }
    .map(|p| p.to_string_lossy().into_owned());
    if let Some(ref p) = picked {
        asset_scope::grant_picked(window.app_handle(), p, folder);
    }
    picked
}

#[tauri::command]
async fn separate_start(
    app: AppHandle,
    state: State<'_, Mutex<AppState>>,
    input: String,
    output: String,
    model: String,
    format: Option<String>,
    aggression: Option<u32>,
) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = async {
        let root = root_clone(&state)?;
        let format = format.unwrap_or_else(|| "wav".into());
        let aggression = aggression.unwrap_or(10).min(20);
        // 一次分离是几十秒到几分钟，绝不能占着 IPC 线程 —— 那就是窗口全程卡死。
        tauri::async_runtime::spawn_blocking(move || {
            separate::run(&app, &root, &input, &output, &model, &format, aggression)
        })
        .await
        .map_err(|e| e.to_string())?
    }
    .await;
    result.map_err(|error| diagnostics::CommandError::new("separate_start", error))
}

#[tauri::command]
fn separate_cancel() {
    separate::cancel();
}

#[tauri::command]
fn separate_reveal(path: String) -> Result<(), diagnostics::CommandError> {
    let result: Result<(), String> = (|| {
        let p = std::path::PathBuf::from(path.trim());
        if p.is_file() {
            return crate::shell_extras::reveal(&p);
        }
        if p.is_dir() {
            return crate::shell_extras::reveal(&p.join("x"));
        }
        Ok(())
    })();
    result.map_err(|error| diagnostics::CommandError::new("separate_reveal", error))
}

// --- 工具窗口的回转入口 -----------------------------------------------------

/// 工具窗口点「下载模型」：把主窗口叫到前面并跳到广场的下载区。
#[tauri::command]
fn tools_open_downloads(
    app: AppHandle,
    reason: Option<String>,
    filter: Option<String>,
) -> Result<(), diagnostics::CommandError> {
    let result: Result<(), String> = tool_window::focus_main_downloads(
        &app,
        reason.as_deref().unwrap_or(""),
        filter.as_deref().unwrap_or(""),
    );
    result.map_err(|error| diagnostics::CommandError::new("tools_open_downloads", error))
}

/// 工具窗口点「查看说明」：主窗口跳到说明页对应段。
#[tauri::command]
fn tools_open_help(
    app: AppHandle,
    section: Option<String>,
) -> Result<(), diagnostics::CommandError> {
    let result: Result<(), String> =
        tool_window::focus_main_help(&app, section.as_deref().unwrap_or("train"));
    result.map_err(|error| diagnostics::CommandError::new("tools_open_help", error))
}

#[tauri::command]
fn tools_open_train(app: AppHandle, path: String) -> Result<(), diagnostics::CommandError> {
    let result: Result<(), String> = tool_window::focus_main_train(&app, &path);
    result.map_err(|error| diagnostics::CommandError::new("tools_open_train", error))
}

// --- 合成台（GPT-SoVITS 的核心功能）------------------------------------------

#[tauri::command]
async fn synth_characters(
    window: tauri::WebviewWindow,
    state: State<'_, Mutex<AppState>>,
) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = async {
        let root = root_clone(&state)?;
        let value = tauri::async_runtime::spawn_blocking(move || synth::list_characters(&root))
            .await
            .map_err(|e| e.to_string())?;
        asset_scope::grant_row_dirs(window.app_handle(), &value);
        Ok(value)
    }
    .await;
    result.map_err(|error| diagnostics::CommandError::new("synth_characters", error))
}

#[tauri::command]
#[allow(clippy::too_many_arguments)] // Preserve the existing desktop command contract.
async fn synth_start(
    app: AppHandle,
    state: State<'_, Mutex<AppState>>,
    role_id: String,
    role_dir: String,
    version: Option<String>,
    text: String,
    ref_wav: String,
    ref_text: String,
    ref_lang: Option<String>,
    params: Option<Value>,
    streaming: Option<bool>,
    opts: Option<Value>,
) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = async {
        let root = root_clone(&state)?;
        let role_dir = PathBuf::from(role_dir.trim());
        tauri::async_runtime::spawn_blocking(move || {
            synth::synthesize(
                &app,
                &root,
                role_id.trim(),
                &role_dir,
                version.as_deref().unwrap_or("v2ProPlus"),
                text.trim(),
                ref_wav.trim(),
                ref_text.trim(),
                ref_lang.as_deref().unwrap_or("zh"),
                params.as_ref().unwrap_or(&json!({})),
                streaming.unwrap_or(true),
                opts.as_ref().unwrap_or(&json!({})),
            )
        })
        .await
        .map_err(|e| e.to_string())?
    }
    .await;
    result.map_err(|error| diagnostics::CommandError::new("synth_start", error))
}

#[tauri::command]
fn synth_cancel() {
    synth::cancel();
}

#[tauri::command]
fn synth_reveal_output(state: State<'_, Mutex<AppState>>) -> Result<(), diagnostics::CommandError> {
    let result: Result<(), String> = (|| {
        let root = root_clone(&state)?;
        let dir = synth::out_dir(&root);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        crate::shell_extras::reveal(&dir.join("x"))
    })();
    result.map_err(|error| diagnostics::CommandError::new("synth_reveal_output", error))
}

/// 首页「最近合成」：输出目录里最新的几条产物。
#[tauri::command]
async fn synth_recent(
    state: State<'_, Mutex<AppState>>,
    limit: Option<usize>,
) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = async {
        let root = root_clone(&state)?;
        let limit = limit.unwrap_or(8).min(500);
        tauri::async_runtime::spawn_blocking(move || synth::recent_outputs(&root, limit))
            .await
            .map_err(|e| e.to_string())
    }
    .await;
    result.map_err(|error| diagnostics::CommandError::new("synth_recent", error))
}

/// 合成页右栏：改名。
#[tauri::command]
fn synth_rename(
    state: State<'_, Mutex<AppState>>,
    path: String,
    name: String,
) -> Result<String, diagnostics::CommandError> {
    let result: Result<String, String> = (|| {
        let root = root_clone(&state)?;
        synth::rename_output(&root, &path, &name)
    })();
    result.map_err(|error| diagnostics::CommandError::new("synth_rename", error))
}

/// 合成页右栏：删除（移入回收站）。
#[tauri::command]
fn synth_delete(
    state: State<'_, Mutex<AppState>>,
    path: String,
) -> Result<(), diagnostics::CommandError> {
    let result: Result<(), String> = (|| {
        let root = root_clone(&state)?;
        synth::delete_output(&root, &path)
    })();
    result.map_err(|error| diagnostics::CommandError::new("synth_delete", error))
}

/// 最近合成条目的「在文件夹中显示」。
#[tauri::command]
fn synth_reveal_file(path: String) -> Result<(), diagnostics::CommandError> {
    let result: Result<(), String> = (|| {
        let p = std::path::PathBuf::from(path.trim());
        if p.is_file() {
            return crate::shell_extras::reveal(&p);
        }
        Ok(())
    })();
    result.map_err(|error| diagnostics::CommandError::new("synth_reveal_file", error))
}

// --- .list 标注管理 --------------------------------------------------------
//
// 标注是这个软件里最贵的东西：一句一句校出来的。所以读、写、选三条命令
// 各自独立，写那条自己做备份和原子替换（见 annot.rs）。

#[tauri::command]
fn annot_pick(window: tauri::WebviewWindow) -> Option<String> {
    annot::pick(Some(&window))
}

#[tauri::command]
fn annot_pick_source(window: tauri::WebviewWindow) -> Option<String> {
    annot::pick_audio_dir(Some(&window))
}

#[tauri::command]
async fn annot_generate(
    window: tauri::WebviewWindow,
    state: State<'_, Mutex<AppState>>,
    source: String,
    speaker: Option<String>,
    lang: Option<String>,
) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = async {
        let root = root_clone(&state)?;
        tauri::async_runtime::spawn_blocking(move || {
            annot::generate(
                &root,
                std::path::Path::new(&source),
                speaker.as_deref(),
                lang.as_deref(),
                &window,
            )
        })
        .await
        .map_err(|e| e.to_string())?
    }
    .await;
    result.map_err(|error| diagnostics::CommandError::new("annot_generate", error))
}

#[tauri::command]
fn annot_generate_cancel() {
    annot::cancel_generate();
}

#[tauri::command]
async fn annot_load(
    window: tauri::WebviewWindow,
    path: String,
) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = async {
        let value = tauri::async_runtime::spawn_blocking(move || annot::load(&path))
            .await
            .map_err(|e| e.to_string())??;
        asset_scope::grant_row_dirs(window.app_handle(), &value);
        Ok(value)
    }
    .await;
    result.map_err(|error| diagnostics::CommandError::new("annot_load", error))
}

/// 选一个音频目录，在里面按文件名找回标注里缺失的音频。取消选择时返回 None。
#[tauri::command]
async fn annot_relocate(
    window: tauri::WebviewWindow,
    path: String,
    rows: Vec<annot::Row>,
) -> Result<Option<Value>, diagnostics::CommandError> {
    let result: Result<Option<Value>, String> = async {
        let Some(dir) = annot::pick_audio_dir(Some(&window)) else {
            return Ok(None);
        };
        let value =
            tauri::async_runtime::spawn_blocking(move || annot::relocate_in(&path, rows, &dir))
                .await
                .map_err(|e| e.to_string())??;
        asset_scope::grant_row_dirs(window.app_handle(), &value);
        Ok(Some(value))
    }
    .await;
    result.map_err(|error| diagnostics::CommandError::new("annot_relocate", error))
}

#[tauri::command]
async fn annot_save(
    path: String,
    rows: Vec<annot::Row>,
) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = async {
        tauri::async_runtime::spawn_blocking(move || annot::save(&path, &rows))
            .await
            .map_err(|e| e.to_string())?
    }
    .await;
    result.map_err(|error| diagnostics::CommandError::new("annot_save", error))
}

/// 「模型」页 → 导入角色包（`<id>_voice.zip`）。
///
/// 对话框留在同步那一侧（原生对话框要主线程），解压落盘搬到后台 ——
/// 一个带完整数据集的角色包可能上 GB，在 IPC 线程上做会把窗口冻住。
#[tauri::command]
async fn role_import_pack(
    window: tauri::WebviewWindow,
    state: State<'_, Mutex<AppState>>,
    path: Option<String>,
) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = async {
        let root = root_clone(&state)?;
        let zip = match path.filter(|p| !p.trim().is_empty()) {
            Some(p) => std::path::PathBuf::from(p),
            None => characters::pick_pack(Some(&window))
                .into_iter()
                .next()
                .ok_or_else(|| crate::i18n::t("s.rolePackCancelled"))?,
        };
        tauri::async_runtime::spawn_blocking(move || characters::install_zip(&root, &zip))
            .await
            .map_err(|e| e.to_string())?
    }
    .await;
    result.map_err(|error| diagnostics::CommandError::new("role_import_pack", error))
}

#[tauri::command]
fn role_assets_get(
    state: State<'_, Mutex<AppState>>,
    id: String,
) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = (|| role_assets::details(&root_clone(&state)?, &id))();
    result.map_err(|error| diagnostics::CommandError::new("role_assets_get", error))
}

#[tauri::command]
async fn model_versions_list(
    state: State<'_, Mutex<AppState>>,
    target: String,
) -> Result<model_versions::ModelVersions, diagnostics::CommandError> {
    let result: Result<model_versions::ModelVersions, String> = async {
        let root = root_clone(&state)?;
        tauri::async_runtime::spawn_blocking(move || model_versions::list(&root, &target))
            .await
            .map_err(|e| e.to_string())?
    }
    .await;
    result.map_err(|error| diagnostics::CommandError::new("model_versions_list", error))
}

#[tauri::command]
async fn model_version_apply(
    app: tauri::AppHandle,
    state: State<'_, Mutex<AppState>>,
    target: String,
    kind: String,
    file: String,
) -> Result<model_versions::ModelVersions, diagnostics::CommandError> {
    let result: Result<model_versions::ModelVersions, String> = async {
        let root = root_clone(&state)?;
        let result = tauri::async_runtime::spawn_blocking(move || {
            model_versions::apply(&root, &target, &kind, &file)
        })
        .await
        .map_err(|e| e.to_string())??;
        let _ = app.emit("roles-changed", ());
        Ok(result)
    }
    .await;
    result.map_err(|error| diagnostics::CommandError::new("model_version_apply", error))
}

#[tauri::command]
async fn role_weight_replace(
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
    state: State<'_, Mutex<AppState>>,
    id: String,
    kind: String,
    src: Option<String>,
    version: Option<String>,
) -> Result<Option<Value>, diagnostics::CommandError> {
    let result: Result<Option<Value>, String> = async {
        let root = root_clone(&state)?;
        let ext = role_assets::weight_extension(&kind)?;
        let source = match src.filter(|p| !p.trim().is_empty()) {
            Some(p) => PathBuf::from(p),
            None => match crate::shell_extras::dialog_on(Some(&window))
                .set_title(crate::i18n::t("s.roleWeightPickTitle"))
                .add_filter(&kind, &[ext])
                .pick_file()
            {
                Some(p) => p,
                None => return Ok(None),
            },
        };
        let result = tauri::async_runtime::spawn_blocking(move || {
            role_assets::replace_weight(&root, &id, &kind, &source, version.as_deref())
        })
        .await
        .map_err(|e| e.to_string())??;
        let _ = app.emit("roles-changed", ());
        Ok(Some(result))
    }
    .await;
    result.map_err(|error| diagnostics::CommandError::new("role_weight_replace", error))
}

/// 「导入模型」对话框里的选文件：gpt、sovits 或 reference（参考音频或 .list）。取消返回 null。
#[tauri::command]
fn role_import_pick(window: tauri::WebviewWindow, kind: String) -> Option<String> {
    let dialog = crate::shell_extras::dialog_on(Some(&window));
    let dialog = match kind.as_str() {
        "gpt" => dialog
            .set_title(crate::i18n::t("s.roleImportPickGpt"))
            .add_filter("GPT", &["ckpt"]),
        "sovits" => dialog
            .set_title(crate::i18n::t("s.roleImportPickSovits"))
            .add_filter("SoVITS", &["pth"]),
        _ => {
            let mut exts = role_assets::REFERENCE_AUDIO.to_vec();
            exts.push("list");
            dialog
                .set_title(crate::i18n::t("s.roleImportPickReference"))
                .add_filter(crate::i18n::t("s.roleImportReference"), &exts)
        }
    };
    dialog.pick_file().map(|p| p.to_string_lossy().into_owned())
}

/// 「模型」页 → 导入模型。直接用原版 GPT-SoVITS 训练出的权重建角色，不需要角色包。
#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn role_import_weights(
    app: tauri::AppHandle,
    state: State<'_, Mutex<AppState>>,
    name: String,
    gpt: String,
    sovits: String,
    reference: String,
    text: Option<String>,
    lang: Option<String>,
) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = async {
        let root = root_clone(&state)?;
        let result = tauri::async_runtime::spawn_blocking(move || {
            role_assets::import_weights(
                &root,
                &name,
                std::path::Path::new(&gpt),
                std::path::Path::new(&sovits),
                std::path::Path::new(&reference),
                text.as_deref().unwrap_or_default(),
                lang.as_deref().unwrap_or_default(),
            )
        })
        .await
        .map_err(|e| e.to_string())??;
        let _ = app.emit("roles-changed", ());
        Ok(result)
    }
    .await;
    result.map_err(|error| diagnostics::CommandError::new("role_import_weights", error))
}

#[tauri::command]
async fn role_list_associate(
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
    state: State<'_, Mutex<AppState>>,
    id: String,
    src: Option<String>,
) -> Result<Option<Value>, diagnostics::CommandError> {
    let result: Result<Option<Value>, String> = async {
        let root = root_clone(&state)?;
        let source = match src.filter(|p| !p.trim().is_empty()) {
            Some(p) => PathBuf::from(p),
            None => match crate::shell_extras::dialog_on(Some(&window))
                .set_title(crate::i18n::t("s.roleListPickTitle"))
                .add_filter(".list", &["list"])
                .pick_file()
            {
                Some(p) => p,
                None => return Ok(None),
            },
        };
        let result = tauri::async_runtime::spawn_blocking(move || {
            role_assets::associate(&root, &id, &source)
        })
        .await
        .map_err(|e| e.to_string())??;
        let _ = app.emit("roles-changed", ());
        Ok(Some(result))
    }
    .await;
    result.map_err(|error| diagnostics::CommandError::new("role_list_associate", error))
}

#[tauri::command]
async fn role_list_unlink(
    app: tauri::AppHandle,
    state: State<'_, Mutex<AppState>>,
    id: String,
    index: usize,
    file: Option<String>,
) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = async {
        let root = root_clone(&state)?;
        let result = tauri::async_runtime::spawn_blocking(move || {
            role_assets::unlink(&root, &id, index, file.as_deref())
        })
        .await
        .map_err(|e| e.to_string())??;
        let _ = app.emit("roles-changed", ());
        Ok(result)
    }
    .await;
    result.map_err(|error| diagnostics::CommandError::new("role_list_unlink", error))
}

#[tauri::command]
fn role_update(
    state: State<'_, Mutex<AppState>>,
    id: String,
    name: String,
    author: String,
) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> =
        (|| characters::update_meta(&root_clone(&state)?, &id, &name, &author))();
    result.map_err(|error| diagnostics::CommandError::new("role_update", error))
}

#[tauri::command]
fn role_delete(
    state: State<'_, Mutex<AppState>>,
    id: String,
) -> Result<(), diagnostics::CommandError> {
    let result: Result<(), String> = (|| characters::delete(&root_clone(&state)?, &id))();
    result.map_err(|error| diagnostics::CommandError::new("role_delete", error))
}

/// 换封面。不给路径时弹选图对话框；取消返回 null。
#[tauri::command]
async fn role_set_cover(
    window: tauri::WebviewWindow,
    state: State<'_, Mutex<AppState>>,
    id: String,
    path: Option<String>,
) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = async {
        let root = root_clone(&state)?;
        let src = match path.filter(|p| !p.trim().is_empty()) {
            Some(p) => std::path::PathBuf::from(p),
            None => match characters::pick_cover(Some(&window)) {
                Some(p) => p,
                None => return Ok(Value::Null),
            },
        };
        characters::set_cover(&root, &id, &src)
    }
    .await;
    result.map_err(|error| diagnostics::CommandError::new("role_set_cover", error))
}

#[tauri::command]
async fn role_cover_data_url(src: String) -> Result<String, diagnostics::CommandError> {
    let result: Result<String, String> = async {
        tauri::async_runtime::spawn_blocking(move || characters::cover_data_url(&src))
            .await
            .map_err(|e| e.to_string())?
    }
    .await;
    result.map_err(|error| diagnostics::CommandError::new("role_cover_data_url", error))
}

#[tauri::command]
async fn role_cover_pick(
    window: tauri::WebviewWindow,
) -> Result<Option<String>, diagnostics::CommandError> {
    let result: Result<Option<String>, String> = async {
        let Some(path) = characters::pick_cover(Some(&window)) else {
            return Ok(None);
        };
        role_cover_data_url(path.to_string_lossy().into_owned())
            .await
            .map(Some)
            .map_err(|error| diagnostics::encode(&error.diagnostic))
    }
    .await;
    result.map_err(|error| diagnostics::CommandError::new("role_cover_pick", error))
}

#[tauri::command]
async fn role_cover_save(
    state: State<'_, Mutex<AppState>>,
    id: String,
    data_url: String,
) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = async {
        let root = root_clone(&state)?;
        tauri::async_runtime::spawn_blocking(move || characters::save_cover(&root, &id, &data_url))
            .await
            .map_err(|e| e.to_string())?
    }
    .await;
    result.map_err(|error| diagnostics::CommandError::new("role_cover_save", error))
}

#[tauri::command]
fn role_cover_reset(
    state: State<'_, Mutex<AppState>>,
    id: String,
) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = (|| characters::reset_cover(&root_clone(&state)?, &id))();
    result.map_err(|error| diagnostics::CommandError::new("role_cover_reset", error))
}

/// 导出角色包。弹保存对话框；取消返回 null。打包可能要几秒，放到后台线程。
#[tauri::command]
async fn role_export(
    window: tauri::WebviewWindow,
    state: State<'_, Mutex<AppState>>,
    id: String,
) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = async {
        let root = root_clone(&state)?;
        let Some(dest) = characters::pick_export(Some(&window), &id) else {
            return Ok(Value::Null);
        };
        tauri::async_runtime::spawn_blocking(move || characters::export_zip(&root, &id, &dest))
            .await
            .map_err(|e| e.to_string())?
    }
    .await;
    result.map_err(|error| diagnostics::CommandError::new("role_export", error))
}

#[tauri::command]
fn annot_reveal(path: String) -> Result<(), diagnostics::CommandError> {
    let result: Result<(), String> = shell_extras::reveal_path(&path);
    result.map_err(|error| diagnostics::CommandError::new("annot_reveal", error))
}

// --- 附加资源（分离模型 / 训练底模）-----------------------------------------

#[tauri::command]
async fn extra_list(state: State<'_, Mutex<AppState>>) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = async {
        let root = root_clone(&state)?;
        // 要拉线上清单，可能等十几秒。同步命令会把 IPC 线程堵死。
        tauri::async_runtime::spawn_blocking(move || extra_assets::list(&root))
            .await
            .map_err(|e| e.to_string())
    }
    .await;
    result.map_err(|error| diagnostics::CommandError::new("extra_list", error))
}

#[tauri::command]
async fn extra_download(
    app: AppHandle,
    state: State<'_, Mutex<AppState>>,
    key: String,
) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = async {
        let root = root_clone(&state)?;
        tauri::async_runtime::spawn_blocking(move || extra_assets::download(&app, &root, &key))
            .await
            .map_err(|e| e.to_string())?
    }
    .await;
    result.map_err(|error| diagnostics::CommandError::new("extra_download", error))
}

#[tauri::command]
fn extra_cancel(key: Option<String>) {
    extra_assets::cancel(key.as_deref());
}

/// 卸载一条已下载的附加资源，把磁盘还给用户。
///
/// 先看有没有人正在用：分离在跑就别删分离模型，训练在跑就别删底模。
/// Windows 上占用中的文件根本删不掉（报一句看不懂的 os error 32），
/// Linux 上删得掉、但任务会在某个中途步骤炸 —— 两种都不如当场拦下来。
#[tauri::command]
async fn extra_remove(
    state: State<'_, Mutex<AppState>>,
    key: String,
) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = async {
        let root = root_clone(&state)?;
        // 哪一类归哪个任务管，由清单里的 group 说了算，所以判断放在 extra_assets
        // 里做 —— 这里只负责把「谁正在跑」这两件事实递进去。
        let (sep, train) = (separate::busy(), train::busy());
        tauri::async_runtime::spawn_blocking(move || extra_assets::remove(&root, &key, sep, train))
            .await
            .map_err(|e| e.to_string())?
    }
    .await;
    result.map_err(|error| diagnostics::CommandError::new("extra_remove", error))
}

// --- 训练 -------------------------------------------------------------------

#[tauri::command]
fn train_status(state: State<'_, Mutex<AppState>>) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = (|| Ok(train::status(&root_clone(&state)?)))();
    result.map_err(|error| diagnostics::CommandError::new("train_status", error))
}

/// 选择标注文件。原生对话框要主线程。
#[tauri::command]
fn train_pick_dataset(window: tauri::WebviewWindow) -> Option<String> {
    let picked = crate::shell_extras::dialog_on(Some(&window))
        .set_title(crate::i18n::t("s.annot.pickTitle"))
        .add_filter(crate::i18n::t("s.annot.pickFilter"), &["list"])
        .pick_file()
        .map(|p| p.to_string_lossy().into_owned());
    if let Some(dir) = picked
        .as_ref()
        .and_then(|p| std::path::Path::new(p).parent())
    {
        asset_scope::grant_dir(window.app_handle(), dir);
    }
    picked
}

/// 选择训练权重的中转目录。原生对话框要主线程。
#[tauri::command]
fn train_pick_output_dir(window: tauri::WebviewWindow) -> Option<String> {
    let picked = crate::shell_extras::dialog_on(Some(&window))
        .set_title(crate::i18n::t("s.trainOutPick"))
        .pick_folder()
        .map(|p| p.to_string_lossy().into_owned());
    // 允许现有工具访问用户明确选择的训练目录。
    if let Some(ref p) = picked {
        asset_scope::grant_dir(window.app_handle(), std::path::Path::new(p));
    }
    picked
}

/// 上次选择的训练权重目录。空值使用实验目录下的 `weights`。
#[tauri::command]
fn train_output_dir(
    state: State<'_, Mutex<AppState>>,
) -> Result<String, diagnostics::CommandError> {
    let result: Result<String, String> = (|| Ok(config::train_output_dir(&root_clone(&state)?)))();
    result.map_err(|error| diagnostics::CommandError::new("train_output_dir", error))
}

#[tauri::command]
async fn train_start(
    app: AppHandle,
    state: State<'_, Mutex<AppState>>,
    req: train::TrainReq,
) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = async {
        let root = root_clone(&state)?;
        // 训练动辄几小时。放 IPC 线程上等于窗口从此不动。
        tauri::async_runtime::spawn_blocking(move || train::run(&app, &root, req))
            .await
            .map_err(|e| e.to_string())?
    }
    .await;
    result.map_err(|error| diagnostics::CommandError::new("train_start", error))
}

#[tauri::command]
async fn train_queue_list(
    state: State<'_, Mutex<AppState>>,
) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = async {
        let root = root_clone(&state)?;
        tauri::async_runtime::spawn_blocking(move || train_queue::list(&root))
            .await
            .map_err(|e| e.to_string())?
    }
    .await;
    result.map_err(|error| diagnostics::CommandError::new("train_queue_list", error))
}

#[tauri::command]
async fn train_queue_add(
    app: AppHandle,
    state: State<'_, Mutex<AppState>>,
    req: train::TrainReq,
) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = async {
        let root = root_clone(&state)?;
        tauri::async_runtime::spawn_blocking(move || train_queue::enqueue(app, root, req))
            .await
            .map_err(|e| e.to_string())?
    }
    .await;
    result.map_err(|error| diagnostics::CommandError::new("train_queue_add", error))
}

#[tauri::command]
async fn train_queue_action(
    app: AppHandle,
    state: State<'_, Mutex<AppState>>,
    id: String,
    action: String,
) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = async {
        let root = root_clone(&state)?;
        tauri::async_runtime::spawn_blocking(move || train_queue::action(app, root, id, action))
            .await
            .map_err(|e| e.to_string())?
    }
    .await;
    result.map_err(|error| diagnostics::CommandError::new("train_queue_action", error))
}

#[tauri::command]
fn train_cancel() {
    train::cancel();
}

#[tauri::command]
async fn engine_force_kill(
    state: State<'_, Mutex<AppState>>,
) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = async {
        let root = root_clone(&state)?;
        tauri::async_runtime::spawn_blocking(move || {
            // 先把合成收掉。
            //
            // 走正常的取消路径而不是直接杀：合成那边收到取消会自己收尾，
            // 输出文件不会写到一半。收不掉才让后面的强杀兜底。
            //
            // 界面在按之前会问一句（App.tsx 的 killAsk），不闷声吃掉长任务。
            synth::cancel();
            synth::shutdown();
            worker::kill_runtime_pythons(&root, true);
            // 这里以前会 resync「当前音色」的路径（RVC 在配置里存的是一个
            // .pth 的绝对路径，强杀时可能写到一半）。这个产品存的是角色 id
            // （`synth_role`），一个短字符串，不存在写到一半的半截路径。
            Ok(json!({"ok": true, "state": "idle"}))
        })
        .await
        .map_err(|e| e.to_string())?
    }
    .await;
    result.map_err(|error| diagnostics::CommandError::new("engine_force_kill", error))
}

#[tauri::command]
async fn provision_status(
    state: State<'_, Mutex<AppState>>,
) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = async {
        let root = root_clone(&state)?;
        // Async + spawn_blocking because this resolves a runtime spec, which can
        // reach CNB. A sync command runs on the IPC thread, so an unreachable or
        // slow host froze the window on startup for as long as the request took.
        tauri::async_runtime::spawn_blocking(move || {
            let t = std::time::Instant::now();
            let v = provision::provision_status(&root);
            // This is the first thing a fresh install calls and the gate cannot
            // draw without it, so a slow answer looks exactly like a hang. Say so.
            let ms = t.elapsed().as_millis();
            if ms > 1500 {
                logging::shell_log!(crate::i18n::te("s.7fdbc694cb", &(ms.to_string())));
            }
            Ok(v)
        })
        .await
        .map_err(|e| e.to_string())?
    }
    .await;
    result.map_err(|error| diagnostics::CommandError::new("provision_status", error))
}

#[tauri::command]
async fn provision_start(
    app: AppHandle,
    state: State<'_, Mutex<AppState>>,
    variant: String,
    force: Option<bool>,
) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = async {
        let root = root_clone(&state)?;
        let f = force.unwrap_or(false);
        // This downloads and extracts several GB. Run inline it occupied the IPC
        // path for the whole transfer, which meant the 取消 button's own invoke
        // could not be delivered — the user could watch the progress bar but not
        // stop it.
        tauri::async_runtime::spawn_blocking(move || {
            provision::run_provision(app, root, variant, f)
        })
        .await
        .map_err(|e| e.to_string())?
    }
    .await;
    result.map_err(|error| diagnostics::CommandError::new("provision_start", error))
}

#[tauri::command]
fn provision_cancel() -> Result<(), String> {
    provision::cancel_provision();
    Ok(())
}

// ----- Stage 4: voices + store ------------------------------------------------

#[tauri::command]
fn community_links(state: State<'_, Mutex<AppState>>) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = (|| Ok(community_catalog::links(&root_clone(&state)?)))();
    result.map_err(|error| diagnostics::CommandError::new("community_links", error))
}

#[tauri::command]
async fn store_catalog(
    state: State<'_, Mutex<AppState>>,
    prefer_remote: Option<bool>,
) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = async {
        let root = root_clone(&state)?;
        let remote = prefer_remote.unwrap_or(true);
        // Network fetch — never on the IPC thread.
        tauri::async_runtime::spawn_blocking(move || Ok(store::fetch_store_catalog(&root, remote)))
            .await
            .map_err(|e| e.to_string())?
    }
    .await;
    result.map_err(|error| diagnostics::CommandError::new("store_catalog", error))
}

#[tauri::command]
async fn store_install(
    app: AppHandle,
    state: State<'_, Mutex<AppState>>,
    entry: Value,
) -> Result<Value, diagnostics::CommandError> {
    let event_app = app.clone();
    let event_id = entry["id"].clone();
    let result: Result<Value, String> = async {
        let root = root_clone(&state)?;
        // Downloads and unpacks a voice pack. Same reason as provision_start: the
        // per-voice 取消 is its own invoke and has to be able to get through.
        tauri::async_runtime::spawn_blocking(move || store::install_voice_entry(app, root, entry))
            .await
            .map_err(|e| e.to_string())?
    }
    .await;
    result.map_err(|error| {
        let error = diagnostics::CommandError::new("store_install", error);
        let _ = event_app.emit(
            "store-progress",
            json!({
                "voice_id": event_id,
                "phase": "error",
                "message": error.message,
                "diagnostic": error.diagnostic,
            }),
        );
        error
    })
}

#[tauri::command]
fn store_cancel(voice_id: Option<String>) -> Result<(), diagnostics::CommandError> {
    let result: Result<(), String> = {
        // Empty / omitted id cancels everything in flight.
        store::cancel_store_download(voice_id.as_deref().unwrap_or(""));
        Ok(())
    };
    result.map_err(|error| diagnostics::CommandError::new("store_cancel", error))
}

/// 已下载但还没装的第三方音色。商店据此把按钮换成「查看 / 安装」。
#[tauri::command]
fn store_staged(state: State<'_, Mutex<AppState>>) -> Result<Value, diagnostics::CommandError> {
    let result: Result<Value, String> = (|| Ok(store::staged_status(&root_clone(&state)?)))();
    result.map_err(|error| diagnostics::CommandError::new("store_staged", error))
}

/// 在资源管理器里打开暂存目录，用户自己看文件、自己删。
#[tauri::command]
fn store_reveal_staged(
    state: State<'_, Mutex<AppState>>,
    voice_id: String,
) -> Result<(), diagnostics::CommandError> {
    let result: Result<(), String> = (|| store::reveal_staged(&root_clone(&state)?, &voice_id))();
    result.map_err(|error| diagnostics::CommandError::new("store_reveal_staged", error))
}

#[tauri::command]
fn store_discard_staged(
    state: State<'_, Mutex<AppState>>,
    voice_id: String,
) -> Result<(), diagnostics::CommandError> {
    let result: Result<(), String> = (|| store::discard_staged(&root_clone(&state)?, &voice_id))();
    result.map_err(|error| diagnostics::CommandError::new("store_discard_staged", error))
}

#[tauri::command]
async fn store_install_staged(
    app: AppHandle,
    state: State<'_, Mutex<AppState>>,
    entry: Value,
) -> Result<Value, diagnostics::CommandError> {
    let event_app = app.clone();
    let event_id = entry["id"].clone();
    let result: Result<Value, String> = async {
        let root = root_clone(&state)?;
        // 解压几百 MB 的包，同样不能占 IPC 线程。
        tauri::async_runtime::spawn_blocking(move || store::install_staged(app, root, entry))
            .await
            .map_err(|e| e.to_string())?
    }
    .await;
    result.map_err(|error| {
        let error = diagnostics::CommandError::new("store_install_staged", error);
        let _ = event_app.emit(
            "store-progress",
            json!({
                "voice_id": event_id,
                "phase": "error",
                "message": error.message,
                "diagnostic": error.diagnostic,
            }),
        );
        error
    })
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
/// WebView2 的启动参数只能在进程起来、窗口建出来之前给一次，之后改不了。
///
/// 26.8.18：混合显卡笔记本上训练把显存吃满，WebView2 的合成表面申请不到
/// 显存，两个窗口一起变纯黑。图形首选项（gpu_pref）是对症的那一手；这里
/// 是兜底 —— 驱动层面的问题不止显存一种，把合成交回 CPU 就一定能画出来。
///
/// 默认不开：软件合成会让换页和磨砂掉帧，不该让所有人替少数机器买单。
fn apply_webview_compat_flag(root: &std::path::Path) {
    let on = config::read(root)
        .get("ui_compat_render")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    if !on {
        return;
    }
    const VAR: &str = "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS";
    const FLAG: &str = "--disable-gpu-compositing";
    // 用户自己在环境里设过就顺着他的，不覆盖。
    let merged = match std::env::var(VAR) {
        Ok(cur) if cur.contains(FLAG) => cur,
        Ok(cur) if !cur.trim().is_empty() => format!("{cur} {FLAG}"),
        _ => FLAG.to_string(),
    };
    std::env::set_var(VAR, &merged);
    logging::shell_log!("界面兼容渲染：已开启（{merged}）");
}

/// 背景图的字节 → data URL，给界面把它画进 canvas 读像素用。
///
/// 界面只有在直接采样被 canvas 的同源策略挡下来时才会调这条，多数机器上
/// 一次都不会走到。详见 `wallpaper` 模块的说明。
#[tauri::command]
async fn wallpaper_data_url(path: String) -> Result<String, diagnostics::CommandError> {
    let result: Result<String, String> = async {
        tauri::async_runtime::spawn_blocking(move || wallpaper::data_url(&path))
            .await
            .map_err(|e| e.to_string())?
    }
    .await;
    result.map_err(|error| diagnostics::CommandError::new("wallpaper_data_url", error))
}

/// Opens the asset protocol to the folders this app reads media from.
///
/// asset 协议白名单：tauri.conf.json 的静态 scope 为空，全部放行
/// 在这里按运行时解析出的路径来（见 asset_scope.rs）。封面缓存、
/// 音色库、转换输出都住在这两棵树下；壁纸等用户自选路径在选择
/// 命令里单放。
fn grant_saved_paths(app: &AppHandle, root: &Path) {
    asset_scope::grant_dir(app, root);
    asset_scope::grant_dir(app, &paths::user_data(root));
    let cfg = config::read(root);
    if let Some(wp) = cfg.get("wallpaper_path").and_then(|v| v.as_str()) {
        asset_scope::grant_file(app, wp);
    }
    // 上次会话自选的输出目录也要续放行。选择命令里的放行只在当次会话
    // 活着 —— 不补这笔的话，重启后上次合成出来的音频一按播放就静默
    // 404，用户只会看到「播放失败」。
    let output = cfg
        .get(synth::OUT_DIR_KEY)
        .and_then(|v| v.as_str())
        .map(str::trim);
    if let Some(dir) = output.filter(|dir| !dir.is_empty()) {
        asset_scope::grant_dir(app, Path::new(dir));
    }
}

/// Builds the frameless main window. Headless runs keep it hidden on a blank page.
fn create_main_window(app: &mut tauri::App) -> Result<(), tauri::Error> {
    // Window URL 一律走自定义协议，由 exe 旁的 frontend/ 目录供 UI（与 RVC Fabric
    // 一致）。开发版也一样：改完界面 vite build 后拷进 target/debug/frontend，
    // 不依赖 vite dev server 是否开着。
    let headless = local_api::headless();
    let url = if headless {
        tauri::WebviewUrl::External("about:blank".parse().unwrap())
    } else {
        tauri::WebviewUrl::CustomProtocol(local_api::main_url().parse().expect("fabric url"))
    };
    logging::shell_log!("window url: {url:?}");
    let main_window = tauri::WebviewWindowBuilder::new(app, "main", url)
        .title("GPT-SoVITS Fabric")
        .visible(!headless)
        .inner_size(1180.0, 780.0)
        .min_inner_size(880.0, 640.0)
        .resizable(true)
        .decorations(false)
        // 无边框 + shadow=true 在 Windows 上会强制 1px 系统白边（Aero 描边）。
        // 最大化时更明显。投影宁可不要，边必须干净。
        .shadow(false)
        .center()
        .build()?;
    // `.center()` 只认主显示器。多显示器的人主屏未必是他正在看的那
    // 块，窗口连同任务栏按钮一起去了另一块屏，这头看起来就跟没启动
    // 一样。摆到光标所在的屏上。
    if !headless {
        window_watch::place_on_active_monitor(&main_window);
    }
    // 无边框窗口默认是直角的，Win11 上跟系统其他窗口格格不入。
    window_watch::round_corners(&main_window);
    if !headless {
        window_watch::report_and_rescue(&main_window, &crate::i18n::t("s.ad667e5e16"));
    }
    Ok(())
}

/// Runs once the Tauri app exists: permissions, the main window, background services and watchdogs.
fn setup_app(app: &mut tauri::App, root: PathBuf) -> Result<(), Box<dyn std::error::Error>> {
    // Only the owning process may clean temporary engine files.
    let stats = paths::clean_temps(&root);
    paths::log_clean_stats(&crate::i18n::t("s.ebd26da421"), &root, &stats);
    // 原生对话框要认父窗口，先把句柄存下来（见 shell_extras::dialog）。
    shell_extras::remember_app(app.handle());
    grant_saved_paths(app.handle(), &root);
    create_main_window(app)?;
    local_api::start(app.handle(), root.clone()).map_err(std::io::Error::other)?;
    openai_api::start(app.handle(), root.clone());
    lan::init(app.handle(), root.clone());
    store::start_role_cover_migration(app.handle(), root.clone());

    watch_blank_window(app.handle().clone());

    watch_event_loop(app.handle().clone());

    config::persist_perf_caps(&root);

    // 混合显卡笔记本：把界面钉在集显上，独显整张留给推理和训练。
    // 不这么做的话训练一吃满显存，WebView2 拿不到合成表面，整个
    // 窗口会变纯黑 —— 用户看到的就是「打开就卡死」。
    gpu_pref::apply_once();

    // setup 末尾再清一次：中间步骤若又写下临时文件，这里兜底。
    {
        let stats = paths::clean_temps(&root);
        paths::log_clean_stats("setup", &root, &stats);
    }

    shell_extras::install_close_handler(app.handle());
    // Tray always exists: closing to tray is what keeps conversion
    // running while the window is away.
    if let Err(e) = shell_extras::install_tray(app.handle()) {
        logging::shell_log!("tray unavailable: {e}");
    }
    // Restore the saved hotkey preference.
    let want_hotkeys = config::read(&root)
        .get("hotkeys_enabled")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let _ = shell_extras::apply_hotkeys(app.handle(), want_hotkeys);

    let root_bg = root.clone();
    std::thread::spawn(move || {
        if paths::runtime_ready(&root_bg) {
            // 训练 / 分离 / 合成的 python 上次要是被强杀的，这会儿
            // 可能还活着、还攥着显存 —— 界面这边却是「空闲」，
            // 用户再点一次就是两个进程抢同一张卡。开机收一次孤儿。
            //
            // 不再预热常驻 worker：那是实时链路的做法，这个产品的
            // 合成是一次一个进程，起不起得来当场就知道。
            worker::reap_orphan_tool_pythons(&root_bg);
        }
    });
    Ok(())
}

// A blank window is the one failure the user cannot describe and we
// cannot see. If the UI never reports back, say so in the log with
// everything needed to tell "assets missing" from "script threw".
//
// The window state goes in unconditionally, not just on failure:
// "界面已挂载" plus "看不见窗口" is a real combination — the HWND
// exists and WebView2 is painting into it, it is just somewhere the
// user cannot see. Guessing between "no window" and "window off
// screen" from the outside is impossible, so let the window say.
fn watch_blank_window(h: AppHandle) {
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(12));
        if !ui_assets::ui_reported_ready() {
            logging::shell_log!(
                "警告：12 秒内界面没有挂载（白屏）。UI 来源 {} · 已处理 {} 个资源请求 · 404 {} 次",
                ui_assets::source_label(),
                ui_assets::served_count(),
                ui_assets::not_found_count(),
            );
            let _ = h.emit("app://ui-stalled", ());
        }
        if let Some(w) = h.get_webview_window("main") {
            // 只记录，不动窗口 —— 除非界面根本没挂起来。
            //
            // 这条 12 秒后的体检本来是给白屏用的：窗口在、但用户
            // 看不见，救回来。可它以前无条件执行，而救援里含
            // `show()` —— 用户在这 12 秒里点 X 选了「最小化到托盘」，
            // 12 秒一到窗口自己又蹦出来。用户报的「已经最小化的主界面
            // 跳出」就是这个。
            //
            // 界面报到了就说明它活着、看得见，用户把它收哪儿是他的事。
            window_watch::report(&w, &crate::i18n::t("s.6c0434f6f2"));
            if !local_api::headless() && !ui_assets::ui_reported_ready() {
                window_watch::rescue(&w);
            }
        }
    });
}

// "打开就未响应" is the one report that carries no information: the
// window is frozen, so the UI cannot say anything and neither can
// any command it would have called. Ping the event loop from a
// plain thread instead. If these lines are absent from a log that
// ends mid-session, the loop stopped pumping and the cause is on
// the Rust side; if they keep appearing, the shell is alive and the
// webview is what wedged. Either way the next report starts from a
// fact instead of a guess.
fn watch_event_loop(h: AppHandle) {
    std::thread::spawn(move || {
        let mut stalled = false;
        loop {
            std::thread::sleep(std::time::Duration::from_secs(15));
            let (tx, rx) = std::sync::mpsc::channel();
            if h.run_on_main_thread(move || {
                let _ = tx.send(());
            })
            .is_err()
            {
                return; // app is shutting down
            }
            let ok = rx.recv_timeout(std::time::Duration::from_secs(10)).is_ok();
            if !ok && !stalled {
                logging::shell_log!(crate::i18n::t("s.03b08ed8b0"));
                stalled = true;
            } else if ok && stalled {
                logging::shell_log!(crate::i18n::t("s.4df93f64ef"));
                stalled = false;
            }
        }
    });
}

pub fn run() {
    if std::env::args().any(|arg| arg == "--diagnose-stdin") {
        if let Err(error) = diagnostics::run_stdin() {
            eprintln!("{error}");
            std::process::exit(1);
        }
        return;
    }
    let mut args = std::env::args();
    while let Some(arg) = args.next() {
        if arg == "--product-root" {
            if let Some(path) = args.next() {
                std::env::set_var("TM_VOICE_ROOT", path);
            }
        }
    }
    // Manifest exports also use the saved language before a webview is started.
    let root = paths::product_root();
    i18n::init_from_config(&root);
    if std::env::args().any(|arg| arg == "--print-api-manifest") {
        println!(
            "{}",
            serde_json::to_string_pretty(&local_api::manifest()).expect("manifest")
        );
        return;
    }
    if std::env::args().any(|arg| arg == "--register-api") {
        let record = trm_app_protocol::discovery::Installation::new(
            local_api::manifest(),
            std::env::current_exe().expect("executable"),
            std::env::var("TM_VOICE_ROOT")
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|_| paths::product_root()),
            ui_assets::external_dir(),
        );
        record.register().expect("register installation");
        return;
    }
    let mut context = tauri::generate_context!();
    let identity = trm_app_protocol::discovery::Installation::new(
        local_api::manifest(),
        std::env::current_exe().expect("executable"),
        paths::product_root(),
        None,
    );
    context.config_mut().identifier =
        format!("{}.{}", context.config().identifier, identity.install_id);
    // Before anything else: a release build has no console, so without this the
    // rest of these lines would go nowhere.
    logging::init(&root);
    // pid 在横幅里，是因为 shell.log 是跨启动追加的：报告「进程还在但看不见
    // 窗口」时，得先能确认手上这段日志和任务管理器里那个进程是同一次运行。
    logging::shell_log!(
        "=== GPT-SoVITS Fabric {} 启动（pid {}）===",
        update::APP_VERSION,
        std::process::id()
    );
    logging::shell_log!("product root: {}", root.display());
    logging::shell_log!("runtime_ready={}", paths::runtime_ready(&root));
    logging::shell_log!(
        "exe: {}",
        std::env::current_exe()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|e| format!("<unknown: {e}>"))
    );
    logging::shell_log!("UI source: {}", ui_assets::source_label());

    // 必须在建窗之前：WebView2 只在第一个 webview 创建时读这个环境变量。
    apply_webview_compat_flag(&root);

    tauri::Builder::default()
        // 必须是第一个：插件在第二个进程里做的事就是把命令行递给已经在跑的那个，
        // 然后自己 exit，越早越好，别让它先把窗口和 worker 建起来。
        //
        // 多开的代价不是「多占一份内存」：两个进程会抢同一块显卡，还会同时
        // 往 User_Data/app_config.json 里写 —— 那是共享状态，谁最后写谁赢，
        // 另一边的设置就这么没了。
        //
        // 第二个进程在插件里直接退出，它自己的日志只会留下一行启动横幅然后没有
        // 下文，看起来很像白屏。真正的说明在这里由第一个进程写出来。
        .plugin(tauri_plugin_single_instance::init(|app, argv, cwd| {
            if argv.iter().any(|arg| arg == "--headless") {
                return;
            }
            logging::shell_log!("检测到重复启动（argv={argv:?} cwd={cwd}），聚焦现有窗口");
            if app.get_webview_window("main").is_none() {
                return;
            }
            // rescue 的注释写着「只在有理由相信窗口不见了不是用户的意思时调用」。
            // 用户刚刚又点了一次图标，那就是他要看到这扇窗 —— 关到托盘里、最小化
            // 了、被拖到屏幕外，这里都该拉回来。
            local_api::show_window(app);
        }))
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_updater::Builder::new().build())
        // OTA strategy A: serve the UI through fabric:// so the frontend/ dir
        // next to the exe can replace the shipped UI without a new exe.
        .register_uri_scheme_protocol(ui_assets::SCHEME, |ctx, req| {
            ui_assets::serve(ctx.app_handle(), req)
        })
        .manage(Mutex::new(AppState { root: root.clone() }))
        .invoke_handler(tauri::generate_handler![
            lan_status,
            lan_set,
            lan_invite,
            lan_devices,
            lan_revoke,
            lan_control,
            lan_control_take,
            diagnostic_navigate,
            diagnostic_system_action,
            wallpaper_data_url,
            tools_open,
            tools_open_help,
            tools_open_train,
            shell_version,
            ui_ready,
            ui_log,
            log_path,
            legacy_open_panel,
            legacy_open_webui,
            plaza_fetch,
            plaza_dismiss,
            plaza_mark_seen,
            open_external,
            config_get,
            config_describe,
            config_set,
            autostart_get,
            autostart_set,
            cover_resolve_many,
            i18n_set_locale,
            i18n_get_locale,
            pick_wallpaper,
            update_check,
            update_apply,
            update_app,
            hotkeys_apply,
            diagnostics_build,
            diagnostics_self_check,
            onboarding_status,
            known_issues_check,
            train_scan_dataset,
            train_inspect_dataset,
            train_cleanup_scan,
            train_cleanup_apply,
            storage_usage,
            gsv_cpp_clear_cache,
            diagnostics_preview,
            diagnostics_summary_text,
            api_mcp_path,
            openai_api_status,
            openai_api_set,
            cache_status,
            cache_clear,
            consult_build,
            reveal_user_dir,
            telemetry_tick,
            close_finish,
            assets_status,
            assets_ensure_engine_core,
            assets_cancel_engine_core,
            assets_ensure_gsv_cpp,
            assets_cancel_gsv_cpp,
            vcredist_installed,
            assets_ensure_vcredist,
            vcredist_install,
            product_root,
            engine_status,
            engine_force_kill,
            provision_status,
            provision_start,
            provision_cancel,
            store_catalog,
            community_links,
            community_account::community_account_author_profile,
            community_account::community_account_status,
            community_account::community_account_sign_in,
            community_account::community_account_sign_out,
            community_publish::community_publication,
            community_publish::community_review_hash,
            publication_packs::publication_pick_cover_path,
            publication_packs::publication_read_packs,
            publication_packs::publication_read_manifest,
            publication_packs::publication_export_packs,
            store_install,
            store_cancel,
            store_staged,
            store_reveal_staged,
            store_discard_staged,
            store_install_staged,
            separate_status,
            separate_pick,
            separate_start,
            separate_cancel,
            separate_reveal,
            tools_open_downloads,
            synth_characters,
            synth_start,
            synth_cancel,
            synth_reveal_output,
            synth_recent,
            synth_rename,
            synth_delete,
            synth_reveal_file,
            extra_list,
            extra_download,
            extra_cancel,
            extra_remove,
            train_status,
            train_pick_dataset,
            train_start,
            train_queue_list,
            train_queue_add,
            train_queue_action,
            train_pick_output_dir,
            train_output_dir,
            train_cancel,
            annot_pick,
            annot_pick_source,
            annot_generate,
            annot_generate_cancel,
            annot_load,
            annot_save,
            annot_relocate,
            role_import_pack,
            role_import_pick,
            role_import_weights,
            role_assets_get,
            model_versions_list,
            model_version_apply,
            role_weight_replace,
            role_list_associate,
            role_list_unlink,
            role_update,
            role_delete,
            role_set_cover,
            role_cover_pick,
            role_cover_data_url,
            role_cover_save,
            role_cover_reset,
            role_export,
            annot_reveal,
        ])
        .setup(move |app| setup_app(app, root))
        .build(context)
        .expect("error while running GPT-SoVITS Fabric")
        .run(|app, event| {
            // 退出时再清一遍，把本会话分离/下载留下的中间文件收掉。
            if let tauri::RunEvent::Exit = event {
                if let Ok(lan) = lan::get(app) {
                    tauri::async_runtime::block_on(lan.shutdown());
                }
                openai_api::stop();
                if let Some(service) = app.try_state::<std::sync::Arc<trm_app_protocol::Service>>()
                {
                    service.remove_running_record();
                }
                if let Ok(g) = app.state::<Mutex<AppState>>().lock() {
                    synth::shutdown();
                    worker::kill_runtime_pythons(&g.root, false);
                    let stats = paths::clean_temps(&g.root);
                    paths::log_clean_stats(&crate::i18n::t("s.feecb1e6ad"), &g.root, &stats);
                }
            }
        });
}
