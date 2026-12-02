# 后台硬编码文案提取报告

任务卡：`backend-hardcoded-text.md`。分支：`Neptune`。所有新增键均使用中文原文，不进行翻译。

## 文件用途与处理

先核对任务卡列出的全部 Rust 文件和四个 Python worker，再修改文案。

| 文件 | 用途与处理 |
| --- | --- |
| `community_account.rs` | 原生浏览器 OIDC 登录、系统凭据和账号状态。提取中文错误、默认昵称、登录完成页标题及正文；HTML 插入语言包文本时转义文本字符。 |
| `gsv_cpp.rs` | Vulkan 资源安装和请求验证。复用现有 `msg.synth.*`，移除重复中文兜底；机器错误码保持不变。 |
| `synth.rs` | 管理合成 worker、请求和事件。无效引擎错误复用 `msg.synth.backend_invalid`；Vulkan 错误及诊断证据使用同一条本地化文案。 |
| `download.rs` | 下载和重试判定。`已取消` 用来匹配已有错误输入，不是输出文案，保留。 |
| `separate.rs` | 分离 worker 协议和进度。错误详情改用 `s.labelWithDetail` 的 `{v0}`、`{v1}`。 |
| `engine_assets.rs` | 安装引擎资源、报告缺失项目。列表连接符改用 `s.listSep`。 |
| `selfcheck.rs` | 生成用户可见的自检结果和证据。缺失资源的标题、证据均使用 `s.listSep`。 |
| `shell_extras.rs` | 托盘、诊断包及诊断摘要。用户目录占位符改用语言键，显卡列表使用 `s.listSep`。 |
| `annot.rs` | 读写 `wav\|speaker\|lang\|text` 标注格式。`｜` 用于转义字段内的分隔符，不随界面语言变化，保留。 |
| `local_api.rs` | 生成本机能力 Manifest 和输入 JSON Schema。提取中文标题、说明及参数标签，复用 11 个已有参数标签键；协议 ID、属性名、枚举和验证约束保持原样。 |
| `lan/mod.rs` | 局域网监听和防火墙检查。最终扫描确认两条中文提示通过 `status.error` 显示在“其他”页，提取为带参数的语言键。 |
| `lib.rs` | 程序启动入口。读取已保存语言的时机提前至 Manifest 导出及 API 登记之前。 |
| `app/i18n/locales/*.json` | 八个语言包各新增 54 个 `s.*` 键；已有译文保持原样。 |

