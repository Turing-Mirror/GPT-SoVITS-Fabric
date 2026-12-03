# GPT-SoVITS Fabric 真实客户端测试 v1 报告

日期：2026-12-03。执行 `real-client-test-v1.md` 的 GPT-SoVITS-Fabric 部分及其引用的 v1 公共规则。分支保持 `Neptune`，起始提交为 `455dc6c8098842c733ae2be3a96d3f553d79f67e`，起始工作区干净。仅新增本报告，没有修改产品代码、依赖、语言包或其他仓库，提交但不推送。

## 结论

SillyTavern 的真实聊天消息朗读、OpenAI SDK 普通调用与 `with_streaming_response`、curl 无认证调用，以及保留旧认证值的客户端均取得真实合成音频。SillyTavern 重启后使用已保存设置再次朗读成功，未添加 Fabric 密钥配置步骤。八份音频均通过完整解码，源文件均为 32 kHz 单声道 MP3。Host、JSON 类型和外部预检的负面检查符合预期。未发现需要修改 GSV 的兼容性缺陷。

两项客户端自身限制不能报告为通过：SillyTavern 1.19.1 的 OpenAI Compatible provider 不请求远端声音目录；OpenAI SDK 3.63.0 的普通构造器在缺少或使用空凭据时于本地报错。下面分别记录实际行为，没有修改第三方代码来掩盖差异。

## 环境与固定版本

