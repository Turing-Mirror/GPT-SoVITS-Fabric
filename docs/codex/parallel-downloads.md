# 任务卡：资源下载改为可同时进行（后端与任务状态）

## 背景

「社区 → 引擎资源」现在一次只能下载一项：界面在一项下载时禁用所有其他下载按钮，底部只有一个「取消下载」。后端 `app/src-tauri/src/extra_assets.rs` 用全局 `BUSY: Mutex<bool>` 和全局 `CANCEL` 保证同一时间只有一个附加资源下载；引擎资源补全（`assets_ensure_engine_core`）的取消标志是局部变量，界面无法取消；`app/src/lib/extraJobs.ts` 在任一任务进行时直接忽略新的下载请求。

目标：附加资源、引擎资源、Vulkan 资源可以同时下载，每一项单独取消。界面（下载列表、按钮）由 Claude 做，**你只做下面列出的文件**。

当前分支 `main`。不要提交，不要切换分支。

## 要做的事

### 1. `app/src-tauri/src/extra_assets.rs`

- `BUSY` 改为记录正在下载或卸载的 key 集合；`CANCEL` 改为按 key 保存取消标志（`HashMap<String, Arc<AtomicBool>>` 或等价结构）。
- `download(app, root, key)`：同一个 key 已在下载时返回现有的「正在下载」错误；**与另一个正在进行的 key 写同一个落地文件时**也拒绝（按 `safe_dest(dest)/file.name` 判定，规则与 `remove_with` 判定共用文件的方式一致）。其他情况允许并行。开始前把该 key 的取消标志置为 false，结束后无论成败都从集合和标志表中移除。
- `remove(root, key, ...)`：只在该 key 或与之共用文件的 key 正在下载时拒绝。
- `cancel(key: Option<&str>)`：给定 key 只取消这一项；`None` 取消全部（保留给旧调用）。
- 状态接口里原来的 `"busy": bool` 保留（任一进行中即为 true），新增 `"busy_keys": [..]`。

### 2. 引擎资源补全

- `assets_ensure_engine_core` 的取消标志改为模块级可访问，新增命令 `assets_cancel_engine_core`（在 `lib.rs` 注册）。取消后的错误按现有的取消文本处理（`s.a5ffdc95ee`），与附加资源一致。
- 同一时间只允许一个引擎资源补全；第二次调用返回「正在下载」错误。
- 检查引擎资源（`engine_assets.rs`）、附加资源和 Vulkan（`gsv_cpp.rs`）之间是否会写同一个文件或目录、或共用某个全局锁。没有冲突就允许三者同时进行；有冲突就只在冲突时拒绝，并在完成说明里写清楚是哪些文件。
- `app/src-tauri/src/download.rs` 如有全局状态妨碍并发（例如共享的临时文件名、全局连接数），一并处理并说明。

### 3. `app/src/lib/extraJobs.ts`

去掉所有「有别的任务就直接 return」的判断，改为按任务管理：

```ts
export type DownloadJob = {
  id: string;                 // "extra:<key>" | "core" | "vulkan"
  kind: "extra" | "core" | "vulkan";
  key?: string;               // 附加资源的 key
  label: string;              // 调用方传入的显示名称
  phase: "run" | "cancelling" | "done" | "error" | "cancelled";
  done?: number;
  total?: number;
  percent?: number;           // 0-100，可计算时给出
  message?: string;           // 后端进度文本
  error?: string;             // 失败时的诊断文本（与现在 msg 的格式一致）
  startedAt: number;
};
```

- 快照新增 `jobs: DownloadJob[]`（按开始时间排序；完成、失败、取消的任务保留到 `dismissJob(id)` 或 `dismissFinished()` 为止）。现有字段（`busyKeys`、`coreBusy`、`progByKey`、`coreProg`、`vulkanBusy`、`vulkanCancelling`、`vulkanProgress`、`vulkanError`、`msg`、`hasError`、`generation`）保持含义不变，供现有组件继续使用。
- 函数：`startExtraDownload(key, label)`、`cancelExtraDownload(key)`（调用 `extra_cancel` 并传 key）、`startEngineCoreDownload(label)`、`cancelEngineCoreDownload()`、`startVulkanDownload(label)`、`cancelVulkanDownload()`、`dismissJob(id)`、`dismissFinished()`。`label` 参数可选，缺省时用现有文案。
- 同一项重复点击仍然忽略；不同项之间互不阻塞。
- 取消成功的任务 phase 为 `cancelled`，不计为错误（`hasError` 不置位）。
- 更新 `extraJobs.test.ts`：两项同时进行、单项取消不影响另一项、取消不算错误、dismiss。

