# 任务卡：网页端与局域网访问（后端，Neptune 分支）

## 背景

方案：`docs/lan-web-v1.md`。共用模块：`F:\Dev\Turing-Mirror\trm-app-protocol` 的 `lan` 功能（任务卡 `trm-app-protocol/docs/codex/lan-v1.md`；完成后用其本地路径依赖开发，发版前改回 git 依赖）。

前端由 Claude 同时开发，按下面的接口契约对接。契约有任何需要修改的地方，写进完成说明并说明原因，不要自行改变语义。

## 接口契约

所有网页接口在主程序内的同一个 HTTP 服务上（axum，与 OpenAI 兼容接口分开端口与授权；端口默认 9890，可在设置中改，被占用时报错不自动换）。只绑定用户选择的网卡地址。

| 方法与路径 | 说明 |
| --- | --- |
| `GET /`、`GET /assets/*` 等 | 已安装的 `frontend` 静态资源，`index.html` 不缓存，带指纹的资源长缓存。未配对也能打开（页面自己显示配对界面）。 |
| `POST /lan/pair` | 请求 `{ "ticket"?: string, "code"?: string, "name": string }`，二选一。成功时设置 HttpOnly Cookie，返回 `{ "device": { "id", "name" } }`；失败统一 `{ "error": { "code": "invalid_invite" } }` 或 `rate_limited`。设备种类记为 `browser`，设备编号由服务端生成。 |
| `GET /lan/session` | 已配对返回 `{ "device": {id,name}, "csrf": string, "instance": string, "bootId": string, "control": Control }`；未配对 401 `{ "error": { "code": "unauthorized" } }`。 |
| `POST /lan/control` | 请求 `{ "action": "acquire" \| "renew" \| "release", "takeover"?: bool, "lease"?: string }`，返回 `Control`。 |
| `POST /lan/rpc` | 请求头 `X-TRM-CSRF`，请求 `{ "cmd": string, "args": object, "requestId": string }`。成功 `{ "ok": true, "result": any }`；失败 `{ "ok": false, "error": { "code": string, "message"?: string, "diagnostic"?: object } }`。`diagnostic` 与桌面端命令失败时前端收到的诊断结构相同。 |
| `GET /lan/events`（WebSocket） | 服务端推送 `{ "event": string, "payload": any, "seq": number, "bootId": string }`。包含白名单内的现有后台事件（`train-progress`、`train-queue`、`roles-changed`、`config-changed`、`store-progress`、`annot-progress`、`annot-error` 等），以及 `control.changed`（载荷为 `Control`）、`server.stopping`。 |
| `GET /lan/file/<令牌>/<相对路径>` | 读取资源令牌目录下的文件，支持 Range，按扩展名给 Content-Type。 |
| `POST /lan/upload` | 请求头 `X-TRM-CSRF`、`X-TRM-Filename`（URL 编码），请求体为文件原始字节（流式写入，不整体读入内存）。返回 `{ "path": "<资源令牌>/<文件名>" }`，可直接作为命令参数里的路径。 |
| `GET /lan/download/<令牌>/<相对路径>` | 同 `/lan/file`，附 `Content-Disposition: attachment`。 |

`Control`：`{ "holder": null | { "id", "name", "local": bool }, "mine": bool, "lease"?: string, "generation": number, "expiresAt"?: number }`。

写操作（`/lan/rpc` 的写命令、`/lan/control`、`/lan/upload`）都要：Cookie 凭据有效、`Origin` 与 `Host` 一致、CSRF 正确、限速通过。写命令还要求本设备持有租约（`control_required` / `control_lost`）；读命令不要求。

### 资源令牌（替代本机路径）

前端现有代码大量用本机路径（`role.dir`、`r.abs`、`${dir}/${cover}`）。网页模式下不能暴露本机路径，也不能接受任意路径。做法：