| 项目 | 实际版本或标识 |
| --- | --- |
| GSV | Neptune 1.0.10，提交 `455dc6c`，当前已构建可执行文件 |
| 可执行文件 SHA-256 | `1ca804d9b5b4dfa47f37baeb0b3a373bf3384896e9657062f8b19639c744ca2b`，测试前后相同 |
| SillyTavern | [1.19.1](https://github.com/SillyTavern/SillyTavern/releases/tag/1.19.1)，提交 `82b64a45c34facbc98ff4b9f33c067d3ccab6a17` |
| OpenAI Python SDK | [3.63.0](https://github.com/openai/openai-python/releases/tag/v3.63.0)，独立 Python 3.13.3 venv |
| Playwright / 浏览器 | 1.65.2 / Chrome Headless Shell 159.0.8154.6，构建 1255 |
| Node.js | 24.21.0 |
| curl | 8.12.1，Windows Schannel 构建 |
| GSV Runtime Python | 3.12.10，既有开发运行环境 |
| 音频校验工具 | Runtime 随包 FFmpeg/ffprobe，`2022-04-07-git-607ecc27ed-full_build-www.gyan.dev` |

SillyTavern 和 SDK 的最新正式版在执行时同时核对了官方 GitHub 发布记录；SDK 版本另与 PyPI 核对。SillyTavern 使用该 tag 的锁文件安装，SDK 固定 `openai==3.63.0`，Playwright 固定 `playwright@1.65.2`。依赖锁定及安装版本证据保存在 `data/client-test-v1/versions.json`、`python-freeze.txt`、工具自身的 lock 文件中。没有全局安装。

## 测试准备

1. 将第三方客户端、独立 SDK venv、Playwright 及其浏览器全部安装到已被 `data/` 规则忽略的 `data/client-test-v1/`。npm、pip 缓存也使用该目录。
2. 使用 `scripts/dev_root.py` 同步当前负载，保留既有 Runtime、底模和用户角色。按字节备份 `data/dev-root/User_Data/app_config.json`，临时设置 `openai_api_enabled=true`、`openai_api_port=9881`。
3. 以 `Start-Process -WindowStyle Hidden` 启动当前 `app/src-tauri/target/security-v1/x86_64-pc-windows-msvc/debug/gpt-sovits-fabric.exe`，参数为 `--headless --product-root F:\Dev\Turing-Mirror\GPT-SoVITS-Fabric\data\dev-root`。服务地址为 `http://127.0.0.1:9881/v1`。原生窗口日志记录 `about:blank` 和 `可见=false`。账户、社区地址在该测试子进程中指向本机未开放端口。
4. SillyTavern 只监听 `127.0.0.1:18081`，配置及启动参数均禁用自动打开浏览器；关闭第三方模型自动下载。Playwright 使用 `headless: true` 和 `--mute-audio`，不创建可见浏览器，不从扬声器播放音频。
5. 无认证 `GET /v1/audio/voices` 返回 HTTP 200，角色为 `alice_test`、`alice_v5`、`amitaro`、`tsukuyomi`。实际合成使用已有 `alice_test`（v2ProPlus）及其原参考资料，没有下载模型或替换推理实现。

## 1. SillyTavern 聊天消息朗读

**朗读及保存设置复跑通过；远端声音列表子项不受该 provider 支持。**

实际操作均由 headless Playwright 驱动正常页面完成：

1. 完成新安装的默认 persona 向导，名称为 `Client Test`。
2. 打开 Extensions → TTS，选择 `OpenAI Compatible`。Provider Endpoint 填完整语音地址 `http://127.0.0.1:9881/v1/audio/speech`；保留默认模型 `tts-1`、速度 1 和未设置的 API Key。
3. 将已查询的 GSV 角色 ID 填入该 provider 原有的 Available Voices 字段，Reload 后在声音映射下拉框选择 `alice_test`；启用 TTS 和用户消息朗读，关闭自动朗读，使本次触发可明确归属。
4. 在聊天输入框通过正常 `/send` 命令加入消息“こんにちは。これは音声の接続テストです。”，点击发送，再通过该消息的 Message Actions → Narrate 触发朗读。没有连接外部 LLM 或直接调用 provider 方法代替聊天流程。
5. 保存浏览器实际收到的 `/api/openai/custom/generate-voice` 音频响应，执行 Web Audio 解码，并检查 SillyTavern 自身的 `tts_audio` 元素。
6. 重启测试 GSV 和 SillyTavern，重新打开持久化浏览器资料；不重填、切换或保存 TTS 配置，再通过聊天消息 Narrate 复跑。

| 运行 | HTTP / 类型 | 文件 | 字节 | ffprobe 源时长 / 采样率 | 浏览器结果 |
| --- | --- | --- | ---: | --- | --- |
| 首次朗读 | 200 / `audio/mpeg` | `sillytavern-first-narration.mp3` | 61677 | 3.816 秒 / 32000 Hz | 解码 3.780 秒，`readyState=4`，无媒体错误 |
| 已保存设置复跑 | 200 / `audio/mpeg` | `sillytavern-narration.mp3` | 67437 | 4.176 秒 / 32000 Hz | 解码 4.140 秒，`readyState=4`，无媒体错误 |

两次设置检查均为 `key_configured=false`；复跑记录 `reused_saved_settings=true`。Web Audio 的上下文输出为 48000 Hz，源文件实际采样率仍为 32000 Hz；MP3 帧填充使容器时长略长于浏览器解码时长。

### 实际请求记录

两次浏览器朗读均为：浏览器向 SillyTavern `POST /api/openai/custom/generate-voice`，请求 `Content-Type: application/json`，包含同源 Cookie 与 CSRF 头，值均脱敏。JSON 字段为 `provider_endpoint`、`model`、`input`、`voice`、`response_format: "mp3"`、`speed: 1`。浏览器的完整请求/响应头与正文记录在 `sillytavern-browser-wire.json`。

SillyTavern 后端向 GSV 共发送两次 `POST /v1/audio/speech`，均返回 200。使用外部 Node preload 包装原 `http.request`，只观察原请求和响应，不改写请求、认证、正文或返回数据；复跑记录了最终序列化 HTTP 头。第三方源文件保持 tag 原样。

| GSV 收到的请求头 | 实际值 |
| --- | --- |
| `Host` | `127.0.0.1:9881` |
| `Content-Type` | `application/json` |
| `Content-Length` | `143` |
| `Authorization` | `Bearer <脱敏>`；记录确认认证值为空，来自 SillyTavern 默认行为 |
| `Accept` | `*/*` |
| `Accept-Encoding` | `gzip, deflate, br` |
| `User-Agent` | `node-fetch` |
| `Connection` | `close` |

GSV 没有收到浏览器的 Origin、Cookie 或 CSRF 头；SillyTavern 的本机后端负责转发。逐次方法、路径、脱敏头、状态和响应类型位于 `sillytavern-wire.jsonl`。

**声音目录差异：**该版本的 [provider 源码](https://github.com/SillyTavern/SillyTavern/blob/82b64a45c34facbc98ff4b9f33c067d3ccab6a17/public/scripts/extensions/tts/openai-compatible.js) 中，`fetchTtsVoiceObjects()` 只将 `settings.available_voices` 映射为对象；Refresh 也不会请求远端目录。实际抓取同样没有出现向 GSV 获取声音的请求。因此无法按卡证明“该客户端从服务端获取声音列表”；本次通过其原设置字段选择真实角色后验证了完整朗读。未修改 SillyTavern 或给 GSV 增加一个无人调用的接口来替代此限制。

## 2. 官方 OpenAI Python SDK

真实 SDK 普通调用使用 `client.audio.speech.create(model="tts-1", voice="alice_test", input=测试文本, response_format="mp3")`，保存返回内容；流式包装使用 `with client.audio.speech.with_streaming_response.create(...) as response: response.stream_to_file(...)`。所有地址均明确指向本机 GSV。

| 用例 | 实际参数或行为 | 结果 | 文件字节 / 源时长 |
| --- | --- | --- | --- |
| dummy key | 构造器传测试占位 key | 200，`audio/mpeg`，完整解码通过 | 64557 / 3.996 秒 |
| 实际无 Authorization | 为满足 SDK 构造器传测试占位值，调用的 `extra_headers={"Authorization": openai.omit}` | 抓取确认无 Authorization；200，完整解码通过 | 77229 / 4.788 秒 |
| `with_streaming_response` + dummy | 原 SDK 流式响应包装及文件写入 | 200，完整解码通过 | 61677 / 3.816 秒 |
| `with_streaming_response` + 无 Authorization | 同上，并以公开的 `openai.omit` 移除请求头 | 抓取确认无 Authorization；200，完整解码通过 | 63405 / 3.924 秒 |
| 完全不提供 key | 清除测试子进程的 OpenAI 凭据环境变量，普通 `OpenAI(base_url=...)` | **未通过：SDK 构造器本地拒绝，HTTP 请求数为 0** | 无音频 |
| `api_key=""` | 同样清除凭据环境变量 | **未通过：同上，HTTP 请求数为 0** | 无音频 |

所有成功音频均为 MP3、32000 Hz、单声道。SDK 本地错误原文为 `Missing credentials. Please pass an ...`，完整固定错误文本记录于 `sdk-results.json`。这是 SDK 3.63.0 的构造器校验；不能据此改称 Fabric 拒绝无密钥请求，也不能把省略请求头的成功用例称为“未传构造器凭据也成功”。未使用私有参数绕过构造器，未修改 SDK。

真实 HTTP 记录位于 `sdk-wire.jsonl`：成功用例均为 `POST /v1/audio/speech`、`Content-Type: application/json`、`Accept: application/octet-stream`、`User-Agent: OpenAI/Python 3.63.0`；认证头按上述用例存在或完全缺失，存在时值脱敏。SDK 流式包装的通过表示该客户端可读取响应并保存文件，不代表 GSV 在推理过程中增量发送音频。

## 3. curl 无 Authorization

**通过。**curl 8.12.1 使用以下形式，仅指定 JSON 类型，不指定认证：

```powershell
curl.exe --noproxy '*' --silent --show-error --max-time 300 `
  --header 'Content-Type: application/json' `
  --data-binary '@data/client-test-v1/curl-speech.json' `
  http://127.0.0.1:9881/v1/audio/speech `
  --output data/client-test-v1/curl-speech.mp3
```

正文包含 `model: tts-1`、`voice: alice_test`、上述日文文本、`response_format: mp3`、`speed: 1`。响应 HTTP 200，`audio/mpeg`，59373 字节，冷启动耗时 29.808 秒；ffprobe 为 3.672 秒、32000 Hz、单声道，FFmpeg 完整解码退出码 0。响应头与耗时保存在 `curl-speech.headers.txt`、`curl-result.txt`。

## 4. 负面检查

**全部符合预期。**对同一真实运行服务使用 Python 标准 HTTP 客户端，保留原始状态、响应头和正文：

| 请求 | 结果 |
| --- | --- |
| `GET /v1/models`，`Host: foreign.example` | 403，`host_rejected` |
| `POST /v1/audio/speech`，无 Content-Type | 415，`content_type_rejected` |
| 同一路径，`Content-Type: text/plain` | 415，`content_type_rejected` |
| `OPTIONS /v1/audio/speech`，`Origin: https://example.com`，申请 POST 及 content-type/authorization | 204，空正文，**没有 `Access-Control-Allow-Origin`**，浏览器不能取得跨源许可 |

证据：`negative-results.json`。外部预检的 HTTP 204 本身不等于 CORS 授权；本项以缺少 allow-origin 为通过条件。

## 5. 旧密钥状态迁移与原客户端配置

**通过。**以 keyring 4.2.0 v1 的真实 Windows 凭据后端建立旧状态：旧服务名 `TuringMirror.GPTSoVITSFabric.OpenAI`，账户使用旧实现的“规范化产品根、转小写、SHA-256 十六进制”算法，仅写入测试占位凭据。接口配置为启用、端口 9881。没有枚举其他凭据或输出凭据值。

首次启动及重复迁移均记录 `legacy_entry=seeded` → 当前构建 `--headless` 启动 → `legacy_entry=missing`。复测前保存使用同一个旧认证值的 SDK 客户端配置文件，然后启动 GSV，不修改客户端配置，执行真实语音请求：200、`audio/mpeg`、63981 字节，3.960 秒、32000 Hz、单声道，完整解码通过。客户端配置前后 SHA-256 均为 `f3bb255ffe5cefb412f66960f2f274f167f35cf35bbbb3c844c49250868e1d0e`。

这是按旧实现建立的真实配置和凭据库状态，没有运行旧可执行文件。既证明当前启动会删除旧项，也证明客户端继续发送原值仍可工作；不能将其表述为完整旧版本安装包升级验收。证据：`migration-before.log`、`migration-after.log`、`migration-restart-before.log`、`migration-restart-after.log`、`legacy-profile-before.json`、`legacy-client-result.json`。

## 回归、证据与清理

- Rust 全量串行测试：389 通过、0 失败、2 项既有忽略，OpenAI 模块 22 项均通过。使用项目内 `app/src-tauri/target/security-v1`，命令为 `cargo test --locked --offline --lib -j 1 --target x86_64-pc-windows-msvc --target-dir app/src-tauri/target/security-v1 --manifest-path app/src-tauri/Cargo.toml -- --test-threads=1`。
- Python 全量：Runtime Python 执行 `-W ignore -m unittest discover -s scripts -p 'test_*.py'`，72 项通过；`PYTHONPATH` 指向当前 engine-payload，并关闭字节码写入。
- 前端 `npm test -- --reporter=dot`：首次 198 通过、3 失败，其中额外出现 `RoleAssetsDialog.test.tsx:232` 找不到按钮；因这项新出现的失败，完整复跑一次，最终为 199 通过、2 失败，RoleAssetsDialog 通过。最终两项与 v1d 报告相同：诊断 legacy/boot 语言目录漂移、PlazaPage 中英文断言。没有修改这些无关问题，也没有把首次结果删除。
- `npm run build`：通过，保留既有 effect ref 与打包体积警告。`prepare_engine_payload.py --check` 通过；`node --test scripts/test_signed_update.mjs` 为 1 项通过。未改动原生代码，使用的当前可执行文件测试前后哈希一致，没有再次重建相同原生程序。
- 八份音频均执行 ffprobe 和 `ffmpeg -nostdin -v error -i <文件> -f null -`，解码退出码全部为 0。文件 SHA-256、字节数、源时长和采样信息保存在 `audio-results.json`；浏览器状态、截图、SDK 请求、负面响应和运行日志均位于 `data/client-test-v1/`，已确认整目录及 Rust target 被忽略。
- 每次 Playwright 都在 finally 中关闭浏览器。结束时按已验证的专属 PID 停止两轮 GSV、SillyTavern 及其 worker/WebView 子进程；等待异步退出后复查，无本次进程或测试浏览器存活，9881 和 18081 均无监听。原有 RVC 进程未结束。
- 开发配置按备份的原字节恢复，SHA-256 为 `139d4264d6569e41087ca8bf8750073d93cdfec608940e83fa9112033541a387`；最终旧测试凭据缺失。清理证据为 `cleanup-owned-processes.json`、`cleanup-survivors.json`（空数组）、`cleanup-result.json`。

## 变更、交付与未完成项

唯一受 Git 管理的变更为本报告。没有新增产品配置、限制、默认值、语言键、数据库迁移、CI 或发布步骤；无需为本报告发布软件更新。此次没有可提交的产品修复，现有 v1d 交付流程继续适用。

未推送、部署、发布或调用生产业务服务。音频只做文件和静音浏览器校验，未通过扬声器人工听音。未执行旧完整安装包到新完整安装包的安装升级。任务卡中的“由 SillyTavern provider 获取远端声音目录”和“普通 SDK 构造器完全无凭据”两项受上述客户端实现限制，已明确列为未完成的原始形式；其余规定的真实接口与音频检查已执行。
