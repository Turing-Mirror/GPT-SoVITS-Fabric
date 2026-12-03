# GPT-SoVITS Fabric 安全兼容性修复 v1d 报告

日期：2026-12-03。仅执行 `security-fixes-v1d.md` 的 GPT-SoVITS-Fabric 部分，遵循其引用的 v1 公共规则。起点为 `174b571`，分支保持 `Neptune`，起始工作区干净。仅修改本仓库，提交但不推送，不部署、不发布、不操作生产服务。

## 修改与设计

本机 OpenAI 兼容接口恢复原客户端兼容性：不校验 Authorization，缺少、空值、任意 Bearer、其他认证方案及重复 Authorization 均不触发认证拒绝。原接口地址、启用状态、端口和语音请求格式保持不变。已配置客户端无需获取凭据、修改配置或新增操作。

移除 API 密钥创建、读取和保存、内存缓存、状态返回字段，以及设置中的密钥展示和复制行。原开关、地址复制、端口、MCP 与文档入口保留，未改动其他布局。移除不再使用的直接 `subtle` 依赖；其传递依赖及账户功能使用的 `keyring` 保留，没有升级依赖版本。

服务仍只绑定 `127.0.0.1`。唯一 Host 的解析与回环判断函数保持原样；语音 POST 仍要求唯一的 `Content-Type: application/json`，允许 charset 参数。Host 不合格返回 403，非 JSON 语音请求返回 415，两项均在读取请求体前拒绝。

OPTIONS 仍返回不含数据的 204，不读取角色或合成。CORS 只反射规范序列化的 HTTP(S) 回环网页源：`localhost`、`127.0.0.1`、`[::1]`，沿用原有端口兼容性。外部域名、局域网地址、`null`、非 HTTP(S)、含用户信息或路径/查询/片段的伪 Origin，以及重复 Origin，均不返回 `Access-Control-Allow-Origin` 或允许请求头。允许的本机源仍可声明 `Authorization, Content-Type`，避免已有客户端因保留占位认证头而失败。未增加通配来源。

核对了 [SillyTavern 当前 release 分支的 OpenAI-compatible TTS provider](https://raw.githubusercontent.com/SillyTavern/SillyTavern/refs/heads/release/public/scripts/extensions/tts/openai-compatible.js)。兼容性结论来自接口回归及源码核对，未将其视为真实 SillyTavern 联调验收。

## 修改文件

共 19 个文件：

- `app/src-tauri/src/openai_api.rs`：取消认证、清理旧凭据、保留 Host/JSON 检查、限制 CORS，更新 HTTP 和迁移测试。
- `app/src-tauri/Cargo.toml`、`Cargo.lock`：移除直接 `subtle` 依赖。
- `app/src/components/ApiSection.tsx`、`ApiSection.test.tsx`：移除凭据行，验证原地址复制和启用操作。
- `app/i18n/locales/{zh-CN,zh-TW,en-US,ja-JP,ko-KR,es-ES,fr-FR,ru-RU}.json`：删除三个凭据专用键。
- `docs/api-v1.md`、`docs/lan-web-v1.md`、`docs/release.md`：删除新增凭据步骤，说明现行接口行为。
- `docs/codex/security-fixes-v1b-report.md`、`security-fixes-v1c-report.md`、本报告：标注后续更正并更新交付说明；保留历史测试结果。

## 配置、语言键与迁移

没有新增配置、限制、默认值或数据库迁移。启用状态和默认端口 9881 继续使用原配置；既有请求体、输入长度和等待预算未改动。

没有新增语言键或翻译。八种语言均删除 `s.openaiAuthRequired`、`s.openaiApiKey`、`s.openaiCopyKey`，合计删除 24 个条目；Host、JSON 及其他错误键保留。

应用启动时自动清理当前实例的旧 OpenAI keyring 项，即使接口未启用也会执行。精确沿用 v1b 的服务名 `TuringMirror.GPTSoVITSFabric.OpenAI` 和账户算法：规范化实例根路径、转小写、计算 SHA-256 后编码为十六进制。只删除该项，不枚举或读取其他凭据，不影响账户登录及其他实例。`NoEntry` 作为成功处理；其他凭据库或路径错误仅记录固定原因，接口继续启动，下次应用启动再次尝试，不新增用户步骤。

删除语义核对了 [keyring 4.2 的 Entry 文档](https://docs.rs/keyring/4.2.0/keyring/v1/struct.Entry.html) 和 [NoEntry 错误定义](https://docs.rs/keyring/4.2.0/keyring/v1/enum.Error.html)。Windows 测试使用两个独立临时实例的虚拟凭据验证实际删除和实例隔离，并在结束时清理夹具；没有读取或输出真实用户凭据。

## 验证

- Rust 全量串行测试：389 通过、0 失败、2 项既有忽略（实际下载链和桌面 WebView2）。22 项 OpenAI 模块测试全部通过，覆盖无/任意/重复 Authorization、外部 Host、非 JSON POST、无实际请求体时立即拒绝、外部及重复 Origin 的预检，以及真实 Windows 凭据删除、重复删除和其他实例隔离。
- Rust 全部可执行文件构建：通过，生成主程序、MCP 和 catalog-check。
- `npm test -- --reporter=dot`：199 通过、2 失败。修改后的 API 设置两项通过。失败与 v1c 报告一致：`src/lib/diagnostics.test.tsx` 的 legacy/boot 诊断语言目录漂移；`src/pages/PlazaPage.test.tsx` 用中文断言英文页面。未修改这两项无关问题。
- `npm run build`：通过，包含 ESLint、TypeScript、语言键、设计规则和 Vite；保留既有 `CommunityAuthorProfileActions.tsx` effect ref 警告及打包体积警告。
- Python 全量：72 项通过，包含受限 checkpoint、真实 CPU Lightning 续训、Gradio 和归档等既有回归。
- `python -W ignore scripts/prepare_engine_payload.py --check`：通过。
- `node --test scripts/test_signed_update.mjs`：1 项通过。
- `git diff --check`（按 CRLF 规则）：通过。日志位于已忽略的 `data/security-v1d/`，Rust target 位于项目内的 `app/src-tauri/target/security-v1`，构建产物沿用既有忽略规则。

Rust 命令从仓库根执行，共用参数为 `--locked --offline -j 1 --target x86_64-pc-windows-msvc --target-dir app/src-tauri/target/security-v1 --manifest-path app/src-tauri/Cargo.toml`；测试使用 `cargo test --lib` 并加 `-- --test-threads=1`，构建使用 `cargo build --bins`。前端命令从 `app/` 执行。Python 使用 `data/dev-root/Runtime/python.exe -W ignore -m unittest discover -s scripts -p 'test_*.py'`，`PYTHONPATH` 指向 `app/src-tauri/engine-payload`，关闭字节码写入。

## 交付与未执行项

所有者按正常版本和签名流程使用完整安装包交付原生程序及对应前端，沿用既有 CI 与发布 secrets；准备负载后继续执行 `prepare_engine_payload.py --check`。本次不增加 CI 配置、凭据配置或用户迁移步骤。客户端保留原地址和设置即可，旧 API 凭据由应用自动清理。

未执行推送、发布、部署、生产服务请求、真实 SillyTavern 人工联调、桌面窗口人工验收或 GPU 语音合成。HTTP 回归运行真实本机网络服务，音频生成使用测试实现；它验证接口、请求检查、CORS 和清理行为，不代替真实模型合成验收。未修改其他仓库或重新实施先前任务中的 LAN TLS。
