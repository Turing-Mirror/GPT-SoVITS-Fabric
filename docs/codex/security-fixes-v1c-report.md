# GPT-SoVITS Fabric 安全兼容性修复 v1c 报告

后续更正：OpenAI 凭据要求已由 [v1d](security-fixes-v1d-report.md) 撤回，客户端保留原设置即可。下方验证结果记录 v1c 执行时的状态。

日期：2026-12-03。仅执行 `security-fixes-v1c.md` 的 GPT-SoVITS-Fabric 部分，遵循其引用的 v1 公共规则。起点为 `2b1959e`，分支保持 `Neptune`，起始工作区干净。仅修改本仓库，提交但不推送，不部署、不发布、不操作生产服务。

## 修改内容

LAN 恢复 `25ad604` 之前的同源 HTTP/WS 加配对设计。删除 HTTPS 专用服务、CA 身份创建与读取、邀请中的证书指纹、CA 导出命令、证书界面及八种语言中的五个证书键。`LanSection.tsx` 与该提交之前的版本一致。配对 Cookie 恢复 `HttpOnly`、`SameSite=Strict`、本主机和每实例名称，不在 HTTP 上设置 `Secure`；会话读取也不再改写为 Secure Cookie。

Host、完整 Origin、CSRF、命令白名单、控制租约、限速、设备隔离和撤销逻辑保留。对照 `25ad604^`，LAN 授权及 Cookie 业务代码没有额外差异；只保留可配置关闭等待并将公共 HTTP 启动代码供实际服务和测试共用。移除 `lan-tls` 功能、直接 `axum-server`/`rustls` 依赖及测试客户端的 TLS 功能；锁文件只减少 18 个不再需要的包，没有新增或升级包版本。账户、下载等出站 HTTPS 和签名更新继续保留。

`docs/lan-web-v1.md` 恢复原 HTTP 说明，并明确写明：HTTP 中的凭据和内容未加密，配对限制谁能调用。旧 v1/v1b 报告标注后续更正，删除旧证书操作说明，避免继续作为用户步骤。本仓库没有另行保留需要证书信任的 GSV 原生手机通道，也未修改其他仓库的原生手机实现。