本机接口文字的流向已核对：`local_api::manifest()` → `app.manifest` / `--print-api-manifest` / 安装登记；协议库的 MCP `tools/list` 将 `inputSchema` 原样提供给客户端。因此 Schema 的中文标题和参数标签属于面向调用方的展示信息，并非协议标识符。这里没有独立的 OpenAPI 页面。JSON Schema 对标题和说明的定义参见[官方说明](https://json-schema.org/understanding-json-schema/reference/annotations)。

语言包已有 `s.clauseSep`（中文值为“，”），但没有“、”的列表分隔键，因此新增 `s.listSep`。Vulkan 和无效引擎直接使用已有 `msg.synth.*`；分离详情复用 `s.labelWithDetail`。

## 新增键（54 个）

键名 | 中文
--- | ---
s.accountHttpsRequired | 账号地址必须使用 HTTPS。
s.accountUrlInvalid | 账号地址无效。
s.accountCredentialStoreUnavailable | 无法访问系统凭据存储。
s.accountSessionInvalid | 登录记录已失效。
s.accountSessionReadFailed | 无法读取登录记录。
s.accountSessionSaveFailed | 无法保存登录记录。
s.accountUnavailable | 无法连接账号服务。
s.accountLoginPending | 请完成已打开的登录页面。
s.accountBrowserFailed | 无法打开浏览器。
s.accountLoginTimeout | 登录已超时，请重试。
s.accountIssuerMismatch | 登录来源不匹配。
s.accountLoginDeclined | 登录已取消。
s.accountLoginFailed | 无法完成登录。
s.accountIdentityMissing | 账号服务未返回身份信息。
s.accountIdentityInvalid | 身份验证失败。
s.accountInfoFailed | 无法读取账号信息。
s.accountDefaultName | 图灵镜用户
s.accountRefreshMissing | 账号服务未返回登录凭据。
s.accountLoginTitle | 图灵镜账号
s.accountLoginComplete | 登录完成，可以返回应用。
s.accountRefreshFailed | 无法更新登录状态。
s.accountSessionRemoveFailed | 无法移除登录记录。
s.apiCharactersTitle | 本机角色
s.apiCharactersDescription | 查看已安装的角色和参考音频。
s.apiSynthesizeTitle | 合成语音
s.apiSynthesizeDescription | 使用所选角色与参考音频合成语音。
s.apiInputAudio | 输入音频
s.apiVoiceModel | 音色模型
s.apiIndexFile | 索引文件
s.apiPitch | 音高
s.apiPitchMethod | 音高提取方法
s.apiIndexRate | 索引比例
s.apiProtect | 清辅音保护
s.apiRmsMixRate | 响度包络比例
s.apiOutputFormat | 输出格式
s.apiTracks | 音轨
s.apiAudioFile | 音频文件
s.apiGainDb | 增益（dB）
s.apiOffsetMs | 偏移（毫秒）
s.apiSampleRate | 采样率
s.apiChannels | 声道
s.apiLimiter | 限制峰值
s.apiSynthesisText | 合成文本
s.apiReferenceLanguage | 参考语言
s.apiTopK | 候选数量
s.apiTopP | 采样范围
s.apiTemperature | 采样温度
s.apiRepetitionPenalty | 重复惩罚
s.apiTextSplitMethod | 切句方式
s.apiFragmentInterval | 句间间隔
s.listSep | 、
s.diagnosticsUserDirectory | <用户目录>
s.lanListenFailed | 无法监听 {address}:{port}：{error}
s.lanFirewallHint | 未确认 Windows 防火墙允许 TCP {port} 入站。请在防火墙中允许本程序通过专用网络。

## Python 消息核对

扫描了载荷中的 Python `message`、`error`、`detail` 赋值和字典，并检查四个 worker 的发送函数及 Rust 接收路径。没有发现尚未编码的固定中文消息。Python 文件未修改，也没有新增 `msg.*` 键。

下列每条均按任务卡保留：

| 文件与原文 | 现有语言码或原因 |
| --- | --- |
| `synth_worker.py`：load 缺参数 | `msg.synth.bad_request`；`emit()` 自动把 `code` 转成 `message_code`。 |
| `synth_worker.py`：模型权重校验失败 | `msg.synth.load_failed`。 |
| `synth_worker.py`：引擎初始化失败 | `msg.synth.init_failed`。 |
| `synth_worker.py`：模型加载失败 | `msg.synth.load_failed`。 |
| `synth_worker.py`：显存不足（加载、合成两处） | `msg.synth.oom`。 |
| `synth_worker.py`：文本为空 | `msg.synth.bad_request`。 |
| `synth_worker.py`：尚未加载角色 | `msg.synth.not_loaded`。 |
| `synth_worker.py`：参考音频时长不在 3–10 秒内 | `msg.synth.ref_length`。 |
| `synth_worker.py`：合成失败 | `msg.synth.synth_failed`。 |
| `synth_worker.py`：已取消 | `msg.synth.cancelled`。 |
| `synth_worker.py`：没有产出任何音频 | `msg.synth.empty`。 |
| `synth_worker.py`：写入音频失败 | `msg.synth.write_failed`。 |
| `gsv_cpp_worker.py`：请先补全推理资源。 | `msg.synth.vulkan_resources_missing`。 |
| `gsv_cpp_worker.py`：未检测到 Vulkan 显卡。 | `msg.synth.vulkan_unavailable`。 |
| `gsv_cpp_worker.py`：无法准备此角色的 Vulkan 模型。（两处） | `msg.synth.vulkan_model_failed`。 |
| `gsv_cpp_worker.py`：Vulkan 引擎未就绪。（异常及兜底两处） | `msg.synth.vulkan_unavailable`。 |
| `gsv_cpp_worker.py`：无法读取参考音频。 | `msg.synth.vulkan_reference_failed`。 |
| `gsv_cpp_worker.py`：参考音频时长不在 3–10 秒内。 | `msg.synth.ref_length`。 |
| `gsv_cpp_worker.py`：已取消。 | `msg.synth.cancelled`。 |
| `gsv_cpp_worker.py`：Vulkan 合成失败。 | `msg.synth.vulkan_synth_failed`。 |
| `separate_worker.py`：缺请求文件参数 | `msg.sep.no_request`。 |
| `separate_worker.py`：无法读取请求文件：{error} | `msg.sep.bad_request`，附 `message_params.error`。 |
| `separate_worker.py`：模型 / 输入 / 输出 都不能为空 | `msg.sep.empty_fields`。 |
| `separate_worker.py`：分离失败，详见日志 | `msg.sep.failed`。 |
| `train_worker.py`：阶段进度与可预期失败 | `say()`、`Fail` 和错误出口已有 `msg.train.*`，没有固定中文输出句子。 |

以下动态内容保留原样，不根据文字猜测消息码：

- `separate_worker.py::on_progress` 转发 PyMSS 进度。已检查回调来源，固定提示是英文，其他内容为运行数据。
- 分离错误的 `detail`、合成错误的 `detail` / `traceback` 保留原始异常信息。带 `message_code` 的主文案照常查语言包。
- `synth_worker.py` 的解析/最外层异常及 `train_worker.py --prepare` 的意外异常仍转发 `str(exc)`；它们不是固定中文句子，不为任意第三方异常猜测中文文案或语言码。

## 未修改项与待确认范围

- `annot.rs` 的全角竖线属于文件格式转义；`download.rs` 的“已取消”和 `gpu_pref.rs` 的“基本显示”“虚拟”属于输入识别规则。
- 日志、注释、测试样本以及第三方原始诊断信息保留。日志专用错误包括 `gpu_pref.rs` 的注册表操作错误。
- 现有英文账号错误没有中文原文：`Could not connect to TRM Account.`、`Sign in to TRM Account.`、`Enter a public HTTPS link.`、`Please try again later.`。两条 MCP 顶层能力说明也原本为英文。已询问是否扩大处理范围；在获得中文定稿前保留英文，不自行翻译。
- 未修改 `app/src/`、`trm`、Python worker、分支和依赖配置。

待确认的 MCP 顶层说明原文：

能力 | 原文
--- | ---
`gsv.characters` | List installed character models and their reference recordings
`gsv.synthesize` | Synthesize speech using an installed character and a local reference recording. Uses the requested CUDA or Vulkan engine. Returns a job ID.

## 验证

- `node scripts/check_i18n.mjs`：通过，8 个语言包 × 1677 条；1169 个静态引用有对应键。
- 逐包对比 Git 原文：每包仅新增相同的 54 个中文键，已有键值不变；报告逐键匹配。
- Python 消息码核对：扫描到的 17 个 `synth`、4 个 `sep`、35 个 `train` 消息码在八个语言包中均存在。
- Rust 字符串最终扫描：没有剩余的固定中文界面文案；保留 29 条日志和 7 处已说明的输入识别、格式转义或日志辅助文本，注释及测试样本另行排除。
- `cargo test --lib`：368 通过，0 失败，2 忽略。忽略项为 `e2e_download::live_download_chain`（真实网络及约 800 MB 下载，需要单独验收）和 `window_watch::windows_tests::tool_frame_from_worker_frame_geometry_and_main_window`（需要桌面 WebView2 会话），本次未启用。
- 修改前的构建基线在第三方依赖阶段报 `E0463`，未能进入测试。隔离目录的首次构建也出现相同错误；保留已生成的产物、启用元数据诊断后重试，完整单元测试通过。未修改依赖、构建配置或原有测试。
- `cargo build`：通过。
- 使用本次构建的程序执行 `--print-api-manifest`：八种已保存语言的标题、说明、新参数标签及已有语速标签均符合语言包；单独覆盖测试语言包中的新标题键后，导出结果正确读取覆盖值。

Rust 校验使用本机独立临时目录 `$env:TEMP/gsv-backend-text-20261202`，公共参数为 `--offline --locked -j 1 --target x86_64-pc-windows-msvc --target-dir <该目录>`。通过的测试运行另加 `-vv`、`RUSTC_LOG=rustc_metadata=info`；最终构建使用 `RUSTC_LOG=error`。检查日志和导出的 Manifest 位于已忽略的 `data/backend-hardcoded-text-checks/`。

本次未进行真实账号登录、GPU 合成或桌面视觉验收；没有改动前端布局。