1. `/lan/rpc` 返回结果时，递归扫描所有字符串：凡是位于受管目录（角色库、合成输出、训练数据与输出、标注工作区、上传暂存、应用数据下明确列出的子目录；清单写成常量）之内的绝对路径，替换为 `res:<目录令牌>/<相对部分>`。目录令牌是该目录绝对路径的 HMAC（实例密钥），稳定、不可逆。受管目录之外的绝对路径替换为空字符串，并记一条调试日志。
2. 收到命令参数时，递归把 `res:<令牌>/<相对部分>` 还原为绝对路径；相对部分禁止 `..`、盘符、UNC、绝对路径。参数中出现任何未令牌化的绝对路径，整个请求返回 `invalid_path`。
3. `/lan/file`、`/lan/download` 用同一套解析。
4. 前端只把令牌当不透明字符串拼接，不解析。

### 命令白名单

逐个审查 `src-tauri/src` 中全部 `#[tauri::command]`，在完成说明里列出三张表：开放的读命令、开放的写命令（需租约）、不开放的命令及原因。原则见 `docs/lan-web-v1.md`「命令白名单」。另外：

- 需要 `WebviewWindow`、`AppHandle` 窗口操作或原生文件对话框（`rfd`、`blocking_pick*`）的命令，拆出不依赖窗口的公共函数供网页调用；原生对话框的流程在网页模式下由前端用文件上传代替，后端提供接收上传令牌路径的版本（例如角色包导入接收上传路径）。
- `config_set` 不开放；新增 `lan_config_set`，只接受白名单字段（列出）。
- 取消类命令必须指定任务编号；没有任务编号的全局取消不开放。

### 桌面端设置用的 Tauri 命令（只给本机界面）

| 命令 | 说明 |
| --- | --- |
| `lan_status` | `{ enabled, address, port, addresses: [{ address, name }], url?, error? }`。 |
| `lan_set` | `{ enabled, address?, port? }`，开启时绑定，失败返回诊断。设置持久化，下次启动按设置恢复。 |
| `lan_invite` | 生成邀请：`{ url, code, expiresAt }`。`url` 为 `http://<地址>:<端口>/#pair=<票据>`。二维码由前端生成。 |
| `lan_devices` | 已配对设备列表 `{ id, name, kind, pairedAt, lastSeen, online }`。 |
| `lan_revoke` | `{ id }`，撤销并立即断开该设备的事件连接。 |
| `lan_control` | 返回当前 `Control`；`lan_control_take` 本机收回控制权。 |

本机界面的控制权变化也通过现有事件机制推送 `lan-control-changed`、`lan-devices-changed`。

## 其他

- 主程序正常退出前向所有事件连接发送 `server.stopping`。
- 配对、凭据、租约、限速、Origin 与 CSRF 全部用 `trm-app-protocol::lan`，不在本仓库重写。
- 首次开启时，若 Windows 防火墙规则缺失，返回可读提示（`lan_status.error`），不自动修改防火墙。

## 测试

- 单元测试：资源令牌往返、拒绝 `..` 与绝对路径、结果中受管目录外路径被清空、白名单拦截、未持有租约的写命令被拒、Origin 与 CSRF 拒绝。
- 集成测试：起服务，在测试中完成「邀请、六位码配对、取会话、取控制权、调用一个读命令和一个写命令、收到事件、上传后作为参数使用、撤销后 401」。
- `cargo test`、`cargo clippy --all-targets -- -D warnings` 通过。

## 不做的事

- 不改前端（`app/src`），不改界面文案。
- 不做 HTTPS。
- 不提交、不推送；完成后在本卡末尾写「完成说明」。

## 完成说明

实现位于 `app/src-tauri/src/lan/`。运行依赖和构建依赖均使用 `../../../trm-app-protocol`；运行依赖启用 `lan`，对应已核对的提交 `93459a6`。发版前需按原卡改回固定 Git 提交依赖。

