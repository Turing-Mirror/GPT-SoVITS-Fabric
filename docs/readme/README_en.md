<div align="center">

<!-- lang-nav -->
[简体中文](../../README.md)　　[繁體中文](./README_zh-TW.md)　　English　　[日本語](./README_ja.md)　　[한국어](./README_ko.md)　　[Español](./README_es.md)　　[Français](./README_fr.md)　　[Русский](./README_ru.md)
<!-- lang-nav -->

<p><img src="images/hero.png" alt="GPT-SoVITS Fabric" width="860"></p>

GPT-SoVITS Fabric is a Windows speech synthesis application built on [GPT-SoVITS](https://github.com/RVC-Boss/GPT-SoVITS).<br>Synthesis, character management, annotation, and training are all handled in one client. After installation, follow the setup guide to get started.

**[Download for Windows](https://www.turingmirror.com/releases/gpt-sovits-fabric/setup.exe)**　　[Official website](https://www.turingmirror.com/products/gpt-sovits-fabric/)　　[Releases](https://github.com/Turing-Mirror/GPT-SoVITS-Fabric/releases)

</div>

## Main features

### Speech synthesis

Select a character and a reference audio clip lasting 3 to 10 seconds, then enter text to synthesize speech. The application supports individual and batch synthesis, streaming output, and additional reference audio to blend voice timbres. Frequently used parameters can be saved for each character, and results can be exported as WAV or FLAC.

### Inference engines

By default, inference runs on CUDA or the CPU and supports characters from the GPT-SoVITS v1 through v5 series. You can also download the Vulkan resources to synthesize Chinese and Japanese speech with v5turbo through [gsv.cpp](https://github.com/KakaruHayate/gsv.cpp).

### Character library

Each character includes SoVITS and GPT weights, reference audio, annotations, cover art, and recommended parameters, all managed as a single character package. You can import character packages and export multiple packages at once. Their information, cover art, and weights can all be edited in the application.

### Annotation and training

The annotation editor checks for missing audio, empty text, and duplicate entries, and validates language tags before saving. Vocal separation, audio slicing, and automatic transcription help prepare training material. The training workflow covers every step from preparing material to fine-tuning SoVITS and GPT. Multiple tasks can be queued and resumed after an interruption.

### Community resources

Browse and download character packages, engine resources, base models, and vocal separation models on the community page. Downloads support multiple threads and can resume after an interruption. Sign in to your TRM account to submit your own characters.

### Local API and MCP

The application includes a background service and `gpt-sovits-fabric-mcp.exe`. Local programs and clients that support MCP can query characters and start synthesis. See [API v1](../api-v1.md) for details.

## Quick start

1. Install GPT-SoVITS Fabric. On the first launch, follow the guide to download the runtime and engine resources. Choose the CUDA version for an NVIDIA graphics card and the CPU version for other graphics cards.
2. Download a character package from “Community”, or import a local character package in “Models”.
3. Open “Synthesize”, select a character and reference audio, enter your text, and start synthesis.

## Community

| Platform | Account |
| --- | --- |
| Bilibili | [Turing Mirror](https://space.bilibili.com/3546871148579062) |
| Douyin | [Turing Mirror](https://v.douyin.com/6NxXcrKK9cc) |
| Xiaohongshu | [Turing Mirror](https://www.xiaohongshu.com/user/profile/65f56bf1000000000b00e094) |
| YouTube | [Turing Mirror](https://www.youtube.com/@TuringMirror) |
| QQ group | Turing Mirror community, group number 1077458748 |

<details>
<summary>QQ group QR code</summary>
<br>
<img src="../../app/src/assets/qq_group.jpg" alt="QQ group QR code" width="200">
</details>

## Development

<details>
<summary>Architecture, development, and testing</summary>

### Architecture

The desktop shell uses Tauri, Rust, and React, while inference and training run in background processes. An embedded Python worker handles CUDA inference, training, and vocal separation. A local gsv.cpp service handles Vulkan inference. The desktop interface and local API share the same task workflow.

```text
GPT-SoVITS Fabric.exe (Tauri + Rust + React, desktop client and local API)
    ├─ CUDA, training, separation  →  Runtime (Python 3.12, PyTorch 2.7.1) + tools/*_worker.py
    └─ Vulkan synthesis           →  gsv_server.exe (gsv.cpp, supports v5turbo)
```

The upstream Gradio web interface is included and can be launched from the “More” page.

### Requirements

Development requires Windows 10 or 11, Node.js 20 or later, Rust Stable (x86_64-pc-windows-msvc), Visual Studio C++ Build Tools, WebView2, and Python 3.12 or later to run the build scripts.

### Development and testing

For build steps, troubleshooting, and design conventions, see [Windows development v1](../development-v1.md) and the [design decision log](../DECISIONS.md). For packaging and releases, see the [release guide](../release.md).

```bash
cd app && npm test                            # Frontend unit tests
cd app/src-tauri && cargo test --locked --lib # Rust unit tests
cd app && npm run dev                         # Preview the interface in a browser only
```

</details>

## License and permission to use voices

The source code is licensed under the [MIT License](../../app/src-tauri/engine-payload/LICENSE). Model weights, character packages, and third-party resources are subject to their respective licenses. Obtain permission from the person whose voice you intend to use before training or synthesizing with it.

## Acknowledgments

- [GPT-SoVITS](https://github.com/RVC-Boss/GPT-SoVITS) provides the core acoustic models and upstream foundation.
- [gsv.cpp](https://github.com/KakaruHayate/gsv.cpp) provides the Vulkan inference engine.
- [RVC Fabric](https://github.com/Turing-Mirror/RVC-Fabric) provides the foundation for the desktop architecture and interface.
- [PyMSS](https://github.com/RVC-Project/Retrieval-based-Voice-Conversion-WebUI) and [Ultimate Vocal Remover](https://github.com/Anjok07/ultimatevocalremovergui) provide vocal separation engines and models.
- [FFmpeg](https://github.com/FFmpeg/FFmpeg) and [audio-slicer](https://github.com/openvpi/audio-slicer) provide audio processing and slicing.
