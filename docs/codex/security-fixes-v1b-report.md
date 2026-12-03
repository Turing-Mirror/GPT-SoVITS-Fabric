# GPT-SoVITS Fabric 安全修复 v1b 报告

后续更正：LAN TLS 已由 [v1c](security-fixes-v1c-report.md) 撤回，现行 LAN 为同源 HTTP 加配对；OpenAI 凭据要求已由 [v1d](security-fixes-v1d-report.md) 撤回，客户端保留原设置即可。下方验证数据保留 v1b 执行时的结果，现行行为与交付说明已更新。

日期：2026-12-03。范围：`security-fixes-v1b.md` 分配给本仓库的 N5、N10、N13、N15，遵循 v1 的公共规则。起始提交为 `25ad604`，工作分支保持 `Neptune`；起始工作区干净。仅修改 GPT-SoVITS-Fabric，不推送、不部署、不发布、不操作生产账号。

## 修改文件

| 文件 | 内容 |
| --- | --- |
| `app/src-tauri/src/legacy.rs`、`openai_api.rs` | 原版界面每次进程启动的凭据交接、仍运行的进程复用；OpenAI Host 和 JSON 检查，凭据要求已由 v1d 撤回 |
| `app/src-tauri/src/community_account.rs`、`config.rs` | 退出登录前撤销 refresh token；共用可配置预算读取 |
| `app/src-tauri/src/extract.rs`、`characters.rs`、`lan/files.rs` | 共用流式展开预算、暂存清理、角色包落盘和归档预览/重写的读取限制 |
| `app/src-tauri/src/lan/tests.rs` | 断言 API 密钥与旧界面启动命令不能通过 LAN RPC 调用；生产白名单未变 |
| `app/src-tauri/Cargo.toml`、`Cargo.lock` | v1b 直接声明的 `subtle` 已由 v1d 移除；其他依赖关系保留 |
| `app/src-tauri/engine-payload/webui.py`、`GPT_SoVITS/inference_webui.py`、`GPT_SoVITS/inference_webui_fast.py`、`tools/uvr5/webui.py`、`tools/subfix_webui.py` | 五个 Gradio 入口共用受保护的本机启动器 |
| `app/src-tauri/engine-payload/tools/local_web_security.py` | Gradio 的统一 Host、Origin、HTTP/WebSocket 认证和就绪后打开浏览器 |
| `app/src/components/ApiSection.tsx`、`ApiSection.test.tsx`、`app/src/pages/MorePage.tsx` | 原 API 设置处的变更，凭据界面已由 v1d 移除；避免冷启动时提前打开未就绪端口，复用进程时重开认证地址 |
| `app/i18n/locales/{zh-CN,zh-TW,en-US,ja-JP,ko-KR,es-ES,fr-FR,ru-RU}.json` | 原十个新键全部使用相同中文占位文本，v1d 移除其中三个凭据专用键 |
| `scripts/legacy_web_security.py`、`prepare_engine_payload.py`、`test_legacy_web_security.py` | 重新准备上游负载时应用并验证保护；认证与真实 Gradio 回归 |
| `scripts/publish_asset.py`、`test_publish_asset_security.py` | 删除维护者私有令牌路径及权限范围说明，只读取 `CNB_TOKEN`；验证 CLI 行为 |
| `docs/api-v1.md`、`development-v1.md`、`release.md`、本报告 | 接口、预算、维护者环境变量设置及交付步骤 |

## 设计与结果