主程序初始化局域网服务，默认关闭。桌面命令管理开启、指定地址和端口、邀请、设备撤销及本机收回控制权；配置保存在 `User_Data/lan/settings.json`。端口冲突返回诊断，不自动换端口。只查询 Windows 防火墙规则并返回提示，不修改规则。退出时通知 WebSocket 并关闭监听。

HTTP、WebSocket、静态资源、会话 Cookie、控制租约、上传、下载及 Range 均已接入。静态页面无需配对；index 不缓存，带指纹资源长期缓存。配对、设备凭据、租约、限速、Origin、CSRF 均调用共用模块。RPC 只使用下面的显式白名单，不接入通用 UI 或插件转发。

资源根常量为 `characters`、`synth`、`datasets`、`train`、`separated`、`exports`、`cover_cache`、`api/outputs`、`lan_jobs`，均相对于应用数据目录；另接入本机设置的合成与训练输出目录。上传根为按设备隔离的 `lan_uploads/<device>`。凭据与资源 HMAC 密钥位于独立的 `lan` 目录，不作为共享资源根。令牌采用 HMAC-SHA256，重启稳定；解析检查父目录、符号链接或 junction 的最终位置。结果及事件递归转换路径，受管目录外的路径清空并记录日志；诊断保留原结构并清除嵌入的本机路径。

上传逐块写入临时文件，完成后改名；媒体上限 512 MiB，角色包与权重上限 4 GiB，数据集上限 8 GiB，常量集中在 `lan/files.rs`。多个上传文件通过 `lan_dataset_import` 合并；发送端 .list 绝对路径只用于定位已上传的同名音频，不用于打开主机文件，重名无法唯一匹配时拒绝。角色包先校验路径、展开大小和引用，再交给现有导入服务。

写请求在实际执行前再次核对凭据和服务端绑定租约，并与接管、撤销共用执行顺序。已接受的长任务不因租约变化自动取消。相同设备、相同 requestId 和参数复用结果，参数不同时返回 request_conflict；幂等记录限于本次 bootId，保留 24 小时。配置、角色和标注保存前比较读取版本，不相符返回 conflict；当前前端未传 revision，因此使用服务端会话的首次读取快照，冲突后需重新读取。配置检查与本机写入共用文件锁。

前端文件未修改。现有 host.ts 不发送 RPC 租约编号，因此服务端从已认证会话绑定的租约取编号和代次。file/download 同时接受带 `res:` 前缀和不带前缀的令牌，兼容前端逐段 URL 编码；upload 按原契约返回不带前缀的路径。合成事件对提交设备保留现有 owner=null 语义，任务编号仍由后台附带。

**需前端对接的参数**：`config_set` 改用 `lan_config_set`；原生文件选择改用上传令牌；`annot_relocate` 提供 `dir`；`role_delete` 提供 `confirmed: true`。现有 ModelsPage 已弹确认框，但尚未发送确认标记。自动审批拒绝移除服务器删除确认检查，因此保留该要求。全局取消不开放，训练操作提供队列 id，合成取消调用 `lan_synth_cancel` 并提供对应 requestId。以上均未修改前端。

### 配置字段

`synth_role`, `synth_backend`, `synth_streaming`, `synth_speed`, `synth_top_k`, `synth_top_p`, `synth_temperature`, `synth_rep_penalty`, `synth_text_lang`, `synth_split`, `synth_fragment_interval`, `synth_seed`, `synth_seed_fixed`, `synth_sample_steps`, `synth_super_sampling`, `synth_batch_size`, `synth_format`。不开放路径、语言、外观、系统或授权字段。

### 开放的读命令

