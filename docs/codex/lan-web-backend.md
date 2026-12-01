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