N5：五个 Gradio 入口只绑定 `127.0.0.1`，不建立公开分享链接。除任务卡点名的两个入口外，主 WebUI 可启动的快速推理、人声分离和标注子界面也使用相同保护。每次进程启动生成 256 位随机凭据，应用通过环境变量交接后，Python 立即消费该变量，子进程重新生成独立凭据。地址使用 `#token=` 片段；公开引导页不含凭据，只把片段通过同源 JSON POST 兑换为按端口命名的 HttpOnly、SameSite=Strict Cookie，并移除地址片段。Host 须精确匹配本端口，带 Origin 的请求须同源，页面、文件、API、队列、SSE 和 WebSocket 均经过认证门。禁用访问日志，凭据不写入 HTTP URL 或日志。复用原版 Gradio 布局；[Gradio 官方挂载文档](https://www.gradio.app/docs/gradio/mount_gradio_app) 与随包 4.44.1 实现已核对。

OpenAI 服务继续只监听 IPv4 回环。先验证唯一 Host，再处理不含数据的 OPTIONS 预检；语音 POST 必须是 `application/json`，允许 charset 参数。拒绝检查均在收集请求体和合成之前完成。v1d 恢复兼容原客户端：不校验 Authorization，不创建或显示 API 凭据，旧凭据自动清理；CORS 只允许规范的 HTTP(S) 回环网页源。LAN RPC 仍不提供 API 设置或原版界面启动权限。既有受限模型加载和签名更新保留；LAN 使用 v1c 的 HTTP 加配对设计。

N10：退出时先 POST 账户发行方的 `/api/auth/oauth2/revoke`，提交 `token`、`token_type_hint=refresh_token` 和既有客户端 ID（默认 `tm-desktop-v1`），再删除 keyring 项并清理内存会话。超时、断网、HTTP 失败仍完成本机退出，只记录不含请求、令牌或服务端响应的原因。读取不到旧凭据时仍尝试删除本机项；凭据库删除失败如实返回原有错误。

N13：ZIP 通用解压、角色导入、发布预览中的配置/权重读取，以及 LAN 角色包重写共用 `ArchiveBudget`。每次实际读取经过 `take(min(条目预算, 剩余总量, 本次用途预算) + 1)`，头部大小只作提前拒绝。条目数量包括目录。角色导入从整包内存缓冲改为流式暂存文件；预览仅读取配置和需要比较的两份权重。角色包资产保持完整，通用解压提供筛选入口，Runtime 仅落盘需要的目录。路径、链接或预算失败清理暂存目录；完整归档验证完成前不合入既有目标。Runtime TAR 的文件内容同样有预算，跳过的数据也计入；替换旧 Runtime 前先完成验证。

通用 ZIP/角色包采用任务卡的 8 GiB、4 GiB、10,000 条默认值。Runtime 使用独立条目默认 100,000：本机 NVIDIA 环境可枚举文件已经超过六万，另有一个字典目录无读取权限，因此统计仅为下限，不能把一万条直接套用于 Runtime。Runtime 字节默认仍为 8 GiB/4 GiB，三项均可单独覆盖。这项兼容性选择须随正式 Runtime 包验收。

N15：公开脚本与文档不再包含维护者私有令牌文件位置或 token-scope 说明。维护者在当前终端或 CI 秘密变量中设置 `CNB_TOKEN`，子进程继承环境；未增加令牌文件读取、Git 配置提取或新发布流程。不改写历史。

## 新配置及默认值

| 环境变量 | 默认值 |
| --- | --- |
| `TM_ARCHIVE_MAX_TOTAL_BYTES` | 8589934592（8 GiB） |
| `TM_ARCHIVE_MAX_ENTRY_BYTES` | 4294967296（4 GiB） |
| `TM_ARCHIVE_MAX_ENTRIES` | 10000 |
| `TM_ARCHIVE_MAX_METADATA_BYTES` | 4194304（4 MiB） |
| `TM_RUNTIME_ARCHIVE_MAX_TOTAL_BYTES` | 继承通用总量，默认 8 GiB |
| `TM_RUNTIME_ARCHIVE_MAX_ENTRY_BYTES` | 继承通用单条目，默认 4 GiB |
| `TM_RUNTIME_ARCHIVE_MAX_ENTRIES` | 100000 |
| `GSV_ACCOUNT_REVOKE_TIMEOUT_SECS` | 10 秒 |
| `GSV_OPENAI_MAX_BODY_BYTES` | 1048576（1 MiB） |
| `GSV_OPENAI_MAX_INPUT_CHARS` | 4096 字符 |
| `GSV_OPENAI_BUSY_TIMEOUT_SECS` | 120 秒 |
| `GSV_LEGACY_AUTH_BODY_BYTES` | 4096 字节 |
| `GSV_LEGACY_BROWSER_WAIT_SECONDS` | 120 秒 |
| `GSV_LEGACY_BROWSER_POLL_SECONDS` | 0.1 秒 |

无效、零值使用默认值。Gradio 的 `GSV_LEGACY_TOKEN` 和 `GSV_LEGACY_AUTH_MESSAGE` 为原生启动器的内部交接变量，不是需要维护者保存的配置。

## 新语言键

以下七个保留键在八种语言中均填入中文原文，未翻译。原十个键中的三个 OpenAI 凭据专用键已由 v1d 移除。复用既有复制完成及解压错误键。

| 键 | 中文占位值 |
| --- | --- |
| `s.archiveLimitExceeded` | 归档超过已配置的解压限制，请检查归档或调整本机限制。 |
| `s.archiveEntryInvalid` | 归档包含不支持的条目或重复路径。 |
| `s.legacyAccessRequired` | 此页面需要本次启动的访问凭据，请从应用中重新打开。 |
| `s.openaiHostRejected` | 仅允许本机地址访问此接口。 |
| `s.openaiJsonRequired` | 请求类型必须为 application/json。 |
| `s.openaiInputTooLong` | 输入文本超过已配置的长度限制。 |
| `s.openaiBodyTooLarge` | 请求体超过已配置的大小限制或无法读取。 |

## 验证

- Rust 全量测试最终串行执行：385 通过，0 失败，2 项既有忽略。覆盖 Host/重复头、Bearer、JSON 类型、读体前拒绝、凭据保存失败、撤销顺序和网络/HTTP 失败、伪造 ZIP 大小、压缩炸弹、累计/单条目/数量限制、筛选、清理和正常 Runtime 替换。首次完整并行测试 381 通过；随后一轮既有 `independent_downloads_use_the_shared_runtime_concurrently` 在非阻塞 socket 读取出现 Windows 10035；最终串行全量通过。重编译曾遇到 `LNK1104` 无法打开测试可执行文件；确认无遗留测试/编译进程后，原目录重试通过。
- Rust 全部可执行文件构建：`cargo build --bins` 通过，生成主程序、MCP 和 catalog-check。
- Python 最终全量 68 项通过；其中 Gradio 9 项专项也单独通过。Gradio 专项包含真实配置、预测、队列和 SSE，凭据片段交接、旧凭据拒绝、WebSocket、重复 Host、Origin、体积限制及负载重复应用。测试为 Gradio 4.44 的默认事件循环初始化建立独立夹具。
- `node --test scripts/test_signed_update.mjs`：1 项通过，测试发布者字段绑定及文件篡改拒绝。
- `python -W ignore scripts/prepare_engine_payload.py --check`：通过，五个入口均有认证保护，v1 checkpoint 规则仍通过。
- `npm run build`：通过，包含 ESLint、TypeScript、语言键、设计规则和 Vite。保留既有 `CommunityAuthorProfileActions.tsx` 的 effect ref 警告及打包体积警告。
- `npm test -- --reporter=dot`：198 通过、2 失败。新增 API 密钥显示/复制及关闭时隐藏的 2 项通过。失败与父提交的 v1 报告一致：`diagnostics.test.tsx` 的 legacy/boot 语言目录漂移；`PlazaPage.test.tsx` 以中文断言英文页面。未修改这些无关问题。
- `git diff --check`（按 CRLF 规则）：通过；构建、日志、暂存验证目录均在既有忽略规则内。检查证据保存在 `data/security-v1b/`，Rust target 为项目内的 `app/src-tauri/target/security-v1`。

Rust 命令从仓库根执行，共用参数为 `--locked --offline -j 1 --target x86_64-pc-windows-msvc --target-dir app/src-tauri/target/security-v1 --manifest-path app/src-tauri/Cargo.toml`；最终测试使用 `cargo test --lib` 并在末尾加 `-- --test-threads=1`，构建使用 `cargo build --bins`。Python 使用 `data/dev-root/Runtime/python.exe -W ignore -m unittest discover -s scripts -p 'test_*.py'`，`PYTHONPATH` 指向 `app/src-tauri/engine-payload`，并关闭字节码写入。

## 迁移、交付与未执行项

没有数据库迁移。v1d 启动时自动删除当前实例的旧 OpenAI keyring 项，缺失时正常继续；现有客户端保留原设置，无新增操作。Gradio 凭据只在当前进程有效。离线退出只能保证本机凭据清除，不能保证云端撤销已完成。

所有者后续须使用完整安装包交付，按正常流程升版本；保留 v1 的签名 secrets、签名清单与最低版本校验。CI 准备负载后运行 `prepare_engine_payload.py --check`；带完整 Runtime 的验证环境运行 Python/Gradio 测试。正式交付前使用 CPU/NVIDIA 包确认独立 Runtime 预算，在 Windows 中检查真实 Gradio 五个界面和 OpenAI 客户端连接，并在测试账户服务确认 refresh token 撤销。维护者按 `docs/release.md` 设置 `CNB_TOKEN`，随后自行执行正式发布步骤。

未执行生产 API、实际账户撤销、正式发布/部署、GPU 合成/训练、完整 Runtime 重装、五个重模型界面的人工浏览器验收，以及从真实桌面启用 API 的系统凭据库验收。自动测试验证了实际 Gradio 挂载、队列和 SSE，以及凭据读取/保存失败的拒绝逻辑，但不代替这些验收。通用 ZIP 合并到已有目录时，后续文件系统写入故障仍可能造成部分合入；归档解析/预算失败在合入前拒绝。应用重启后，先前独立存活的 Gradio 进程不会被新应用实例接管，必要时关闭旧界面进程再启动。
