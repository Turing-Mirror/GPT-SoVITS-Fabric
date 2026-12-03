# 独立 API v1

软件提供独立的本机 API 与 MCP。只安装 GPT-SoVITS Fabric 即可使用，不需要账号或其他产品。主程序拥有推理内核和任务；API 与图形界面共用现有 worker。

## 启动和发现

安装器完成安装时登记当前安装，便携版本在首次运行时登记。也可使用 --register-api 只登记，--print-api-manifest 输出完整能力与 JSON Schema，--headless 启动后台服务。开发环境可用 --product-root 指定本软件的数据与运行环境目录。

Windows 登记位于 %APPDATA%/TuringMirror/installed，运行记录位于 apps。多个安装按实例 ID 区分。客户端使用登记的随机回环端口与 Bearer 凭据；不固定端口，也不向网页或前端提供该凭据。该凭据仅供当前系统用户的本机程序使用。

## MCP

软件随包包含 gpt-sovits-fabric-mcp.exe。将它配置为 stdio MCP server：

    {
      "mcpServers": {
        "audio": {
          "command": "C:/Apps/gpt-sovits-fabric/gpt-sovits-fabric-mcp.exe"
        }
      }
    }

开发构建或自定义路径可增加 args: ["--app", "主程序完整路径"]；已登记的多个安装可用 --install 指定实例 ID。bridge 只启动并连接本软件。

tools/list 返回可调用能力、输入 JSON Schema、任务返回格式及最终结果 Schema。app_status、resources_list、jobs_list、job_get、job_cancel 为通用工具。

| MCP 工具 | 用途 |
| --- | --- |
| gsv_characters | 查询真实角色、权重与参考音频 |
| gsv_synthesize | 使用所选角色合成语音 |

gsv_synthesize 接收 roleId、text、referenceAudio、referenceText、referenceLanguage，以及 backend、parameters、format、outputDirectory 等可选参数，具体必填项由 tools/list 的 Schema 给出。先用 gsv_characters 查看已有角色及可用参考资料。

`backend` 默认 `cuda`，使用 Fabric 原版推理。传 `vulkan` 使用 gsv.cpp，支持 Windows 上的 V5 Turbo 角色、中文和日文、单条参考音频和完整 WAV 输出。请先在合成页安装 Vulkan 推理资源。首次使用该角色时，应用将权重转换为本机 GGUF 缓存。`vulkan_unsupported` 表示请求超出此引擎支持范围，`vulkan_resources_missing` 表示需要安装资源。任务返回的 `timing.backend` 记录所用引擎。

音频操作立即返回 jobId，使用 job_get 读取进度和结果。断开 MCP 不会取消任务。job_cancel 只请求取消指定任务，最终状态通过 job_get 确认。输出位于独立任务目录；完成的 artifacts 包含真实路径、格式、采样率、声道及长度。

## 原始 API