| 命令 | 处理 |
| --- | --- |
| `shell_version` | 复用现有查询服务；递归转换受管路径，清空其他绝对路径。 |
| `engine_status` | 复用现有查询服务；递归转换受管路径，清空其他绝对路径。 |
| `assets_status` | 复用现有查询服务；递归转换受管路径，清空其他绝对路径。 |
| `provision_status` | 复用现有查询服务；递归转换受管路径，清空其他绝对路径。 |
| `onboarding_status` | 复用现有查询服务；递归转换受管路径，清空其他绝对路径。 |
| `config_get` | 仅返回合成字段，并记录会话读取版本。 |
| `config_describe` | 仅返回合成字段分组。 |
| `synth_characters` | 角色及参考音频列表，记录角色配置读取版本。 |
| `synth_recent` | 复用现有查询服务；递归转换受管路径，清空其他绝对路径。 |
| `separate_status` | 复用现有查询服务；递归转换受管路径，清空其他绝对路径。 |
| `train_status` | 复用现有查询服务；递归转换受管路径，清空其他绝对路径。 |
| `train_output_dir` | 复用现有查询服务；递归转换受管路径，清空其他绝对路径。 |
| `train_queue_list` | 复用现有查询服务；递归转换受管路径，清空其他绝对路径。 |
| `train_scan_dataset` | 复用现有查询服务；递归转换受管路径，清空其他绝对路径。 |
| `train_inspect_dataset` | 复用现有查询服务；递归转换受管路径，清空其他绝对路径。 |
| `role_assets_get` | 角色资源摘要与读取版本。 |
| `model_versions_list` | 现有权重版本与读取版本。 |
| `annot_load` | 仅受管 .list，上传引用先重建，再记录读取版本。 |
| `role_cover_data_url` | 复用现有查询服务；递归转换受管路径，清空其他绝对路径。 |
| `extra_list` | 复用现有查询服务；递归转换受管路径，清空其他绝对路径。 |
| `store_catalog` | 复用现有查询服务；递归转换受管路径，清空其他绝对路径。 |
| `store_staged` | 复用现有查询服务；递归转换受管路径，清空其他绝对路径。 |
| `community_links` | 复用现有查询服务；递归转换受管路径，清空其他绝对路径。 |
| `cover_resolve_many` | 复用封面缓存服务；返回资源令牌。 |
| `plaza_fetch` | 复用现有公开广场读取服务。 |

### 开放的写命令

全部要求有效凭据、Origin、CSRF、限速和当前设备租约。

| 命令 | 处理 |
| --- | --- |
| `lan_config_set` | RPC 专用。仅接受下列合成字段；在配置写锁内核对版本。 |
| `synth_start` | 复用合成服务，冻结主/辅助参考音频，requestId 作为任务编号。 |
| `synth_rename` | 仅处理令牌指向的受管合成产物，复用现有改名服务。 |
| `synth_delete` | 仅处理令牌指向的受管合成产物，复用现有删除服务。 |
| `lan_synth_cancel` | RPC 专用。id 为提交合成的 requestId，仅取消本设备对应任务。 |
| `separate_start` | 复用分离服务；未指定 output 时使用受管 separated 目录。 |
| `annot_generate` | 复用不依赖 WebviewWindow 的公共生成函数。 |
| `annot_save` | 仅编辑受管 .list，核对读取版本和行内引用。 |
| `annot_relocate` | 额外提供已令牌化的 dir，不弹目录框。 |
| `lan_dataset_import` | RPC 专用。files 为上传路径数组，重建 .list 引用。 |
| `role_import_pack` | path 必须提供上传令牌；检查包内路径和 .list，覆盖已有角色时核对读取版本。 |
| `role_import_weights` | 提供 gpt、sovits、reference 上传令牌；标注引用先重建，再复用现有导入服务。 |
| `role_update` | 复用现有业务服务；编辑角色时核对读取版本。 |
| `role_delete` | 需要 confirmed: true，并核对角色读取版本与占用状态。 |
| `role_set_cover` | 必须提供 path，不弹选图框。 |
| `role_cover_save` | 复用现有业务服务；编辑角色时核对读取版本。 |
| `role_cover_reset` | 复用现有业务服务；编辑角色时核对读取版本。 |
| `role_export` | 导出到受管 exports，返回可下载路径，不弹保存框。 |
| `role_weight_replace` | 必须提供 src，不弹选择框，并核对版本和占用状态。 |
| `role_list_associate` | 必须提供 src，先验证或重建 .list 引用。 |
| `role_list_unlink` | 复用现有业务服务；编辑角色时核对读取版本。 |
| `model_version_apply` | 复用现有业务服务；编辑角色时核对读取版本。 |
| `train_queue_add` | 复制标注与音频快照后交给现有训练队列。 |
| `train_queue_action` | id 必填，仅允许 cancel / retry / remove，不开放 clear。 |
| `store_install` | 按 entry.id 从本机目录重新取得下载信息，不信任客户端下载指令。 |
| `store_install_staged` | 按 entry.id 从本机目录重新取得安装信息。 |
| `store_cancel` | voiceId 必填，不允许全局取消。 |
| `store_discard_staged` | voiceId 必填，丢弃对应角色的下载暂存。 |