### 4. `lib.rs` 的 `extra_cancel` 命令

改为接受可选参数 `key: Option<String>`，传给 `extra_assets::cancel`。

## 不做的事

- 不改任何 `components/`、`pages/` 下的界面文件，不改翻译文件（如必须新增 Rust 侧文案，在完成说明里列出 key 和中文，由 Claude 补齐八种语言）。
- 不改角色包下载（`storeJobs.ts`），它已有自己的队列。
- 不提交。

## 完成标准

- `cargo test`（`app/src-tauri`）中与本次改动相关的测试通过，新增测试覆盖：两个不同 key 可同时登记；同一 key 重复登记被拒；共用文件的两个 key 不能同时下载；按 key 取消只影响该 key。
- `npx vitest run src/lib/extraJobs.test.ts` 通过，`npx tsc --noEmit -p .` 通过。
- 在本文件末尾追加「完成说明」：改了哪些文件、冲突检查的结论、新增的命令与参数、任何偏离本卡的地方。

## 完成说明

实现日期：2026-12-01。保留 `main`，未切换分支、提交或推送。本次只修改下面列出的文件；工作区其他并行任务的修改未触碰。

### 修改文件

| 文件 | 修改内容 |
| --- | --- |
| `app/src-tauri/src/extra_assets.rs` | 按 `extra:<key>` 登记下载和卸载，使用各自的取消标志；复用落地路径计算检查共享文件；状态保留 `busy` 并增加排序后的 `busy_keys`；取消事件使用 `phase: cancelled`。 |
| `app/src-tauri/src/download.rs` | 增加资源任务登记表 `AssetJobs` 和退出时自动释放的 `AssetJob`，统一检查文件、目录和续传临时文件的占用；保持现有下载流程和连接设置；补充真实回环 HTTP 并发下载测试。 |
| `app/src-tauri/src/engine_assets.rs` | 引擎补全使用可按任务取消的模块级登记表，重复调用立即拒绝；取消返回既有 `s.a5ffdc95ee` 文本；嵌套包目录抬升改为合并共享目录，保留其他已安装模型。 |
| `app/src-tauri/src/gsv_cpp.rs` | Vulkan 使用同一登记表，独立取消，登记实际安装目录、V5 底模和包缓存路径；仅拒绝与这些路径冲突的任务。 |
| `app/src-tauri/src/lib.rs` | 新增并注册 `assets_cancel_engine_core`，更新引擎补全调用及 `extra_cancel` 参数。 |
| `app/src/lib/extraJobs.ts` | 增加 `DownloadJob`、`jobs` 快照、各类单项取消与完成记录清除；不同任务可以同时进行，同项重复请求忽略；保留原有快照字段和默认文案。 |
| `app/src/lib/extraJobs.test.ts` | 更新为并发、重复点击、跨页面保留、独立进度、取消、错误保留、dismiss 和迟到取消回调的测试。 |
| `docs/codex/parallel-downloads.md` | 追加本完成说明。 |

### 冲突检查