checkpoint 读取仅增加四个命名映射：`pathlib.WindowsPath`、`pathlib.PureWindowsPath`、`pathlib.PosixPath`、`pathlib.PurePosixPath`。反序列化到两种惰性容器，只保留路径分量，不构造原始具体平台 Path、不访问文件系统、不执行状态钩子；随后使用相应 `PurePath` 的纯文本规则转为 `str`。字典键、值、列表、元组及集合均覆盖，保留 OrderedDict 与其 metadata。继续强制 `weights_only=True` 和 `TORCH_FORCE_WEIGHTS_ONLY_LOAD=1`，不开放任意类或非受限回退。命名映射和纯路径行为分别核对了 [PyTorch 文档](https://docs.pytorch.org/docs/stable/notes/serialization) 与 [Python 3.12 文档](https://docs.python.org/3.12/library/pathlib.html)。

真实续训由 Lightning 内部读取 checkpoint，单独修改包装函数不能覆盖它。因此增加惰性创建的 `TorchCheckpointIO` 子类，并在 `s1_train.py` 的 Trainer 中注册：读取统一经过受限加载与路径归一化，保存和删除继续继承原实现。符合 [Lightning 的自定义 CheckpointIO 接口](https://lightning.ai/docs/pytorch/latest/api/lightning.pytorch.plugins.io.CheckpointIO)。上游负载重铺脚本会重新接入此插件，`--check` 检查接线；重复应用测试通过。

正常续训不增加提示、转换文件或用户操作，不改写用户已有 checkpoint。其余 v1/v1b 的模型安全、签名与防降级、Gradio 认证、OpenAI Host/JSON 检查、账户退出撤销及归档预算保持不变。

## 文件清单

共 24 个文件：

- `app/src-tauri/src/lan/mod.rs`、`lan/transport.rs`、`lan/tests.rs`、`app/src-tauri/src/lib.rs`。
- `app/src/components/LanSection.tsx`、`LanSection.test.tsx`。
- `app/src-tauri/Cargo.toml`、`Cargo.lock`。
- `app/src-tauri/engine-payload/tools/checkpoint_safety.py`、`GPT_SoVITS/s1_train.py`。
- `scripts/checkpoint_security.py`、`test_checkpoint_security.py`。
- `app/i18n/locales/{zh-CN,zh-TW,en-US,ja-JP,ko-KR,es-ES,fr-FR,ru-RU}.json`。
- `docs/lan-web-v1.md`、`docs/codex/security-fixes-v1-report.md`、`security-fixes-v1b-report.md`、本报告。

## 精确探测结果

环境：Windows，Python `3.12.10`、PyTorch `2.7.1+cu128`、PyTorch Lightning `2.6.6`。真实文件读取使用 CPU，未改动原文件。

### 指定的真实续训文件

“原 Lightning”表示未接入本次插件的 `TorchCheckpointIO`；“修复后”同时验证包装函数和实际插件。修复前两份合法文件均遇到不允许的 `pathlib.WindowsPath`。修复前包装函数和原 Lightning 各为合法文件 **0/2 成功**；修复后两条读取路径各为 **2/2 成功**。恶意样本两条读取路径在修复前后均为 **1/1 拒绝**。

| 文件（相对仓库根） | 字节数 | 修复前：包装函数 / 原 Lightning | 修复后：包装函数 / 插件 |
| --- | ---: | --- | --- |
| `data/dev-root/User_Data/train/alice_v5/logs_s1_v5dev/ckpt/epoch=2-step=21.ckpt` | 931418111 | 拒绝 / 拒绝 | 成功 / 成功 |
| `data/dev-root/User_Data/train/alice_test/logs_s1_v2ProPlus/ckpt/epoch=1-step=14.ckpt` | 931418493 | 拒绝 / 拒绝 | 成功 / 成功 |
| `data/security-v1/rejected-model.ckpt` | 1431 | 拒绝 / 拒绝 | 拒绝 / 拒绝 |

| 修复后保留的数据 | alice_v5 | alice_test |
| --- | ---: | ---: |
| `epoch` | 2 | 1 |
| `global_step` | 21 | 14 |
| 递归张量条目数，含优化器状态 | 355 | 356 |
| 张量元素总数 | 232821980 | 232821981 |
| 回调中检查的路径字段 | 4 个，全部为 `str` | 4 个，全部为 `str` |

四次探测中的三个输入 SHA-256 全部一致，原文件保持不变：

| 文件 | SHA-256 |
| --- | --- |
| alice_v5 | `ef49865c807470b651044d027c5f83c5f6c280acadb1d2f5f035dbc9b0a38713` |
| alice_test | `5263c43dadcff94530bca9c10482f629aadd5a90df0b69613a8b1be708bc3553` |
| 恶意样本 | `1eaf01099373b0798edc6931ea9d240b4bb0356ed353517a6e5d98e37e3517dc` |

恶意样本仍因 `builtins.eval` 被阻止；没有生成其 `pickle-executed` 标记文件。新增单元测试生成 ZIP 与旧 pickle 格式的四种路径配方，阻止调用真实 WindowsPath/PosixPath 构造器仍能还原字符串，并在含合法路径的恶意文件中验证载荷不执行。真实 CPU Lightning 测试保存 `global_step=1` 后恢复并继续到 **2**，恢复的 **4/4** 路径值均为字符串。

### 普通浏览器的 LAN 路径

实际 Rust 服务探测 `normal_browser_transport_probe`：

| 指标 | 修复前 | 修复后 |
| --- | --- | --- |
| 普通客户端 HTTP 页面状态 | 无响应，请求失败 | 200 |
| 普通客户端配对后会话状态 | 无响应，未信任服务端 CA | 200 |
| 配对接口状态 | 200，仅测试客户端预先加入 CA 后可达 | 200，无证书注入 |
| 配对 Cookie 的 `Secure` | true | false |
| 新建 `tls-identity.json` | true | false |
| 邀请携带 CA 指纹 | true | false |

实际 React 设置组件探测 `LanSection.test.tsx`：证书按钮数 **1 → 0**，证书指纹文本存在 **true → false**；六位配对码与 HTTP 地址继续显示。修复后没有调用证书导出命令，即使输入旧版 TLS 元数据也不显示证书步骤。修复前两个兼容性回归测试各失败 1 项，修复后均通过。另验证旧证书身份文件即使内容无效也不妨碍打开已有 LAN 数据，文件本身不删除、不改写。

## 检查与测试

- Rust 全量：**387 通过、0 失败、2 项既有忽略**。包括真实 HTTP/WS 配对、Cookie、Host/Origin/CSRF、白名单、控制租约、撤销、旧设备身份持久化及 v1/v1b 的其他回归。真实网络下载与桌面 WebView2 用例按既有标记忽略。
- Rust 全部原生可执行文件构建：通过，生成主程序、MCP 和 catalog-check。
- Python 全量：**72 项通过**；随后对上游重铺幂等性调整的 checkpoint 专项 **13 项通过**。包含实际 Lightning CPU 续训。
- `python -W ignore scripts/prepare_engine_payload.py --check`：通过。重新接入插件的完整 patch apply 重复执行不漂移。
- `node --test scripts/test_signed_update.mjs`：**1 项通过**，签名及文件篡改回归保留。
- `npm run build`：通过，包括 ESLint、TypeScript、八种语言、设计检查和 Vite。保留既有 `CommunityAuthorProfileActions.tsx` 的 ref 警告及包体积警告。
- `npm test -- --reporter=dot`：**199 通过、2 项既有失败**。新增 LAN 兼容测试通过。既有失败仍是 `diagnostics.test.tsx` 的 legacy/boot 语言目录漂移，以及 `PlazaPage.test.tsx` 用中文断言英文页面；未扩大任务修改它们。
- 差异与忽略规则检查通过。构建和探测证据位于既有忽略目录，未纳入训练文件、checkpoint 副本或构建产物。

Rust 从仓库根执行，公共参数为 `--locked --offline -j 1 --target x86_64-pc-windows-msvc --target-dir app/src-tauri/target/security-v1 --manifest-path app/src-tauri/Cargo.toml`。测试使用 `cargo test --lib` 并加 `-- --test-threads=1 --nocapture`，构建使用 `cargo build --bins`。未使用系统临时目录作 Rust target。

Python 使用 `data/dev-root/Runtime/python.exe -W ignore -m unittest discover -s scripts -p 'test_*.py'`，设置 `PYTHONPATH` 为 `app/src-tauri/engine-payload` 并关闭字节码写入。本地真实文件探针为已忽略的 `data/security-v1c/checkpoint-probe.py`；`before`/`after` 对比包装函数，`lightning-before vanilla`/`lightning-after lightning` 对比实际 checkpoint IO。对应 JSON、LAN 修复前后输出及测试日志均保存在 `data/security-v1c/`。

## 配置、语言、迁移和交付

没有新增配置。保留 `GSV_LAN_SHUTDOWN_GRACE_SECS`，默认 **3 秒**，用于 HTTP 服务切换时等待关闭。没有新增语言键；从八种语言中各删除 `s.lanExportCa`、`s.lanTlsTrustTitle`、`s.lanTlsTrustHint`、`s.lanCaFingerprint`、`s.lanSpkiFingerprint`，共 **40 项**。其余语言值不翻译、不改动。

没有数据库迁移。已有配对设备、凭据摘要与设置自动沿用；旧证书身份文件不再读取，保留原文件，不操作系统证书库。用户无需安装证书、确认新增警告或手动转换 checkpoint。

所有者应按正常版本流程使用完整安装包交付原生程序、前端与 Python 负载，保留 v1 的签名及最低版本策略；首次不应仅发 GUI 补丁。CI 重铺负载后执行 `--check`，并在随包 Runtime 上运行 checkpoint 与 LAN 回归。未在本任务推送、发布或部署。

未进行真实手机人工浏览器联调、原生手机 CA 固定、完整 GPT 训练任务的 GPU 续跑或 Linux 实机验证；四种平台路径的规范 pickle 配方已在 Windows 验证。真实用户续训文件仅受限读取，CPU 续训使用临时生成的模型和文件，不冒充真实 GPT 模型训练验收。