### 不开放的 Tauri 命令

| 命令 | 原因 |
| --- | --- |
| `annot_generate_cancel` | 全局取消或本机资源取消，没有网页任务级授权入口。 |
| `annot_pick` | 原生文件对话框；网页使用上传令牌及对应业务命令。 |
| `annot_pick_source` | 原生文件对话框；网页使用上传令牌及对应业务命令。 |
| `annot_reveal` | 本机路径或文件管理器操作。 |
| `api_mcp_path` | 本机路径或文件管理器操作。 |
| `assets_cancel_engine_core` | 全局取消或本机资源取消，没有网页任务级授权入口。 |
| `assets_cancel_gsv_cpp` | 全局取消或本机资源取消，没有网页任务级授权入口。 |
| `assets_ensure_engine_core` | 本机运行环境或附加资源管理。 |
| `assets_ensure_gsv_cpp` | 本机运行环境或附加资源管理。 |
| `assets_ensure_vcredist` | 本机运行环境或附加资源管理。 |
| `autostart_get` | 本机自启动或全局快捷键。 |
| `autostart_set` | 本机自启动或全局快捷键。 |
| `cache_clear` | 本机磁盘管理或批量清理。 |
| `cache_status` | 本机磁盘管理或批量清理。 |
| `close_finish` | 原生窗口、进程、打开外部程序或桌面宿主控制。 |
| `community_account_author_profile` | 使用本机账户会话，包含登录、投稿及账户写操作，不转交浏览器。 |
| `community_account_sign_in` | 使用本机账户会话，包含登录、投稿及账户写操作，不转交浏览器。 |
| `community_account_sign_out` | 使用本机账户会话，包含登录、投稿及账户写操作，不转交浏览器。 |
| `community_account_status` | 使用本机账户会话，包含登录、投稿及账户写操作，不转交浏览器。 |
| `community_publication` | 使用本机账户会话，包含登录、投稿及账户写操作，不转交浏览器。 |
| `config_set` | 通用配置写入不开放；使用字段受限的 lan_config_set。 |
| `consult_build` | 本机诊断、日志或系统修复，不提供远程导出或执行。 |
| `diagnostic_navigate` | 本机诊断、日志或系统修复，不提供远程导出或执行。 |
| `diagnostic_system_action` | 本机诊断、日志或系统修复，不提供远程导出或执行。 |
| `diagnostics_build` | 本机诊断、日志或系统修复，不提供远程导出或执行。 |
| `diagnostics_preview` | 本机诊断、日志或系统修复，不提供远程导出或执行。 |
| `diagnostics_self_check` | 本机诊断、日志或系统修复，不提供远程导出或执行。 |
| `diagnostics_summary_text` | 本机诊断、日志或系统修复，不提供远程导出或执行。 |
| `engine_force_kill` | 原生窗口、进程、打开外部程序或桌面宿主控制。 |
| `extra_cancel` | 全局取消或本机资源取消，没有网页任务级授权入口。 |
| `extra_download` | 本机运行环境或附加资源管理。 |
| `extra_remove` | 本机运行环境或附加资源管理。 |
| `gsv_cpp_clear_cache` | 本机磁盘管理或批量清理。 |
| `hotkeys_apply` | 本机自启动或全局快捷键。 |
| `i18n_get_locale` | 本机语言、外观或阅读偏好；浏览器应保存自己的偏好。 |
| `i18n_set_locale` | 本机语言、外观或阅读偏好；浏览器应保存自己的偏好。 |
| `known_issues_check` | 本机诊断、日志或系统修复，不提供远程导出或执行。 |
| `lan_control` | 局域网授权与控制管理，仅桌面 Tauri 可用。 |
| `lan_control_take` | 局域网授权与控制管理，仅桌面 Tauri 可用。 |
| `lan_devices` | 局域网授权与控制管理，仅桌面 Tauri 可用。 |
| `lan_invite` | 局域网授权与控制管理，仅桌面 Tauri 可用。 |
| `lan_revoke` | 局域网授权与控制管理，仅桌面 Tauri 可用。 |
| `lan_set` | 局域网授权与控制管理，仅桌面 Tauri 可用。 |
| `lan_status` | 局域网授权与控制管理，仅桌面 Tauri 可用。 |
| `legacy_open_panel` | 原生窗口、进程、打开外部程序或桌面宿主控制。 |
| `legacy_open_webui` | 原生窗口、进程、打开外部程序或桌面宿主控制。 |
| `log_path` | 本机诊断、日志或系统修复，不提供远程导出或执行。 |
| `open_external` | 原生窗口、进程、打开外部程序或桌面宿主控制。 |
| `openai_api_set` | OpenAI 兼容接口使用独立端口与授权，只能在本机管理。 |
| `openai_api_status` | OpenAI 兼容接口使用独立端口与授权，只能在本机管理。 |
| `pick_wallpaper` | 本机语言、外观或阅读偏好；浏览器应保存自己的偏好。 |
| `plaza_dismiss` | 本机语言、外观或阅读偏好；浏览器应保存自己的偏好。 |
| `plaza_mark_seen` | 本机语言、外观或阅读偏好；浏览器应保存自己的偏好。 |
| `product_root` | 本机路径或文件管理器操作。 |
| `provision_cancel` | 全局取消或本机资源取消，没有网页任务级授权入口。 |
| `provision_start` | 本机运行环境或附加资源管理。 |
| `publication_export_packs` | 本机投稿工具及原生对话框；网页角色包导入导出使用 role_import_pack / role_export。 |
| `publication_pick_cover_path` | 本机投稿工具及原生对话框；网页角色包导入导出使用 role_import_pack / role_export。 |
| `publication_read_manifest` | 本机投稿工具及原生对话框；网页角色包导入导出使用 role_import_pack / role_export。 |
| `publication_read_packs` | 本机投稿工具及原生对话框；网页角色包导入导出使用 role_import_pack / role_export。 |
| `reveal_user_dir` | 本机路径或文件管理器操作。 |
| `role_cover_pick` | 原生文件对话框；网页使用上传令牌及对应业务命令。 |
| `role_import_pick` | 原生文件对话框；网页使用上传令牌及对应业务命令。 |
| `separate_cancel` | 全局取消或本机资源取消，没有网页任务级授权入口。 |
| `separate_pick` | 原生文件对话框；网页使用上传令牌及对应业务命令。 |
| `separate_reveal` | 本机路径或文件管理器操作。 |
| `storage_usage` | 本机磁盘管理或批量清理。 |
| `store_reveal_staged` | 本机路径或文件管理器操作。 |
| `synth_cancel` | 全局取消或本机资源取消，没有网页任务级授权入口。 |
| `synth_reveal_file` | 本机路径或文件管理器操作。 |
| `synth_reveal_output` | 本机路径或文件管理器操作。 |
| `telemetry_tick` | 本机遥测授权与发送。 |
| `tools_open` | 原生窗口、进程、打开外部程序或桌面宿主控制。 |
| `tools_open_downloads` | 原生窗口、进程、打开外部程序或桌面宿主控制。 |
| `tools_open_help` | 原生窗口、进程、打开外部程序或桌面宿主控制。 |
| `tools_open_train` | 原生窗口、进程、打开外部程序或桌面宿主控制。 |
| `train_cancel` | 全局取消或本机资源取消，没有网页任务级授权入口。 |
| `train_cleanup_apply` | 本机磁盘管理或批量清理。 |
| `train_cleanup_scan` | 本机磁盘管理或批量清理。 |
| `train_pick_dataset` | 原生文件对话框；网页使用上传令牌及对应业务命令。 |
| `train_pick_output_dir` | 原生文件对话框；网页使用上传令牌及对应业务命令。 |
| `train_start` | 旧的直接训练入口；网页通过 train_queue_add 提交，通过 train_queue_action 指定任务操作。 |
| `ui_log` | 原生窗口、进程、打开外部程序或桌面宿主控制。 |
| `ui_ready` | 原生窗口、进程、打开外部程序或桌面宿主控制。 |
| `update_app` | 应用更新留在本机。 |
| `update_apply` | 应用更新留在本机。 |
| `update_check` | 应用更新留在本机。 |
| `vcredist_install` | 本机运行环境或附加资源管理。 |
| `vcredist_installed` | 本机运行环境或附加资源管理。 |
| `wallpaper_data_url` | 本机语言、外观或阅读偏好；浏览器应保存自己的偏好。 |