- 当前内置清单中，Vulkan 和附加资源 `gsv-v5` 共用 `GPT_SoVITS/pretrained_models/gsv-v5-pretrained/s2Gv5turbo.pth`，这两项互斥；其他附加资源不因此被阻塞。新清单即使使用不同 key，也按实际落地路径检查。
- 引擎包使用 `chinese-hubert-base/`、`chinese-roberta-wwm-ext-large/`、`v2Pro/`、`sv/`、`fast_langdetect/`、`text/G2PWModel/` 和 `s1v3.ckpt` 等路径，与当前附加资源及 Vulkan 的目标文件不重叠，可以并行。各包共用 `GPT_SoVITS/pretrained_models/` 父目录，但不再因抬升嵌套包而替换整个父目录。
- Vulkan 替换 `GSV_CPP/engine/`、`GSV_CPP/shared/` 整个子目录，因此登记子树占用。附加资源如果明确写入这些子树，会被拒绝。
- 引擎和 Vulkan 共用更新缓存目录，但当前包名不同。登记表同时覆盖归档文件及其 `.part`、`.part.src`；附加资源还覆盖外层 `.part` 以及下载器生成的 `.part.part`、`.part.part.src`；Vulkan 底模覆盖 `.pth.vulkan-part` 及其续传文件。实际路径重叠时才拒绝。
- `download.rs` 的 Tokio 多线程 runtime 可以供多个阻塞调用并行使用，没有覆盖整个下载过程的全局锁；连接数按请求确定。已用两个必须同时建立连接才能完成的本机 HTTP 下载验证。相关 API 语义参见 [Tokio Runtime 文档](https://docs.rs/tokio/latest/tokio/runtime/struct.Runtime.html)。
- 任务登记表的互斥锁只用于登记、释放、取消和短暂的空目录清理，不跨网络下载或解压持有。卸载清理空目录时会避开其他任务已登记的目标，防止删除另一项下载刚准备写入的目录。原有清单缓存锁只短暂读写缓存，Vulkan 的合成空闲检查仍只用于安装替换阶段。

### 命令和状态接口

- 新增 `assets_cancel_engine_core()`，只取消当前引擎资源补全。
- `extra_cancel(key?: string | null)`：给定 key 只取消该附加资源；省略或传 `null` 时取消全部附加资源，不影响引擎和 Vulkan。
- `assets_cancel_gsv_cpp()` 保持原名，只取消 Vulkan；同类第二个下载调用立即返回已有的正在下载错误。
- `startExtraDownload(key, label?)`、`startEngineCoreDownload(label?)`、`startVulkanDownload(label?)` 接受可选显示名称；新增 `cancelExtraDownload(key)`、`cancelEngineCoreDownload()`、`dismissJob(id)` 和 `dismissFinished()`。保留 `cancelVulkanDownload()`。
- `jobs` 按开始时间排序，完成、失败、取消记录保留到清除；清除操作不会移除仍在运行或取消中的任务。任务取消完成后为 `cancelled`，没有错误诊断，也不增加 `generation`。其他任务已有的错误不会被一次新下载或取消清掉。
- 未增加翻译 key，继续使用既有下载中、取消、完成等文案。未修改 `components/`、`pages/`、翻译文件或 `storeJobs.ts`。

### 验证

- `npx vitest run src/lib/extraJobs.test.ts`：7 项通过。
- `npx tsc --noEmit -p .`：通过。初次检查发现 `Array.at` 不在项目的 ES2020 库范围内，已改为普通数组索引。
- `npx eslint src/lib/extraJobs.ts src/lib/extraJobs.test.ts`：通过。
- `cargo test --offline --locked -j 1 --target-dir target/export`（工作目录 `app/src-tauri`）：360 项通过、0 项失败、2 项既有测试忽略；三个二进制测试目标和文档测试也通过。忽略项为需实际联网下载约 800 MB 的验收和需桌面/WebView2 会话的窗口测试。编译保留既有 `model_versions.rs::parse_filename` 未使用警告。
- 新增 10 项 Rust 回归测试，覆盖不同 key 同时登记、同 key 重复拒绝、共享文件与续传文件冲突、定向/全部取消隔离、卸载登记释放、引擎重复与取消、当前清单路径对比、Vulkan/V5 共享底模、嵌套包保留邻居模型、真实下载并发与空目录清理同步。
- 日志位于已忽略的 `data/parallel-downloads-checks/`，构建产物位于已忽略的 `app/src-tauri/target/export/`。未下载真实模型包；Rust 下载并发测试使用本机 HTTP 服务。

### 偏离说明

没有功能范围偏离。为覆盖引擎、附加资源和 Vulkan 的实际共享文件，登记及取消标志集中在 `download.rs` 的模块级表中，作为按 key 集合和取消标志表的等价实现。目录合并和空目录清理的同步处理用于保证新并发行为，相关改动均在任务卡允许的文件内。
