# GPT-SoVITS Fabric PR5 合并与修正报告

日期：2026-12-04。执行 `gsv-pr5-merge.md` 及其引用的 v1 公共规则。起始共享工作树为干净的 `Neptune`，提交 `9902f48`；main 起点为 `e2b41f3`。执行前读取了 [PR #5](https://github.com/Turing-Mirror/GPT-SoVITS-Fabric/pull/5) 的完整描述与差异，并核对 GitHub head 与本地 `pr-5` 均为 `8025df4d000cf18e76ab893ca7120ec7bf6c946f`。

## 提交与分支

| 分支 | 提交 | 内容 |
| --- | --- | --- |
| main | `221a49c3f38bd7bad3847dab11397bd5c7e5d7ac` | 原样 `--no-ff` 合并 PR，标题为 `Merge pull request #5 from kingfree/fix/community-role-cover` |
| main | `9c243e525d8f0d6b525bb6a577ad35d693e15d5c` | 单独提交封面来源限制、限量读取、图片校验和回归测试 |
| Neptune | `704f3110c4cb84fc7a8f701e70bf28ccbb5ac163` | 将 main 合入 Neptune，保留 Neptune 的文件传输、事件与手机布局 |

作者的 `8025df4` 提交未改写，原样合并提交的树与 `pr-5` 相同。已验证 `pr-5` 是 main 的祖先，main 是 Neptune 的祖先，原 Neptune `9902f48` 不是 main 的祖先。没有将 Neptune 合回 main。

main 的操作全部位于已确认被忽略的 `F:\Dev\Turing-Mirror\GPT-SoVITS-Fabric\temp\main-wt`；共享工作树一直留在 Neptune。该临时工作树的 Git 登记及目录均已移除。全部新提交使用英文信息及任务卡要求的 Co-Authored-By。本报告另以文档提交保存在 Neptune。没有推送，也没有在 GitHub 发消息或执行合并操作。

## 封面允许名单及来源

唯一配置为 `app/config/cover-policy.json`。前端 `cover.ts` 直接导入它；后端 `config.rs` 通过 `include_str!` 读取同一文件，不在两侧各维护一份名单。仅接受 HTTPS 和精确域名；拒绝 IP 字面值、localhost、私网及链路本地地址、含凭据的 URL、非名单域名和 HTTP。候选下载地址与每次重定向都经过后端同一检查。

| 域名 | 本次实际依据 |
| --- | --- |
| `api.turingmirror.com` | 公开社区 API 完整三页返回 283 个条目；`community_catalog.rs` 将 `coverUploadId` 转为该 API 的封面地址，图片样本实际返回 200 JPEG/WebP |
| `cnb.cool` | 当前网站、CNB 及内置目录的实际封面主机；git-raw 封面样本返回 200 JPEG，同时是既有封面兜底地址 |
| `asset.cnb.cool` | 当前 CNB 封面附件请求的实际 HTTPS 302 目标；本次该附件随后返回 404，既有 git-raw 兜底返回 200 |

公开读取的来源如下，未进行账户操作或业务写入：

- [网站目录](https://www.turingmirror.com/releases/gpt-sovits-fabric/index.json)。
- [CNB index](https://cnb.cool/Turing-Mirror/GPT-SoVITS-Fabric-Releases/-/git/raw/main/index.json) 与 [CNB catalog](https://cnb.cool/Turing-Mirror/GPT-SoVITS-Fabric-Releases/-/git/raw/main/catalog/online_catalog.snippet.json)。
- [社区第一页入口](https://api.turingmirror.com/v1/community/assets?productId=com.turingmirror.gpt-sovits-fabric&limit=100)，按返回 cursor 读至第三页结束。
- `app/src-tauri/engine-payload/configs/online_catalog.json` 与 `community_catalog.rs`、`store.rs` 的实际转换逻辑。

ModelScope 在本次目录中用于模型和 Runtime 文件，没有实际封面地址，未加入名单。`metadata.coverSource` 中的 SchaleDB、Kivo 是来源说明，客户端适配器使用的是 API 封面地址，未据此扩大名单。没有通配域名。

当前目录、分页内容、请求结果及样本摘要保存在已忽略的 `data/gsv-pr5/`。其中合并后的社区公开数据 `community-all-assets.json` 的 SHA-256 为 `7007e85dc70bba0dffffd9d1165582a6958cd3441138bafa340e67f839a78a01`；`catalog-audit.json`、`cover-probes.json` 记录状态、主机、字节数和来源。

## 安全与显示行为

- `roleCoverSrc` 和 `remoteCovers` 共用允许名单。被拒绝的角色封面不提交给后端，也不从已有映射显示。允许的远程封面只在后端返回本地路径后显示；缓存未命中或失败时保留原生成图，原重试成功后补上。角色封面没有远程直连兜底，也没有新增警告文案。
- 模型页、首页、合成页和标注页均接入缓存。合成页、标注页也补齐缓存订阅，避免取消直连后这两处一直没有远程封面。
- 本地包内封面、原 URL 哈希缓存路径及换封面的 `?v=` 行为保留。正常既有缓存可直接使用；旧缓存通过大小与图片魔数检查后才复用。
- 商店和广场的前端 `resolveCover` 保留既有直连兜底；共用的后端下载路径应用来源、重定向、大小与图片检查。
- 后端用 `take(limit + 1)` 限量读取响应，超限即停止；测试证明预算为 64 字节时只读 65 字节，不先收完整正文。写缓存前检查 JPEG、PNG、WebP、GIF 魔数，非图片内容不写入缓存。缓存命中时不创建下载客户端。

没有新增依赖、语言键、界面标签或数据库迁移。配置的默认值及维护说明见 `docs/cover-policy-v1.md`：

| 环境变量 | 默认值 |
| --- | --- |
| `GSV_COVER_MAX_BYTES` | 8388608（8 MiB） |
| `GSV_COVER_CONNECT_TIMEOUT_SECONDS` | 10 秒 |
| `GSV_COVER_REQUEST_TIMEOUT_SECONDS` | 30 秒 |
| `GSV_COVER_MAX_REDIRECTS` | 10 |

默认数值保持原请求行为；无效、零值及无法用于探测加一的极值回退默认。允许名单只从共享 JSON 读取，不增加导致两侧策略不同的环境变量覆盖。

## Neptune 冲突处理

实际冲突涉及四个文件，均逐处处理：

- `AnnotPage.tsx`：保留 Neptune 的宿主、事件、文件选择和手机适配；封面改用 `roleCoverSrc` 与缓存，移除仅旧封面使用的直接 `fileSrc` 导入。
- `HomePage.tsx`：保留 `layout.isPhone`、手机列表和桌面 `FittedItems` 分支；两条角色卡片路径都使用同一缓存封面逻辑，近期记录布局保持原样。
- `ModelsPage.tsx`：保留 Neptune 其余代码，用缓存封面替换原 `fileSrc` 封面表达式，保留换封面的版本参数。
- `SynthPage.tsx`：保留 Neptune 的 `../lib/events` 和音频探测所需 `fileSrc`；仅将角色封面表达式接到缓存。

`cover.ts` 继续通过 `voices.ts::coverSrc` 处理本地路径；Neptune 的该函数调用 `host.ts::fileSrc`，主分支仍使用自己的原本地文件助手。没有将 main 的 `convertFileSrc` 绕过方式带入 Neptune 的 LAN 文件路径。

## 文件清单

本次合并到 Neptune 的实现涉及 11 个文件，另新增本报告：

- `app/config/cover-policy.json`。
- `app/src-tauri/src/config.rs`、`store.rs`。
- `app/src/lib/cover.ts`、`cover.test.ts`。
- `app/src/pages/AnnotPage.tsx`、`HomePage.tsx`、`ModelsPage.tsx`、`ModelsPage.test.tsx`、`SynthPage.tsx`。
- `docs/cover-policy-v1.md`、本报告。

main 的后续修正提交为其中 10 个文件；HomePage 在原 PR 中合入，Neptune 同步时另外处理手机分支。没有改动其他产品仓库或已有用户数据。

## 验证

| 检查 | main | Neptune |
| --- | --- | --- |
| 原样 PR 的封面/模型页测试（修正前） | 10 项通过 | 不重复运行不安全直连预期 |
| 完整前端测试 | 208 通过，0 失败 | 238 通过，2 项既有失败 |
| `tsc --noEmit` | 通过 | 通过 |
| `npm run build` | 通过 | 通过 |
| Rust 全量串行测试 | 365 通过，0 失败，2 忽略 | 394 通过，0 失败，2 忽略 |

PR 新增的原有场景继续覆盖：社区包无本地封面、缓存优先、本地封面、缺失封面、版本参数及去重。其直接返回远程 URL 的断言按任务卡改为缓存路径；原作者提交本身不变，测试调整位于后续修正提交。最终封面/模型页相关 41 项测试在两个分支均通过。

新增测试覆盖：三个实际允许域名；外域、HTTP、IP、localhost、私网、链路本地、IPv6 及凭据 URL 在两侧被拒绝；下载失败时没有远程背景图，原重试后显示本地缓存；限量读取；非图片不落盘；旧非法缓存替换；JPEG/PNG/WebP/GIF 魔数。重定向测试使用本机 HTTP 夹具直接验证下载客户端的重定向策略，确认外域、HTTP 和凭据目标在跟随前被拒绝，不向这些目标发请求。

Neptune 两项失败与前次报告一致：`src/lib/diagnostics.test.tsx` 的 legacy/boot 诊断语言目录漂移；`src/pages/PlazaPage.test.tsx` 的中文断言遇到英文页面。均不涉及本次封面修改，未扩大范围修正。两分支构建保留既有 `CommunityAuthorProfileActions.tsx` effect ref 与打包体积提示。Rust 忽略项为实际下载链和桌面 WebView2 验证。

两分支分别使用各自锁定的前端依赖。前端命令从对应 `app/` 执行：`npm test -- --reporter=dot`、`node node_modules/typescript/bin/tsc --noEmit`、`npm run build`。Rust 均执行 `cargo test --locked --offline --lib -j 1 --target x86_64-pc-windows-msvc --manifest-path app/src-tauri/Cargo.toml -- --test-threads=1`，并指定项目内 `F:/Dev/Turing-Mirror/GPT-SoVITS-Fabric/app/src-tauri/target/security-v1` 为 target。没有使用系统临时 target。

## 清理、交付与未执行项

临时工作树及 Git 登记均已删除。目录清理时 `360rp.exe` 曾占用一个临时 Rollup 依赖；将本次依赖暂存到已忽略的数据目录后完成目录清理，随后该依赖也已删除。`worktree-cleanup.json` 与 `final-cleanup.json` 记录最终两处均不存在。没有结束安全软件或更改系统设置。

检查日志、目录取证和本次辅助脚本均留在已忽略的 `data/gsv-pr5/`；没有将下载工具、依赖或编译产物提交。Git 差异空白检查通过。无需数据迁移或新 CI 配置；所有者后续按卡由 Claude 复核并推送本地 main、Neptune，正常发布时构建对应原生程序与前端即可。

没有推送、部署、发布、发版或 GitHub 留言。没有执行桌面或手机人工视觉验收，也没有制作安装包。本报告中的公开目录与封面请求是任务卡要求的只读取证，其他验证均为本机测试。