逐项审查了 140 个 Tauri 命令；另外提供 3 个 RPC 专用命令。未来新增命令默认拒绝。`ui.invoke`、`ui.file` 和所有插件命令同样拒绝。

### 验证

为满足全目标 Clippy 检查，修复了现有 Rust 代码中的冗余借用、重复转换、测试项位置等告警。`CommandError.diagnostic` 改为 `Box`，序列化结构不变；固定版本的共用生成器所产生的 `unit_arg` 仅在生成代码模块内豁免，两个既有长参数函数保留原接口并局部豁免参数数量检查。没有修改共用模块。

- `cargo test -j 1`：368 项通过、0 失败、2 项按原配置忽略；程序入口及文档测试也通过。8 个 LAN 用例全部通过，覆盖资源令牌、路径拒绝、设备隔离、白名单、租约、普通与重复 Origin、重复 CSRF、版本冲突、幂等调用、上传数据集合并、Range、撤销和停服通知。
- `cargo clippy --locked --all-targets -j 1 -- -D warnings`：通过。
- `cargo build --locked --bin gpt-sovits-fabric -j 1`：通过。
- 使用真实构建产物，以 `--headless --product-root` 和独立 `TRM_REGISTRY_DIR` 启动两次后台实例：静态页面、六位码配对、租约、读写 RPC、Tauri 事件转发、正常退出的 `server.stopping` 均通过。重启后自动恢复监听，原 Cookie 仍可登录，instance 与设备 id 保持，bootId 与 CSRF 更新，旧租约不恢复；撤销后返回 401。防火墙规则无法确认时返回了提示，没有修改规则。
- `git diff --check` 通过；`app/src` 无改动；共用模块仍为 `93459a6` 且工作区无改动。

Cargo 构建目录固定为仓库内 `app/src-tauri/target`；构建日志和独立实例验证材料位于已忽略的 `data/`。没有提交或推送。上述实际服务验证使用本机回环地址，未执行物理手机联调或真实 GPU 合成、训练；前端待对接参数见上文。

技术接口核对使用 [axum 0.8.9 官方文档](https://docs.rs/axum/0.8.9/axum/) 与 [tower-http 文件服务文档](https://docs.rs/tower-http/latest/tower_http/services/fs/struct.ServeFile.html)。
