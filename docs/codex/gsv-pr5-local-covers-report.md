# GPT-SoVITS Fabric PR5 第 4 节报告

日期：2026-12-04。执行 `F:\Dev\Turing-Mirror\docs\codex\gsv-pr5-merge.md` 第 4 节及其引用的 `security-fixes-v1.md` 公共规则。共享工作树起点为干净的 Neptune `275a2ed`，main 起点为 `9c243e5`。本次不重复执行第 1 至 3 节，不改变原 PR 作者提交。

## 分支与提交

| 分支 | 本次提交 | 内容 |
| --- | --- | --- |
| main | `da132183e660be8eda4a9c5401dafcae60f30a25` | `Store community covers in role folders`：安装、迁移、恢复原封面、测试和策略文档 |
| Neptune | `5b40377d7365c01e66be48d09182609f098a54a2` | `Merge main cover localization into Neptune`：合入上述 main 提交 |

main 始终在被忽略的 `temp/main-wt` 工作树中实现，共享工作树始终在 Neptune。没有将 Neptune 合回 main。所有本次提交使用英文信息，并以任务卡指定的 `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>` 结尾。报告另行提交在 Neptune。

合并冲突共两处：`characters.rs` 保留 Neptune 的流式解压及 `ArchiveLimits::default()`，将其放入新增的安装准备入口；`lib.rs` 同时保留 `lan::init` 并加入后台封面迁移。Neptune 的本地文件助手、事件传输、手机布局和所有前端文件均未修改。

## 文件与设计

| 文件 | 改动 |
| --- | --- |
| `app/src-tauri/src/store.rs` | 复用封面允许名单、限量读取、图片魔数和下载缓存；按真实图片类型保存角色本地封面；后台迁移及刷新通知；在 ZIP 发布前合并目录元数据 |
| `app/src-tauri/src/characters.rs` | 暂存安装共用准备入口；本地 ZIP 导入和恢复原封面调用本地化；识别包内现有封面 |
| `app/src-tauri/src/lib.rs` | 启动后安排后台迁移，不等待下载完成 |
| `app/src-tauri/src/store_cover_tests.rs` | 安装、离线、迁移、拒绝来源、重启重试、并发资料修改、导出及真实开发根目录导出检查 |
| `docs/cover-policy-v1.md` | 记录安装、启动迁移及导出的行为 |
| 本报告 | 分支、验证证据及限制 |

包内有封面文件时优先保留本地文件。无文件且配置或目录提供允许的远程封面时，安装在暂存阶段取得图片，保存为 `cover.jpg`、`cover.png`、`cover.webp` 或 `cover.gif`，更新配置后再发布角色目录。扩展名取自图片魔数，不依赖 URL、缓存的 `.jpg` 后缀或 HTTP 类型。下载失败仍完成安装，`cover` 保留 URL，供原缓存重试及下一次启动使用。

启动迁移每次启动对仍有远程封面的角色处理一次，优先复用原 URL 的 SHA-256 前 24 位对应缓存；缓存无效或缺失才下载。成功保存后原子写入本地文件名。不允许的 URL 清空，不请求网络。下载期间重读配置，只替换未被用户修改的 `cover`，保留其他资料修改。完成后发出已有 `roles-changed` 事件。

没有新增 `cover_source`：成功后的原 URL 没有消费者，不继续保存；失败时原 URL 保留在 `cover`。已有自定义封面所需的 `original_cover` 机制保留。导出器无需修改，它已将配置指向的本地封面纳入 ZIP。

## 配置与范围

没有新增配置项、界面、文案、语言键、数据库迁移、依赖或发布签名流程。继续使用 `app/config/cover-policy.json` 的唯一来源名单：`api.turingmirror.com`、`cnb.cool`、`asset.cnb.cool`。本次重新读取公开社区接口返回 200；名单依据及完整目录核对见 [封面策略](../cover-policy-v1.md) 和 [上一轮报告](gsv-pr5-merge-report.md)。

