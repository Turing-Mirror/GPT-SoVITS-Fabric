# 分离模型兼容性 v1：GPT-SoVITS-Fabric 执行报告

日期：2026-12-04。分支：Neptune。本任务只修改 GSV；按卡提交，不推送、不发版。工作树中并行的前端及语言包改动不属于本任务。

已移植 RVC 的固定允许表和受限加载代码，GSV 确认子集的实际产品入口从 **14/19** 恢复到 **19/19**；预 v1 为 **19/19**。全部结构构造通过。19 个 PyMSS 案例及原 UVR 的 4 个入口均完成真实分离，最终所有 **58 个 stem** 的解码样本最大绝对差为 **0**。旧 UVR 波形重建的未初始化缓冲区另行修正；对照方法及原始非零结果见下文，不能将最终零差表述为旧错误写出器的原始 WAV 也一致。

## 执行环境与基线

- 所有模型下载、探测、模型构造和分离只在 Colab **sep-compat-gsv** 完成，L4，23,034 MiB；未操作 **nf-v5a**，未挂载 Drive。本机只做 JSON/源码检查及串行轻量测试，未导入 Torch 或模型。
- 先读取本机 Runtime 的版本文件和包元数据，未执行它。Colab 使用 GSV 随包 NVIDIA Runtime 的精确 **Python 3.12.10、PyTorch 2.7.1+cu128、CUDA 12.8**。NumPy 1.26.4、SciPy 1.17.1、librosa 0.10.2.post1、Lightning 2.6.6 等版本记录在证据 JSON；最终环境移除了本机 Runtime 未包含的 ml-collections/beartype，没有依赖它们完成分离。
- P（预 v1）：`87809fcef0467cd332be1997d1203840ea838531`；B（本任务前）：`0320353e9266dc0109fa82d6e80118d6b782fc1c`；A：本次修复。用 `git show` 导出精确加载源码，在独立 Colab 进程内存中执行，不切分支、不覆盖工作文件。只有受控 P 基线进程取消 FORCE 标志；生产 A 从不取消。
- RVC 复用的是 `D:/Dev/Turing-Mirror/sep-compat-v1/colab/cache` 的最终 74 项结果及 `colab/source-final.json`，不是顶层较早的残缺结果。RVC 运行版本为 Python 3.9.13 / Torch 2.0.0+cu118；这些结果单独列为 RVC 证据，不冒充 GSV Runtime 探测。
- 共用 2 秒、44,100 Hz、双声道片段，SHA-256 `ebcac5866c2a1ae30577161371f9cd67355d3e9749180b993d6f583648612785`。没有模型或分离 mock。

## 完整清单与复用范围

[模型表](separation-models-compat-v1-models.csv)列出全部 **319** 个目录项，逐项含格式、容器是否实际检查、字节数、SHA-256、加载入口、GSV 与 RVC 分开的 P/B/A 结果及跳过原因。[文件表](separation-models-compat-v1-files.csv)列出它们引用的全部 **625** 个唯一文件，包含 YAML/JSON/辅助权重；配置和辅助文件不冒充独立模型探测。

目录主权重总计 **182,515,034,157 字节（182.52 GB）**，超过 40 GB。依卡复用 RVC 全部 26 个 `.th`、每架构/类型/格式取样及全部应用 VR 下载：RVC 74 个模型、135 个文件、18,756,483,890 字节，P **74/74**、B **49/74**、A **74/74**，另有 15 个真实分离案例样本差为 0。RVC 当时按预算规则跳过其余 245 个主权重；GSV 本次补测了其中 2 个。

GSV 没有重复 RVC 全量下载/探测，只确认 **19** 个模型；其中 17 个来自 RVC 子集，另补原 UVR 默认支持的 ep_317 与 ep_3005。Colab 下载 **36** 个所需文件，共 **4,137,478,160 字节**，大小与 SHA-256 全部匹配。复用 RVC helper 的产品 `remote_url`、`_download_file` 和 `_already_valid`，使用产品原有源；未转换 checkpoint 或修改 YAML。Apollo_LQ 另用原始 ckpt、无相邻辅助权重的路径完成加载和分离。

本地 GSV 与 RVC 的完整模型目录元数据逐项相同。GSV `configs/online_catalog.json` 的 12 组 `assets/pymss` 共 **29** 个权重，其大小和 SHA-256 与 RVC source-index 对应文件全部一致，已纳入文件表的镜像 URL。GSV 原 UVR 没有另一组自行下载的模型目录；产品目录也没有 MDX23C 项。上游源索引里存在目录外文件，不据此推断产品提供它们或扩展允许表。