使用 WebSocket JSON-RPC 2.0，方法包括 app.hello、app.manifest、app.status、res.list、res.get、cap.call、job.list、job.get、job.cancel、app.show、app.quit。完整契约见 [trm-app-protocol](https://github.com/Turing-Mirror/trm-app-protocol/blob/main/docs/protocol-v1.md)。

cap.call 接收 capability、arguments，以及可选 clientId/requestId。相同客户端及 requestId 返回已有任务，便于重连。服务器验证输入 Schema，不把参数错误包装成已成功的任务。进程中断后，未完成任务记录为 interrupted，不伪造推理断点续跑。

运行依赖和模型沿用本软件现有安装流程。API 不自行下载模型，不代替用户选择音色。未安装运行环境或指定资源不存在时返回实际错误。

## OpenAI 兼容接口

只支持 OpenAI 语音接口的软件可以使用本软件的角色朗读。在「其他」页的「API 与 MCP」中开启「OpenAI 兼容接口」，复制地址，填入该软件的接口地址（Base URL），再将同处显示的 API 密钥填入 API Key。默认端口为 9881，可以在同一处修改。

接口只监听本机 127.0.0.1，局域网中的其他设备无法访问。软件以 `--headless` 启动时，已开启的接口同样启动。

所有数据接口都需要 `Authorization: Bearer <API 密钥>`。密钥按实例保存在操作系统凭据库中，重启后保持不变；迁移安装目录时会生成新密钥。凭据库不可用时接口停止启动。Host 必须是本机回环地址；语音 POST 必须使用 `Content-Type: application/json`。OPTIONS 仅返回浏览器预检信息，不读取角色或执行合成。API 密钥只通过本机应用设置提供，局域网命令不允许读取或修改此设置。

| 方法与路径 | 用途 |
| --- | --- |
| GET /v1/models | 返回模型 `gpt-sovits` |
| GET /v1/audio/voices | 返回可用角色的 id 与名称 |
| POST /v1/audio/speech | 合成语音，直接返回音频 |

`POST /v1/audio/speech` 接收以下字段：

| 字段 | 说明 |
| --- | --- |
| input | 必填，要朗读的文字，最多 4096 个字符 |
| voice | 必填，角色 id 或角色名称（名称不区分大小写） |
| response_format | mp3（默认）、wav、flac、opus、aac、pcm；pcm 为 24 kHz、16 位、单声道 |
| speed | 可选，0.5 至 2.0 |
| model | 可以填写任意值 |

参考音频使用合成页为该角色选中的主参考；未选择时使用该角色列表中的第一条。参数依次采用角色作者的推荐值和用户在合成页保存的值，请求中的 speed 最后生效。同一时间只处理一个合成请求，界面或其他接口正在合成时，请求最多等待 120 秒。

示例：

    curl http://127.0.0.1:9881/v1/audio/speech -H "Authorization: Bearer <设置中的 API 密钥>" -H "Content-Type: application/json" -d "{\"model\":\"gpt-sovits\",\"voice\":\"角色名称\",\"input\":\"你好。\"}" -o out.mp3

出错时返回 OpenAI 格式的 `error` 对象。`runtime_missing` 表示尚未安装运行环境，`no_reference` 表示该角色没有参考音频，`reference_length` 表示该角色的参考音频不在 3 至 10 秒之间，需要在合成页换一条参考，`busy` 表示等待超时，`audio_tools_missing` 表示缺少转换 mp3、opus、aac、pcm 所需的音频工具。

`unauthorized`（401）表示缺少或错误的密钥，`host_rejected`（403）表示 Host 不是回环地址，`content_type_rejected`（415）表示语音请求类型不是 JSON。

## 界面适配

Manifest 同时发布原前端入口和通用 Host 协议，供原生容器加载软件实际页面。UI 命令桥接不作为 Agent 的任意执行工具暴露。托管适配仍在 Neptune 验证；普通独立窗口和 API 可分别使用。

## 开发验证

从 app 运行 npm ci、npm run build，再在 app/src-tauri 运行 cargo build --bins -j 1。Tauri 根据 Cargo 的 bin 列表打包主程序及 MCP。没有增加正式版的账号入口。

可使用协议仓库的 examples/mcp-smoke.mjs 验证初始化、能力列表、真实资源及任务查询。音频验收需要本机运行环境和模型；构建通过不代替实际音频试听。

### 前端运行接口适配

Vite 使用固定版本的 `trm-app-protocol/vite` 插件处理 Tauri API 模块。页面存在通用 Host 连接时，调用通过该连接转发；普通独立窗口继续调用本软件的 Tauri 接口。适配不覆盖容器中已有的只读全局对象。

修改前端配置后应重新构建并同步实际运行目录中的 `frontend`。验证包含模型列表、运行状态、页面切换和工具入口；不能仅凭构建成功判断集成可用。

开发、构建和预览脚本明确指定 `vite.config.ts`，避免以前生成的同名 JavaScript 配置覆盖当前配置。