沿用的可配置默认值：`GSV_COVER_MAX_BYTES=8388608`、`GSV_COVER_CONNECT_TIMEOUT_SECONDS=10`、`GSV_COVER_REQUEST_TIMEOUT_SECONDS=30`、`GSV_COVER_MAX_REDIRECTS=10`。没有新增不可配置的下载预算或重试次数。

## 测试

| 检查 | main | Neptune |
| --- | --- | --- |
| 完整前端测试 | 208 通过 | 238 通过，2 个既有失败 |
| TypeScript `--noEmit` | 通过 | 通过 |
| `npm run build`（含仓库前置检查） | 通过 | 通过 |
| 完整 Rust 单元测试，单线程执行 | 375 通过，3 忽略 | 404 通过，3 忽略 |
| `cargo build --locked --offline --bins -j 1` | 通过 | 通过 |
| 实际开发根目录导出 | 通过，1 项定向检查 | 通过，1 项定向检查 |

前端既有失败与上一轮报告相同，本次没有前端改动：

- `src/lib/diagnostics.test.tsx`：固定的八种诊断语言目录与当前依赖不一致。
- `src/pages/PlazaPage.test.tsx`：英文页面结果与中文预期 `没有需要处理的发布。` 不一致。

新增 10 项自动测试覆盖在线目录封面安装、离线目录安装、本地 ZIP 远程封面、包内封面优先、四种实际扩展名、精确 URL 缓存迁移、下载迁移、拒绝来源、非图片缓存及响应、失败保留 URL 后下次启动成功、迁移保留资料及封面修改、恢复原封面、ZIP 携带图片并重新离线导入。原 PR 测试继续保留。另有一项显式忽略的真实导出检查，要求明确指定开发根目录、角色 ID 和导出路径；其执行结果单独记录，不混入普通单元测试计数。

Rust 构建目标为仓库内的 `app/src-tauri/target/security-v1`。前端构建仅报告原有 effect 清理引用和大 chunk 警告。测试、构建和验收完整日志保存在被忽略的 `data/gsv-pr5-local/`。

两项原有忽略项为约 800 MB 的实时下载链检查和需要可见 Windows/WebView2 会话的工具窗口检查，本次没有执行。新增的第三项为上述真实导出检查，定向执行结果另列。首次原生构建遇到本地 E0463 缓存加载错误及 Windows 文件占用错误 32；按开发文档在 `app/src-tauri` 下使用既有静态 CRT 配置重新构建成功，没有修改依赖版本。

## 实际检查

使用 `TM_VOICE_ROOT=<repo>/data/dev-root` 和独立的 `TRM_REGISTRY_DIR` 启动刚构建的真实程序，进程使用 `--headless`，未打开可见窗口。创建三个本次专用的 `community-pr5-*` 角色，复用现有 `alice_test` 的真实模型及 60 段参考音频；副本没有封面文件，配置使用 PR 描述中的社区 API 远程封面形态。一个角色预置精确 URL 哈希缓存，一个角色缓存缺失，另一个使用应拒绝的回环 HTTP URL。

main 的首次启动结果：

| 角色 | 启动前 | 启动后 |
| --- | --- | --- |
| `community-pr5-cached` | 远程 URL；仅缓存有图 | `cover.jpg`，173953 字节，SHA-256 `08c6ef21c4723a0d82e5f8b3337f0fc3ff10e7101c0626fa0b55e1d320f6773b` |
| `community-pr5-download` | 远程 URL；无缓存、无包内图片 | 实际下载后为 `cover.webp`，134650 字节，SHA-256 `152aec8ab34d0090ab2363eea9534c030ea8318f5affa66e226a671a4c37847f` |
| `community-pr5-rejected` | `http://127.0.0.1:9/...` | `cover` 清空 |