| 目录架构 | model_type | 扩展名 | 目录数 | RVC 已测 | GSV 确认 |
| --- | --- | --- | --- | --- | --- |
| apollo | apollo | .ckpt | 5 | 5 | 2 |
| bandit | bandit | .ckpt | 1 | 1 | 1 |
| bandit_v2 | bandit_v2 | .ckpt | 6 | 2 | 1 |
| bs_roformer | bs_roformer | .ckpt | 93 | 4 | 3 |
| demucs | legacy_demucs | .th | 18 | 18 | 3 |
| htdemucs | htdemucs | .ckpt | 2 | 2 | 1 |
| htdemucs | htdemucs | .th | 6 | 6 | 0 |
| mel_band_roformer | mel_band_roformer | .ckpt | 143 | 2 | 2 |
| scnet | scnet | .ckpt | 13 | 2 | 1 |
| tasnet | legacy_tasnet | .th | 2 | 2 | 1 |
| unknown | mel_band_roformer | .ckpt | 1 | 1 | 0 |
| vr | vr | .pth | 29 | 29 | 4 |

`unknown` 行由 RVC 实测确认为 MelBandRoformer；GSV 已用其他原文件确认同一实现。HTDemucs `.th` 等未在 GSV 再取样的格式保留 RVC 逐文件证据。CSV 中 “not re-probed” 明确表示未在 GSV 重跑，不能读作通过。

## 修改文件与设计

| 文件 | 修改 |
| --- | --- |
| app/src-tauri/engine-payload/tools/checkpoint_data.py | 逐字复用 RVC 固定 26 项 exact module/name 表、惰性类与受限 Unpickler。 |
| app/src-tauri/engine-payload/tools/checkpoint_safety.py | 保留 GSV 原入口；显式 separation 内部路径支持固定数据适配，始终保留全局 FORCE_WEIGHTS_ONLY。 |
| app/src-tauri/engine-payload/tools/pymss/separator.py | 分离 kind、统一加载；复用 RVC 输出回调。 |
| app/src-tauri/engine-payload/tools/pymss_core/checkpoint.py | 公共 core 入口使用同一 separation 策略。 |
| app/src-tauri/engine-payload/tools/pymss_core/modules/legacy_demucs.py | 旧 .th 由固定标记交给现有 _resolve_klass。 |
| app/src-tauri/engine-payload/tools/pymss/modules/vocal_remover/vr_separator.py | 分离 kind；复用 RVC CPU 禁用 AMP 时不传 half dtype 的修正。 |
| app/src-tauri/engine-payload/tools/pymss_core/modules/look2hear/apollo.py | 复用 RVC 旧 Torch RMSNorm 数学回退。 |
| app/src-tauri/engine-payload/tools/pymss_core/modules/bs_roformer/transformer.py | 复用 RVC 旧 Torch 低精度 RMSNorm 回退；2.7 原生分支不变。 |
| app/src-tauri/engine-payload/tools/uvr5/vr.py | 两个旧 VR 入口传 separation kind。 |
| app/src-tauri/engine-payload/tools/uvr5/bsroformer.py | 原 Roformer 入口传 separation kind。 |
| app/src-tauri/engine-payload/tools/uvr5/lib/lib_v5/spec_utils.py | 波形重建频谱缓冲区改为零初始化，消除未赋值频点的残留内容。 |
| scripts/checkpoint_security.py | 刷新上游后保留 separation kind 与零初始化；现有源码检查同步验证。 |
| scripts/prepare_engine_payload.py | checkpoint_data.py 纳入本项目自维护工具，禁止上游覆盖。 |
| scripts/test_separation_checkpoint_data.py | 15 项真实微型 checkpoint 回归，包括旧 API、全局策略隔离与原恶意样本。 |
| scripts/test_separation_runtime_compat.py | 4 项实际兼容性回归，包含未赋值频点静音。 |
| scripts/test_separation_policy_source.py | 4 项轻量源码回归，包含刷新幂等和 Git 基线 payload 路径。 |
| scripts/dev/separation_compat.py | 复用 RVC 工具，只确认 GSV 子集；增加原 UVR 默认配置路径及严格样本比较。 |
| docs/codex/security-fixes-v1-report.md | 删除旧 Demucs 不再兼容及手工转换要求，指向本报告。 |
| docs/codex/separation-models-compat-v1-report.md | 本报告。 |
| docs/codex/separation-models-compat-v1-models.csv | 全部 319 项模型的格式、大小、入口、P/B/A 结果和跳过理由。 |
| docs/codex/separation-models-compat-v1-files.csv | 全部 625 个唯一被引用文件，含配置、辅助权重及应用镜像 URL。 |
| docs/codex/separation-models-compat-v1-evidence.json | 19+4 个实际分离案例、数值诊断、文件身份与测试源码 SHA-256。 |

