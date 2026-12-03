# 角色封面策略 v1

角色包中的远程 `cover` 只接受 HTTPS，主机必须精确匹配 `app/config/cover-policy.json` 的 `allowedHosts`。该文件由前端 `cover.ts` 导入，并由后端 `config.rs` 编译读取；两侧没有各自维护的主机名单。IP 字面值、localhost、私网和链路本地地址、凭据、非名单域名及 HTTP 不符合策略。后端对每个候选下载地址和重定向目标使用相同检查。

2026-12-04 核对的来源为网站 `https://www.turingmirror.com/releases/gpt-sovits-fabric/index.json`、CNB 发布仓的 `index.json` 与 `catalog/online_catalog.snippet.json`，以及社区 `/v1/community/assets?productId=com.turingmirror.gpt-sovits-fabric&limit=100` 的完整三页，共 283 个角色。社区适配器将 `coverUploadId` 转成 API 的封面地址，不直接使用 metadata 的 `coverSource`。

当前名单为：`api.turingmirror.com`（283 个角色的实际封面入口）、`cnb.cool`（目录封面及 git-raw 兜底）、`asset.cnb.cool`（CNB 封面附件请求的实际 302 目标）。网站目录本身的主机不是图片主机。ModelScope 在上述目录中用于模型及 Runtime 下载，没有发现实际封面使用，因此未加入。不得仅因某地址出现在模型下载字段或来源介绍中就扩大封面名单。

模型页、首页、合成页及标注页只显示后端返回的本地封面缓存。未缓存、下载失败或地址不符合策略时继续使用原生成图；原重试机制成功后补上封面，没有新增提示或用户操作。本地包内封面及换封面的版本参数保留。商店和广场的前端直连兜底保留；它们共用的后端下载路径也使用该主机检查。

后端通过限量读取最多取得预算加一个探测字节，超过预算即停止，不先收完整响应。缓存写入前检查 JPEG、PNG、WebP 或 GIF 魔数，不保存 HTML、SVG 或其他非图片内容。旧缓存同样检查文件大小和魔数后才复用；现有正常缓存无需迁移。

| 环境变量 | 默认值（同一 JSON 文件） |
| --- | --- |
| `GSV_COVER_MAX_BYTES` | 8388608（8 MiB） |
| `GSV_COVER_CONNECT_TIMEOUT_SECONDS` | 10 秒 |
| `GSV_COVER_REQUEST_TIMEOUT_SECONDS` | 30 秒 |
| `GSV_COVER_MAX_REDIRECTS` | 10 |

未设置、无法解析、零值或不可作加一探测的极值使用默认值。前三项预算及重定向次数继续沿用原下载行为的默认值，改为可配置；允许的主机只从共享 JSON 读取，不增加仅后端可见的环境变量覆盖。修改正式封面来源时，在此记录实测依据并更新共享配置，再同时运行前端封面测试、构建及 Rust 测试。