main 的 Models 页检查通过。在无界面的 Chromium 中加载正式前端构建，经现有宿主适配器连接真实进程的 `ui.invoke`、事件和 `ui.file`，没有替换角色或命令返回数据。浏览器拦截所有外网请求；模型页从角色目录成功解码 JPEG（878×2054）和 WebP（696×1260），外网请求数、`cover_resolve_many` 调用数和页面错误数均为 0。成功截图为 `data/gsv-pr5-local/main-models-offline.png`，完整结果为 `main-models-real-result.json`。

main 的真实导出通过生产函数 `characters::export_zip` 执行，使用现有测试可执行文件定向运行 `real_dev_root_cover_export`；没有打开保存对话框。`main-community-export.zip` 为 306354446 字节，内含与角色文件同字节的 `cover.webp`、155313632 字节的 GPT 权重、172765619 字节的 SoVITS 权重、60 段参考音频及导出标注文件。ZIP 内封面哈希与上表一致，文件清单见 `main-export-real-result.json`。这项检查使用真实安装文件；普通测试另验证导出后可重新离线导入。

Neptune 重新创建相同的独立副本，实际执行三次启动：

1. 将进程的 HTTP、HTTPS 及 ALL 代理指向本机未监听端口，阻断后端外网访问。缓存 JPEG 成功保存；无缓存角色下载失败，URL 保留，未生成本地 WebP；拒绝来源的 URL 清空。后台日志为 `role cover migration: 2 updated`。
2. 退出该进程，恢复网络后重新启动。待处理 URL 成功下载并改为 `cover.webp`，字节数及哈希与 main 一致。日志为 `1 updated`，确认下一次启动确实重试。
3. 再次退出并在阻断后端外网的环境中启动。已有封面保持本地文件，日志为 `0 updated`；实际 Models 页同样在浏览器拦截外网的情况下成功解码两份图片，外网请求、`cover_resolve_many` 调用和页面错误均为 0。后端同时返回两角色的 `cover_exists=true`；拒绝角色为 `cover=""`、`cover_exists=false`，继续显示生成图。

Neptune 的真实导出定向检查也通过。`neptune-community-export.zip` 的清单、文件大小和封面字节与 main 一致，两个 ZIP 的 SHA-256 均为 `f0222ee890692a336ab0c1bb56bfd09b537a4f3491d455b66db3a70e398786fb`。

验收脚本初次使用了错误的导航可访问角色，main 修正为现有 `tab` 后通过；Neptune 首次页面检查因验收桥共用单个串行 RPC 连接而超时。真实后端独立查询在约 166 ms 返回 7 个角色；验收桥改用独立请求连接后，Neptune 页面检查通过。相关调整只在被忽略的验收脚本中，没有修改前端或协议库。

证据均在 `data/gsv-pr5-local/`：`main-files-real-result.json`、`neptune-pending-files-real-result.json`、`neptune-retry-files-real-result.json`、`neptune-offline-files-real-result.json`；两分支的 `*-models-real-result.json`、`*-models-offline.png`、`*-export-real-result.json`、`*-community-export.zip` 和 `*-real-export.log`。本次真实页面检查为无界面 Chromium 加正式前端及真实后台，不包含可见桌面 WebView2 的手工点击检查。

## 收尾与交付

已退出本次启动的全部 GSV 进程及浏览器，清理三个测试角色和专用 URL 缓存；两轮原有四个角色配置的 SHA-256 均保持不变。真实导出和截图保留在已忽略的数据目录，便于复核。`temp/main-wt` 的 Git 登记及物理目录均已移除；共享工作树仍在 Neptune。已确认 main 是 Neptune 的祖先，本次起点 Neptune `275a2ed` 不是 main 的祖先。

没有 push、GitHub 评论、部署或发布。GitHub 仅执行任务卡要求的 PR 描述读取，其他联网操作限于公开目录及封面 GET；没有执行生产写操作。所有交付修改仅在 GPT-SoVITS-Fabric 仓库内。所有者后续按原流程由 Claude 审核后推送两个分支，本次无需额外发布或 CI 设置。范围内工作已完成；现有两项 Neptune 前端失败及两项原有条件忽略检查保留上述状态，没有将其记为通过。