分离允许表只有一份，`checkpoint_data.py` 与 RVC 对应源码归一化 LF 后 SHA-256 均为 `e7ffc0dc0a2cacfacacbc4189dba29d28c1cc823dc5cceb70247e01137a40eba`。26 项 exact module/name 来自 RVC 实际文件：Demucs 与 OmegaConf 只恢复无行为的名字/数据标记；TorchVersion 变 str，Fraction/NumPy 只恢复数值，字节编码固定 Latin1。不会导入原 Demucs/OmegaConf 类，不会自动信任文件要求的名称。

GSV 保留原 HParams/Path 数据适配和普通语音/训练 weights_only 路径。只有内部 `checkpoint_kind="separation"` 加入固定表；仍拒绝显式 weights_only=False、未知 globals、TorchScript 和旧 TAR。受限 Unpickler 在实例上绑定查找，Storage 包装器也不能绕过模块限制。

PyTorch 2.7 的全局 `TORCH_FORCE_WEIGHTS_ONLY_LOAD=1` 保持启用。公开 torch.load 在该标志下拒绝自定义 pickle_module，因此只在分离路径使用同版本 Torch 的 `_load/_legacy_load`，始终绑定同一固定受限 Unpickler，没有无约束回退。核对依据为 [PyTorch 2.7.1 实际序列化源码](https://github.com/pytorch/pytorch/blob/v2.7.1/torch/serialization.py)。旧 API 分支以模拟缺少 safe_globals 的真实 checkpoint 单测覆盖；GSV 未另装 Torch 2.0 重复 RVC 的完整运行。

PyMSS/pymss_core 及这份数据允许表应由两个产品共享一个受版本管理的来源，以避免再次漂移。本任务按卡仅移植，不重构仓库或打包结构。

## 实际加载结果

| 入口/检查 | P | B | A |
| --- | --- | --- | --- |
| 产品实际入口 | 19/19 | 14/19 | 19/19 |
| 完整结构与权重初始化 | 19/19 | 不重复构造；保留加载失败证据 | 19/19 |
| 公共 core 原文件入口 | 18/19 | 14/19 | 19/19 |
| Apollo 原 ckpt 无 sidecar | 2/2 | 0/2 | 2/2 |
| 原 UVR VR/DeEcho/BSR/Mel 入口 | 4/4 | 4/4 | 4/4 |

B 的五个失败如下，逐文件完整错误见 CSV。P 的公共 core 另有 `tasnet.th` 因旧入口强制 mmap 不支持 pickle-stream 而失败；实际 legacy 产品入口 P 能运行，A 两个入口均通过。

| 文件 | B | A |
| --- | --- | --- |
| Apollo_LQ_MP3_restoration.ckpt | fail: UnsafeCheckpointError: checkpoint_unsafe: 此模型无法安全加载。请使用仅包含权重和配置数据的模型文件。 | pass |
| apollo_model.ckpt | fail: UnsafeCheckpointError: checkpoint_unsafe: 此模型无法安全加载。请使用仅包含权重和配置数据的模型文件。 | pass |
| 0d19c1c6-0f06f20e.th | fail: UnsafeCheckpointError: checkpoint_unsafe: 此模型无法安全加载。请使用仅包含权重和配置数据的模型文件。 | pass |
| 75fc33f5-1941ce65.th | fail: UnsafeCheckpointError: checkpoint_unsafe: 此模型无法安全加载。请使用仅包含权重和配置数据的模型文件。 | pass |
| tasnet.th | fail: UnsafeCheckpointError: checkpoint_unsafe: 此模型无法安全加载。请使用仅包含权重和配置数据的模型文件。 | pass |

## 真实分离与数值对照

P/A 使用相同当前推理实现，只替换 Git 导出的加载器，核对 stem 集合、采样率、帧数、声道、有限值和 WAV 解码后的每个 float32 样本。对原 UVR 的 VR/DeEcho，最终 P/A 均使用本次修正后的零初始化重建器，隔离加载方式的影响；原始错误重建器的完整非零结果另存，不覆盖或计入最终零差断言。

| PyMSS 模型 | 实际模型类 | 设备 | stem 数 | Hz/帧/声道 | 最大样本差 |
| --- | --- | --- | --- | --- | --- |
| Apollo_LQ_MP3_restoration.ckpt | Apollo | cuda | 2 | 44100/88200/2 | 0.0 |
| apollo_model.ckpt | Apollo | cuda | 2 | 44100/88200/2 | 0.0 |
| checkpoint-cmn_state_dict.ckpt | Bandit | cuda | 3 | 48000/96000/2 | 0.0 |
| model_bandit_plus_dnr_sdr_11.47.ckpt | MultiMaskMultiSourceBandSplitRNNSimple | cuda | 3 | 44100/88200/2 | 0.0 |
| model_mel_band_roformer_experimental_ep_53_sdr_5.1235.ckpt | MelBandRoformer | cuda | 4 | 44100/88200/2 | 0.0 |
| bs_mega_53stem_hh_mvsep.ckpt | BSRoformer | cuda | 2 | 44100/88200/2 | 0.0 |
| bs_roformer_voc_hyperacev2.ckpt | BSRoformerHyperACE | cuda | 2 | 44100/88200/2 | 0.0 |
| model_bs_roformer_ep_317_sdr_12.9755.ckpt | BSRoformer | cuda | 2 | 44100/88200/2 | 0.0 |
| 0d19c1c6-0f06f20e.th | LegacyV3Demucs | cpu | 4 | 44100/88200/2 | 0.0 |
| 75fc33f5-1941ce65.th | LegacyHDemucs | cpu | 4 | 44100/88200/2 | 0.0 |
| demucs48_hq-28a1282c.th | LegacyDemucs | cpu | 4 | 44100/88200/2 | 0.0 |
| tasnet.th | LegacyConvTasNet | cpu | 4 | 44100/88200/2 | 0.0 |
| UVR-De-Echo-Normal.pth | VRSeparator | cpu | 2 | 44100/87840/2 | 0.0 |
| UVR-DeNoise-Lite.pth | VRSeparator | cpu | 2 | 44100/88064/2 | 0.0 |
| 2_HP-UVR.pth | VRSeparator | cpu | 2 | 44100/87840/2 | 0.0 |
| 4_HP-Vocal-UVR.pth | VRSeparator | cpu | 2 | 44100/88064/2 | 0.0 |
| model_htdemucs_ep_21_sdr_13.6970.ckpt | HTDemucs | cpu | 2 | 44100/88200/2 | 0.0 |
| model_scnet_ep_30_sdr_15.1291.ckpt | SCNet | cpu | 2 | 44100/88200/2 | 0.0 |
| model_mel_band_roformer_ep_3005_sdr_11.4360.ckpt | MelBandRoformer | cuda | 2 | 44100/88200/2 | 0.0 |

| 原 UVR 入口 | 原样 checkpoint | stem 数 | Hz/帧/声道 | 最大样本差 |
| --- | --- | --- | --- | --- |
| VR | 2_HP-UVR.pth | 2 | 44100/87840/2 | 0.0 |
| DeEcho | UVR-De-Echo-Normal.pth | 2 | 44100/87840/2 | 0.0 |
| BSRoformer | model_bs_roformer_ep_317_sdr_12.9755.ckpt | 2 | 44100/88200/2 | 0.0 |
| MelBandRoformer | model_mel_band_roformer_ep_3005_sdr_11.4360.ckpt | 2 | 44100/88200/2 | 0.0 |

PyMSS 19 案例共 50 个 stem（9 个模型 CUDA、10 个 CPU）；原 UVR 4 案例共 8 个 stem（CPU）。均为实际产品创建、处理和音频写出路径，全部输出非空且为有限值。原 Roformer 的 ep_317、ep_3005 使用 GSV `get_default_config` 已有的自动配置，没有让用户准备 YAML 或转换文件。

初轮全部 CUDA 中，LegacyHDemucs `75fc33f5-1941ce65.th` 与 `tasnet.th` 的 P/A 都出现 NaN；其他部分案例的 CUDA 重跑存在非确定性，观测最大样本差 0.000732421875。按卡允许的 CPU 路径重跑这些案例，得到表中零差且有限的最终结果。原 CUDA 结果与音频保留在 `cache/cuda-initial`；不宣称这两个模型的 CUDA NaN 已修复或 GPU 长音频已验收。

原 UVR 首轮 VR/DeEcho 的 WAV 差分别为 0.007598876953125、0.036590576171875。逐项比较的 459/689 个 state_dict 张量全部相等；相同模型输入的前向差、完整处理的输入频谱差、预测频谱差均为 0。相同预测重复调用旧 `cmb_spectrogram_to_wave` 仍出现非零差，最大观测约 0.87958；定位到 `np.ndarray` 中未赋值频点。将其改为 `np.zeros` 后，用原加载器和新加载器各重跑两个完整案例，最终 WAV 样本差为 0。新增回归用脏分配器保证未填充频点静音；刷新上游时会重施修正。此修复改变旧函数的未定义残留内容，不宣称保留那些随机噪声。

初次将 PyMSS 归一化 YAML 用于原 UVR Roformer 时两阶段都遇到 `num_overlap` 缺失；这是验证入口选择错误。随后依据源码明确支持的原文件名与自动默认配置纠正验证方式，没有改生产配置、添加别名补丁或转换权重；错误尝试保留在证据中。

## 测试、配置与发布

- Colab 精确 Runtime：新增/移植回归 **23/23**，现有 checkpoint 安全测试 **13/13**，合计 **36/36**。包含原恶意样本两个入口均拒绝、原类行为不执行、Storage 精确模块限制、GSV 普通路径隔离、FORCE 标志不变、四种 pathlib 数据、SoVITS 格式及 Lightning 真正恢复第 1 到第 2 步。实际日志以归档为准。
- 本机：只运行 4 项源码轻量单测，串行 **4/4**；Windows 沙箱临时目录 ACL 曾导致测试环境错误，普通权限上下文复核通过，没有修改系统安全设置。`python scripts/prepare_engine_payload.py --check` 通过（含完整 payload 加载策略、资源与旧网页检查），仅有既存无效转义 SyntaxWarning；本任务路径 `git diff --check` 通过。
- 没有新增产品配置、用户开关、限制值、依赖、语言键或迁移，没有 UI/UX 改动。普通用户无需额外操作。原 v1 报告中的旧 Demucs 不兼容/手工转换说明已移除。
- 开发 helper 沿用可配置默认值：预算 40 GB、每组 2（GSV inventory 强制复用 RVC 清单，实际采用指定 19 项）、并行下载 3、下载超时 60 秒、轮询 5 秒、线程 2、device=cpu、片段 2 秒、seed=0、pickle 扫描 64 MiB、aggression=10、最大允许样本差=0。默认源顺序 modelscope/huggingface/hf-mirror，本次下载显式优先 huggingface；严格 UVR 复测使用线程 1、deterministic-cpu。所有这些都是开发验证参数，不是产品限额。
- 没有本任务发版/CI 密钥或迁移步骤；按正常流程把已更新 payload 随下一版本打包即可。本任务没有推送、部署、发版或操作生产。

## 未重跑事项与证据

GSV 未重下/重测其余 300 个目录主权重；共享部分以 RVC 74 项逐文件结果为证。RVC 当时按 40 GB 规则跳过 245 项，GSV 本次另补其中 2 项；合并两次运行共探测 76 个不同主权重，仍有 243 个未作模型探测。YAML/JSON 不是独立 checkpoint；Apollo 辅助 state_dict 本次校验身份但不单独反序列化，因为另测了原 ckpt 无 sidecar。没有把任意外部未入目录 checkpoint、目录外 MDX23C 或未来模型列为已支持验证。

没有执行 Windows App/UI、Windows CUDA、长音频性能、听感质量、Rust 或前端构建/测试。本次只改 Python/文档，并按卡把全部模型操作移至 Linux Colab；这些结果不能替代 Windows 发布验收。并行前端改动原样保留，不加入本任务提交。

Colab 会话 **sep-compat-gsv 已停止**，CLI 返回 `Session terminated`，随后指定会话查询返回 `not found`。所有验证结束后即停机；未触及 nf-v5a。证据位于 `D:/Dev/Turing-Mirror/sep-compat-v1/gsv/results`，只取回日志、元数据与分离音频，没有模型或 Runtime。归档 90,887,943 字节、392 个文件，SHA-256 `a8c53c165f31cc83b9778951622a471a976957d621d8bb1c0a5ab0e9a084a535`，391 项内容清单逐项复核通过。[仓库内摘要证据](separation-models-compat-v1-evidence.json)保留文件身份、最终模型运行和原差异诊断；16 份参与验证的最终源码与工作树 SHA-256 一致。

一次整仓上传方案被自动审批拒绝，没有执行；之后改为 179 个已审查源码/元数据文件的窄范围包，扫描未见凭据并获准上传。后续只补传本任务精确文件。此项没有遗留审批阻塞，未上传前端、Rust、完整仓库或本机模型。
