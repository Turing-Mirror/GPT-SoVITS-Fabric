# Security fixes v1 — GPT-SoVITS-Fabric

任务卡：`F:/Dev/Turing-Mirror/docs/codex/security-fixes-v1.md`。仅处理本仓库 F01、F02、F05，保持当前 Neptune 分支。

## 设计与实现

### F01：模型反序列化

- 统一入口为 `tools/checkpoint_safety.py::load_checkpoint`，强制 `weights_only=True`，没有非受限加载或旧 API 回退。
- 允许清单来自本机 27 份真实官方与角色权重的静态 GLOBAL 扫描：除 PyTorch 内置类型外仅出现 `utils.HParams`。该类型映射到没有构造器、状态钩子或导入行为的纯数据容器，再转换为字典。不允许文件自行增加类型。
- GPT、SoVITS、推理、训练、导出、分离和张量缓存中的直接 `torch.load` 均接到该入口；SoVITS 版本前缀也使用同一策略。Lightning 续训使用受限选项，间接库加载由 `TORCH_FORCE_WEIGHTS_ONLY_LOAD=1` 强制限制。
- 被拒绝的旧模型直接停止，错误面板显示 `s.checkpointUnsafe`。不提供可信模型绕行路径，因此没有新增第一方 SHA-256 例外。
- 上游重新铺入载荷后会自动应用同一策略；`prepare_engine_payload.py --check` 检查直接调用绕过。构建检查忽略已有排除规则中的 Python 缓存目录。
- `utils.HParams` 的实际样本包括官方 `s2G488k.pth` 和本地 `alice_test`、`alice_v5`、`amitaro`、`tsukuyomi` 角色 SoVITS 权重。其余已检查 GPT / v2-v5 底模无需额外全局类型。完整逐文件证据在忽略目录 `data/security-v1/checkpoint-evidence.json`。受限加载依据 [PyTorch 序列化文档](https://github.com/pytorch/docs/blob/site/stable/notes/serialization.md)。
- 需要执行自定义 Python 类的旧 Demucs 等序列化模型不再兼容；需要提供仅含张量及配置数据的文件，不自动执行旧模型来转换。

### F02：签名更新

- 复用 `tauri.conf.json` 中现有 Tauri updater 公钥。包文件 `signature` 和精确 UTF-8 清单 `manifest_signature` 都使用 [Tauri signer](https://v2.tauri.app/plugin/updater/)；清单绑定 `product / version / package_type / sha256 / min_app_version`。
- 检查更新时先认证清单；应用补丁时重新读取并认证，验证包类型、版本、最低程序版本、文件哈希和文件签名后才能解压。完整安装包也核对签名清单与 Tauri 更新器的版本、签名及下载哈希。
- 已安装界面保存 `tm_signed_release.json`。有效版本只采用程序版本和认证后的界面版本，拒绝相同版本和降级；不再用未签名 `tm_package.json` 提高或降低版本判断。
- 新增 GUI ZIP 打包与双签名工具；清单编译保留签名字段。GitHub workflow 在已有 release 签名环境签名安装包及 GUI 补丁，并附带 `.manifest.json / .manifest.json.sig / .release.json`。
- 本地只生成公开测试签名夹具，私钥在测试进程内临时生成后丢弃。没有访问、添加或输出正式私钥。

### F05：LAN TLS

- 先阅读 RVC `mobile/pairing.rs`、`gateway.rs`、TLS 集成测试、共享 `lan/tls.rs` 及 Android `InstanceTransport.kt`，复用同一 `TlsIdentity` 和 axum-server TLS 设计。
- LAN 仅监听 HTTPS/WSS，没有 HTTP 回退。邀请携带同一 CA SubjectPublicKeyInfo SHA-256 Base64 指纹。服务器证书包含监听 IP；证书更新保持 CA 公钥稳定。
- 配对 Cookie 为 `Secure / HttpOnly / SameSite=Strict`，既有 Cookie 在 HTTPS 会话读取时升级为 Secure。Host、完整 Origin、CSRF、命令白名单、控制租约和撤销机制继续生效。
- 桌面可导出公开 CA 并查看证书 SHA-256 和配对公钥指纹。普通浏览器不能先于 TLS 握手自行固定指纹，必须核对并信任从桌面可信传输的 CA；没有使用“忽略证书错误”的客户端。信任步骤见 `docs/lan-web-v1.md`。
- 原生客户端可以按邀请固定 CA 公钥，之后继续正常验证证书链、有效期和主机名。本次没有修改其他仓库的手机应用。

## 新配置与默认值

配置 | 默认值 | 用途
--- | --- | ---
`GSV_UPDATE_METADATA_TIMEOUT_SECS` | 20 秒 | 应用更新时重新获取签名清单的超时；正整数，非法值回到默认值。
`GSV_LAN_SHUTDOWN_GRACE_SECS` | 3 秒 | LAN TLS 连接的优雅关闭等待。
Workflow `gui_min_app_version` | 空值时采用本次发布版本 | 生成已认证的 GUI 最低程序版本。
Workflow `FULL_UPDATE_MIN_VERSION` | `0.0.0` | 完整安装包的已认证最低程序版本。

`TORCH_FORCE_WEIGHTS_ONLY_LOAD=1` 是强制安全策略，不能通过关闭环境变量启用非受限加载。CA 与服务器证书的有效期、续签策略沿用 RVC 所用共享模块，没有新增本地证书方案或硬编码容量上限。

## 新语言键

八种语言的新增值全部为以下中文占位，已有译文不变。

键 | 中文
--- | ---
s.checkpointUnsafe | 此模型无法安全加载。请使用仅包含权重和配置数据的模型文件。
s.updateSignatureInvalid | 更新包或发布清单的签名无效，无法安装。
s.updateDowngrade | 此更新版本不高于已安装版本，无法安装。
s.updateMinimumVersion | 当前程序版本不满足此更新的最低要求，请先安装完整更新。
s.lanExportCa | 导出局域网证书
s.lanTlsTrustTitle | 信任局域网证书
s.lanTlsTrustHint | 首次连接前，请从本机导出证书，通过可信方式传到设备并核对下方 SHA-256，再在设备中信任该证书。请勿跳过浏览器证书警告。
s.lanCaFingerprint | 证书 SHA-256：{fingerprint}
s.lanSpkiFingerprint | 配对 CA 公钥指纹：{fingerprint}

## 文件

73 个文件：

- `.github/workflows/windows-release.yml`
- `app/i18n/locales/en-US.json`
- `app/i18n/locales/es-ES.json`
- `app/i18n/locales/fr-FR.json`
- `app/i18n/locales/ja-JP.json`
- `app/i18n/locales/ko-KR.json`
- `app/i18n/locales/ru-RU.json`
- `app/i18n/locales/zh-CN.json`
- `app/i18n/locales/zh-TW.json`
- `app/src-tauri/Cargo.lock`
- `app/src-tauri/Cargo.toml`
- `app/src-tauri/engine-payload/GPT_SoVITS/AR/data/dataset.py`
- `app/src-tauri/engine-payload/GPT_SoVITS/AR/models/t2s_lightning_module.py`
- `app/src-tauri/engine-payload/GPT_SoVITS/AR/models/t2s_lightning_module_onnx.py`
- `app/src-tauri/engine-payload/GPT_SoVITS/Accel/MLX/AR/t2s_engine_mlx.py`
- `app/src-tauri/engine-payload/GPT_SoVITS/Accel/MLX/G2PW/model.py`
- `app/src-tauri/engine-payload/GPT_SoVITS/Accel/PyTorch/AR/export.py`
- `app/src-tauri/engine-payload/GPT_SoVITS/Accel/PyTorch/AR/t2s_engine.py`
- `app/src-tauri/engine-payload/GPT_SoVITS/Accel/PyTorch/G2PW/model.py`
- `app/src-tauri/engine-payload/GPT_SoVITS/BigVGAN/bigvgan.py`
- `app/src-tauri/engine-payload/GPT_SoVITS/TTS_infer_pack/TTS.py`
- `app/src-tauri/engine-payload/GPT_SoVITS/export_torch_script.py`
- `app/src-tauri/engine-payload/GPT_SoVITS/export_torch_script_v3v4.py`
- `app/src-tauri/engine-payload/GPT_SoVITS/inference_webui.py`
- `app/src-tauri/engine-payload/GPT_SoVITS/module/data_utils.py`
- `app/src-tauri/engine-payload/GPT_SoVITS/onnx_export.py`
- `app/src-tauri/engine-payload/GPT_SoVITS/prepare_datasets/2-get-sv.py`
- `app/src-tauri/engine-payload/GPT_SoVITS/prepare_datasets/3-get-semantic.py`
- `app/src-tauri/engine-payload/GPT_SoVITS/process_ckpt.py`
- `app/src-tauri/engine-payload/GPT_SoVITS/s1_train.py`
- `app/src-tauri/engine-payload/GPT_SoVITS/s2_train.py`
- `app/src-tauri/engine-payload/GPT_SoVITS/s2_train_v3.py`
- `app/src-tauri/engine-payload/GPT_SoVITS/s2_train_v3_lora.py`
- `app/src-tauri/engine-payload/GPT_SoVITS/stream_v2pro.py`
- `app/src-tauri/engine-payload/GPT_SoVITS/sv.py`
- `app/src-tauri/engine-payload/GPT_SoVITS/utils.py`
- `app/src-tauri/engine-payload/tools/audio_sr.py`
- `app/src-tauri/engine-payload/tools/checkpoint_safety.py`
- `app/src-tauri/engine-payload/tools/portable_runtime.py`
- `app/src-tauri/engine-payload/tools/pymss/modules/vocal_remover/vr_separator.py`
- `app/src-tauri/engine-payload/tools/pymss/separator.py`
- `app/src-tauri/engine-payload/tools/pymss_core/checkpoint.py`
- `app/src-tauri/engine-payload/tools/pymss_core/modules/legacy_demucs.py`
- `app/src-tauri/engine-payload/tools/separate_worker.py`
- `app/src-tauri/engine-payload/tools/synth_worker.py`
- `app/src-tauri/engine-payload/tools/train_worker.py`
- `app/src-tauri/engine-payload/tools/uvr5/bsroformer.py`
- `app/src-tauri/engine-payload/tools/uvr5/vr.py`
- `app/src-tauri/engine-payload/tools/weight_inspect.py`
- `app/src-tauri/src/diagnostics.rs`
- `app/src-tauri/src/fixtures/signed-update.json`
- `app/src-tauri/src/i18n.rs`
- `app/src-tauri/src/lan/mod.rs`
- `app/src-tauri/src/lan/tests.rs`
- `app/src-tauri/src/lan/transport.rs`
- `app/src-tauri/src/lib.rs`
- `app/src-tauri/src/role_assets.rs`
- `app/src-tauri/src/signed_update.rs`
- `app/src-tauri/src/update.rs`
- `app/src/components/LanSection.tsx`
- `docs/codex/security-fixes-v1-report.md`
- `docs/lan-web-v1.md`
- `docs/release.md`
- `scripts/build_catalog.py`
- `scripts/build_gui_patch.py`
- `scripts/checkpoint_security.py`
- `scripts/cnb_release.py`
- `scripts/prepare_engine_payload.py`
- `scripts/sign_update.mjs`
- `scripts/test_checkpoint_security.py`
- `scripts/test_cnb_release.py`
- `scripts/test_signed_update.mjs`
- `scripts/verify_setup_signature.mjs`

## 测试与结果

- 新增模型安全测试：9 项通过，包含恶意 ZIP / 旧式 pickle 不执行、旧 PyTorch API 不回退、普通张量与配置、HParams 纯数据还原、SoVITS 生产入口、版本前缀和上游脚本导入顺序。
- 现有权重检查器：15 项通过。27 份真实权重受限读取通过，另实际读入三份官方和社区权重的张量。
- 完整 Python 测试最终结果：57 项通过。独立 `python -I tools/weight_inspect.py` 入口也验证了正常权重可用、恶意权重返回 `unsafe_checkpoint` 且不执行。
- Node 签名工具测试通过，覆盖正常签名、字段篡改、错误产品、包篡改。实际前端 ZIP 打包通过；未用正式密钥签名。
- `npm run build` 通过：ESLint（1 条既有 warning）、TypeScript、语言包、设计规则、Vite 均完成。
- `npm test`：196 通过、2 失败。两项失败均在未修改 HEAD 的隔离快照复现：
  - `src/lib/diagnostics.test.tsx > has no drift from the pinned eight diagnostic locale catalogs, including the boot fallback`：既有 legacy / boot 诊断语言内容不同步。
  - `src/pages/PlazaPage.test.tsx > opens character publishing and My submissions in the signed-in desktop window`：测试期待中文“没有需要处理的发布。”，实际英文语言显示 “No submissions need your attention.”。
- Rust 测试：373 项通过，0 失败，2 忽略。新增的发布者签名字段和文件篡改、错误产品/公钥、无签名、降级与最低版本、明确错误面板、真实 HTTPS/WSS、非可信 CA、明文拒绝、Secure Cookie 和身份持久化均通过。两项既有忽略测试为 `e2e_download::live_download_chain`（真实网络下载）和 `window_watch::windows_tests::tool_frame_from_worker_frame_geometry_and_main_window`（桌面 WebView2 会话）。
- 构建目录仅在项目 `app/src-tauri/target/security-v1`。首次过程宏 DLL 遇到 Windows 文件占用错误（os error 32），保留产物重试后测试通过。最终 `cargo build` 通过。Rust 命令从仓库根运行，共用参数为 `--locked --offline -j 1 --target x86_64-pc-windows-msvc --target-dir app/src-tauri/target/security-v1 --manifest-path app/src-tauri/Cargo.toml`；测试另加 `--lib`。

检查证据在已忽略的 `data/security-v1/`。没有运行生产 API、部署、发布或真实账号操作。

## 迁移

没有数据库迁移。首次启动自动创建 `User_Data/lan/tls-identity.json`；已有设备实例 ID 和凭据摘要保留。旧 HTTP 书签需改为 HTTPS，设备须按文档建立 CA 信任。新补丁安装会保存签名收据；旧未认证界面版本元数据不作为降级判断依据。

## 发布与 CI：所有者后续步骤

1. 审阅本提交；首次通过完整安装包交付此安全版本，按正常流程提升版本号。
2. 保持 release 环境既有 Tauri 签名 secrets，确认 CI 构建、测试及两份签名验证通过。
3. 发布签名产物及对应 `.release.json`。GUI 发布时设置真实最低原生版本，将签名字段原样编入发布清单。旧无签名清单会被新客户端拒绝。
4. 按现有流程同步发布仓及官网；这些外部仓库、R2、网站和正式 release 均未在本任务改动。
5. 在真实 Windows、Android、iOS 浏览器完成 CA 安装和配对验收；不得跳过证书警告。已在旧版不可信网络使用过的设备应撤销并重新配对。

## 未执行或限制

- 未使用正式私钥执行 CI / 发布签名，未上传或部署。
- 未进行 GPU 合成、训练续跑、真实手机的系统证书安装或桌面证书导出对话框人工验收。
- 两项既有前端测试失败保留；Rust 单元测试和最终构建均通过。
- 本次不处理其他仓库或任务卡未分配给 GSV 的 F03、F04、F06、F07、F08、F09。
