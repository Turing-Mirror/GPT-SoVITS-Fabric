<div align="center">

<!-- lang-nav -->
简体中文　　[繁體中文](./docs/readme/README_zh-TW.md)　　[English](./docs/readme/README_en.md)　　[日本語](./docs/readme/README_ja.md)　　[한국어](./docs/readme/README_ko.md)　　[Español](./docs/readme/README_es.md)　　[Français](./docs/readme/README_fr.md)　　[Русский](./docs/readme/README_ru.md)
<!-- lang-nav -->

<p><img src="docs/readme/images/hero.png" alt="GPT-SoVITS Fabric" width="860"></p>

GPT-SoVITS Fabric 是基于 [GPT-SoVITS](https://github.com/RVC-Boss/GPT-SoVITS) 开发的 Windows 语音合成软件。<br>合成、角色管理、标注和训练都在同一个客户端中完成，安装后按引导即可使用。

**[下载 Windows 版](https://www.turingmirror.com/releases/gpt-sovits-fabric/setup.exe)**　　[官网](https://www.turingmirror.com/products/gpt-sovits-fabric/)　　[版本发布](https://github.com/Turing-Mirror/GPT-SoVITS-Fabric/releases)

</div>

## 主要功能

### 语音合成

选择角色和一段 3 到 10 秒的参考音频，输入文本即可合成。支持单条和批量合成、流式输出，也可以加入辅助参考来融合音色。常用参数可以按角色保存，结果导出为 WAV 或 FLAC。

### 推理引擎

默认使用 CUDA 或 CPU 推理，支持 GPT-SoVITS v1 到 v5 系列的角色。也可以下载 Vulkan 资源，通过 [gsv.cpp](https://github.com/KakaruHayate/gsv.cpp) 运行 v5turbo 的中文和日文合成。

### 角色库

每个角色包含 SoVITS 和 GPT 权重、参考音频、标注、封面和推荐参数，作为一个角色包统一管理。角色包可以导入、批量导出，资料、封面和权重都能在软件中修改。

### 标注与训练

标注编辑器在保存前检查缺失音频、空文本、重复条目和语种记号。人声分离、音频切分和自动转写用于整理训练素材。训练流程覆盖从素材准备到 SoVITS 与 GPT 微调的每一步，多个任务可以排队，中断后能够继续。

### 社区资源

在社区页浏览并下载角色包、引擎资源、底模和人声分离模型，下载支持多线程和断点续传。登录 TRM 账号后可以投稿自己的角色。

### 本机 API 与 MCP

随包提供后台服务和 `gpt-sovits-fabric-mcp.exe`，本机程序或支持 MCP 的客户端可以查询角色并发起合成，说明见 [API v1](docs/api-v1.md)。

## 快速开始

1. 安装 GPT-SoVITS Fabric。首次启动时按引导下载运行环境和引擎资源：NVIDIA 显卡选择 CUDA 版，其他显卡选择 CPU 版。
2. 在「社区」下载角色包，或在「模型」导入本地角色包。
3. 打开「合成」，选择角色和参考音频，输入文本后开始合成。

## 社区

| 平台 | 账号 |
| --- | --- |
| 哔哩哔哩 | [图灵镜](https://space.bilibili.com/3546871148579062) |
| 抖音 | [图灵镜](https://v.douyin.com/6NxXcrKK9cc) |
| 小红书 | [图灵镜](https://www.xiaohongshu.com/user/profile/65f56bf1000000000b00e094) |
| YouTube | [图灵镜](https://www.youtube.com/@TuringMirror) |
| QQ 群 | 图灵镜社区，群号 1077458748 |

<details>
<summary>QQ 群二维码</summary>
<br>
<img src="app/src/assets/qq_group.jpg" alt="QQ 群二维码" width="200">
</details>

## 开发

<details>
<summary>架构、开发与测试</summary>

### 架构

桌面外壳使用 Tauri、Rust 和 React，推理与训练由后台进程完成。CUDA 推理、训练和人声分离由内嵌的 Python Worker 执行，Vulkan 推理由本机的 gsv.cpp 服务执行。桌面界面与本机 API 共用同一套任务流程。

```text
GPT-SoVITS Fabric.exe（Tauri + Rust + React，桌面端与本机 API）
    ├─ CUDA、训练、分离  →  Runtime（Python 3.12，PyTorch 2.7.1）+ tools/*_worker.py
    └─ Vulkan 合成       →  gsv_server.exe（gsv.cpp，支持 v5turbo）
```

上游的 Gradio 网页界面随包保留，可在「其他」页启动。

### 环境要求

开发需要 Windows 10 或 11、Node.js 20 及以上、Rust Stable（x86_64-pc-windows-msvc）、Visual Studio C++ 构建工具、WebView2，以及运行构建脚本用的 Python 3.12 及以上。

### 开发与测试

构建步骤、排错和设计约定见 [Windows 开发 v1](docs/development-v1.md) 与 [设计决策记录](docs/DECISIONS.md)，打包与发版见 [发版说明](docs/release.md)。

```bash
cd app && npm test                            # 前端单元测试
cd app/src-tauri && cargo test --locked --lib # Rust 单元测试
cd app && npm run dev                         # 只在浏览器中预览界面
```

</details>

## 许可与声音授权

源码采用 [MIT 许可证](./app/src-tauri/engine-payload/LICENSE)。模型权重、角色包和第三方资源遵循各自的许可协议。使用他人的声音训练或合成前，请先取得本人授权。

## 致谢

- [GPT-SoVITS](https://github.com/RVC-Boss/GPT-SoVITS)：核心声学模型与上游基础。
- [gsv.cpp](https://github.com/KakaruHayate/gsv.cpp)：Vulkan 推理引擎。
- [RVC Fabric](https://github.com/Turing-Mirror/RVC-Fabric)：桌面端架构与界面基础。
- [PyMSS](https://github.com/RVC-Project/Retrieval-based-Voice-Conversion-WebUI)、[Ultimate Vocal Remover](https://github.com/Anjok07/ultimatevocalremovergui)：人声分离引擎与分离模型。
- [FFmpeg](https://github.com/FFmpeg/FFmpeg)、[audio-slicer](https://github.com/openvpi/audio-slicer)：音频处理与切分。
