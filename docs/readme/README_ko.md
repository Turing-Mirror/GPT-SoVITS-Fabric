<div align="center">

<!-- lang-nav -->
[简体中文](../../README.md)　　[繁體中文](./README_zh-TW.md)　　[English](./README_en.md)　　[日本語](./README_ja.md)　　한국어　　[Español](./README_es.md)　　[Français](./README_fr.md)　　[Русский](./README_ru.md)
<!-- lang-nav -->

<p><img src="images/hero.png" alt="GPT-SoVITS Fabric" width="860"></p>

GPT-SoVITS Fabric은 [GPT-SoVITS](https://github.com/RVC-Boss/GPT-SoVITS)를 기반으로 개발한 Windows용 음성 합성 소프트웨어입니다.<br>합성, 캐릭터 관리, 라벨링, 학습을 하나의 클라이언트에서 수행할 수 있으며, 설치 후 안내에 따라 사용할 수 있습니다.

**[Windows 버전 다운로드](https://www.turingmirror.com/releases/gpt-sovits-fabric/setup.exe)**　　[공식 웹사이트](https://www.turingmirror.com/products/gpt-sovits-fabric/)　　[릴리스](https://github.com/Turing-Mirror/GPT-SoVITS-Fabric/releases)

</div>

## 주요 기능

### 음성 합성

캐릭터와 3초에서 10초 길이의 참조 오디오를 선택하고 텍스트를 입력하면 음성을 합성할 수 있습니다. 개별 합성, 일괄 합성, 스트리밍 출력을 지원하며, 보조 참조 오디오를 추가하여 음색을 혼합할 수도 있습니다. 자주 사용하는 매개변수는 캐릭터별로 저장할 수 있으며, 결과는 WAV 또는 FLAC으로 내보낼 수 있습니다.

### 추론 엔진

기본적으로 CUDA 또는 CPU로 추론을 실행하며, GPT-SoVITS v1부터 v5 계열까지의 캐릭터를 지원합니다. Vulkan 리소스를 다운로드하면 [gsv.cpp](https://github.com/KakaruHayate/gsv.cpp)를 통해 v5turbo로 중국어와 일본어 음성을 합성할 수도 있습니다.

### 캐릭터 라이브러리

각 캐릭터에는 SoVITS와 GPT 가중치, 참조 오디오, 라벨, 표지 이미지, 권장 매개변수가 포함되며, 하나의 캐릭터 패키지로 관리됩니다. 캐릭터 패키지를 가져오거나 여러 패키지를 한 번에 내보낼 수 있으며, 정보, 표지 이미지, 가중치를 모두 소프트웨어에서 수정할 수 있습니다.

### 라벨링 및 학습

라벨링 편집기는 저장하기 전에 누락된 오디오, 빈 텍스트, 중복 항목, 언어 태그를 확인합니다. 보컬 분리, 오디오 분할, 자동 전사 기능으로 학습 자료를 정리할 수 있습니다. 학습 과정은 자료 준비부터 SoVITS와 GPT 미세 조정까지 모든 단계를 포함하며, 여러 작업을 대기열에 추가하고 중단 후 다시 진행할 수 있습니다.

### 커뮤니티 리소스

커뮤니티 페이지에서 캐릭터 패키지, 엔진 리소스, 기본 모델, 보컬 분리 모델을 살펴보고 다운로드할 수 있습니다. 다운로드는 멀티스레드와 이어받기를 지원합니다. TRM 계정으로 로그인하면 자신의 캐릭터를 제출할 수 있습니다.

### 로컬 API 및 MCP

백그라운드 서비스와 `gpt-sovits-fabric-mcp.exe`가 함께 제공됩니다. 로컬 프로그램이나 MCP를 지원하는 클라이언트에서 캐릭터를 조회하고 합성을 시작할 수 있습니다. 자세한 내용은 [API v1](../api-v1.md)을 참조하십시오.

## 빠른 시작

1. GPT-SoVITS Fabric을 설치합니다. 처음 실행할 때 안내에 따라 런타임과 엔진 리소스를 다운로드합니다. NVIDIA 그래픽 카드는 CUDA 버전을 선택하고, 다른 그래픽 카드는 CPU 버전을 선택합니다.
2. “커뮤니티”에서 캐릭터 패키지를 다운로드하거나 “모델”에서 로컬 캐릭터 패키지를 가져옵니다.
3. “합성”을 열고 캐릭터와 참조 오디오를 선택한 다음, 텍스트를 입력하고 합성을 시작합니다.

## 커뮤니티

| 플랫폼 | 계정 |
| --- | --- |
| 빌리빌리 | [图灵镜](https://space.bilibili.com/3546871148579062) |
| 더우인 | [图灵镜](https://v.douyin.com/6NxXcrKK9cc) |
| 샤오홍슈 | [图灵镜](https://www.xiaohongshu.com/user/profile/65f56bf1000000000b00e094) |
| YouTube | [图灵镜](https://www.youtube.com/@TuringMirror) |
| QQ 그룹 | 图灵镜 커뮤니티, 그룹 번호 1077458748 |

<details>
<summary>QQ 그룹 QR 코드</summary>
<br>
<img src="../../app/src/assets/qq_group.jpg" alt="QQ 그룹 QR 코드" width="200">
</details>

## 개발

<details>
<summary>아키텍처, 개발 및 테스트</summary>

### 아키텍처

데스크톱 셸은 Tauri, Rust, React를 사용하며, 추론과 학습은 백그라운드 프로세스에서 실행됩니다. 내장 Python 워커가 CUDA 추론, 학습, 보컬 분리를 수행하고, 로컬 gsv.cpp 서비스가 Vulkan 추론을 수행합니다. 데스크톱 인터페이스와 로컬 API는 동일한 작업 처리 흐름을 공유합니다.

```text
GPT-SoVITS Fabric.exe (Tauri + Rust + React, 데스크톱 클라이언트 및 로컬 API)
    ├─ CUDA, 학습, 분리  →  Runtime (Python 3.12, PyTorch 2.7.1) + tools/*_worker.py
    └─ Vulkan 합성      →  gsv_server.exe (gsv.cpp, v5turbo 지원)
```

업스트림 프로젝트의 Gradio 웹 인터페이스도 포함되어 있으며, “기타” 페이지에서 실행할 수 있습니다.

### 환경 요구 사항

개발에는 Windows 10 또는 11, Node.js 20 이상, Rust Stable(x86_64-pc-windows-msvc), Visual Studio C++ 빌드 도구, WebView2, 빌드 스크립트 실행을 위한 Python 3.12 이상이 필요합니다.

### 개발 및 테스트

빌드 절차, 문제 해결, 설계 규칙은 [Windows 개발 v1](../development-v1.md)과 [설계 결정 기록](../DECISIONS.md)을 참조하십시오. 패키징과 릴리스에 관한 내용은 [릴리스 가이드](../release.md)를 참조하십시오.

```bash
cd app && npm test                            # 프런트엔드 단위 테스트
cd app/src-tauri && cargo test --locked --lib # Rust 단위 테스트
cd app && npm run dev                         # 브라우저에서만 인터페이스 미리 보기
```

</details>

## 라이선스 및 음성 사용 허가

소스 코드에는 [MIT 라이선스](../../app/src-tauri/engine-payload/LICENSE)가 적용됩니다. 모델 가중치, 캐릭터 패키지, 타사 리소스는 각각의 라이선스를 따릅니다. 다른 사람의 목소리로 학습하거나 음성을 합성하기 전에 해당 당사자의 허가를 받으십시오.

## 감사의 글

- [GPT-SoVITS](https://github.com/RVC-Boss/GPT-SoVITS)는 핵심 음향 모델과 업스트림 기반을 제공합니다.
- [gsv.cpp](https://github.com/KakaruHayate/gsv.cpp)는 Vulkan 추론 엔진을 제공합니다.
- [RVC Fabric](https://github.com/Turing-Mirror/RVC-Fabric)은 데스크톱 아키텍처와 인터페이스의 기반을 제공합니다.
- [PyMSS](https://github.com/RVC-Project/Retrieval-based-Voice-Conversion-WebUI)와 [Ultimate Vocal Remover](https://github.com/Anjok07/ultimatevocalremovergui)는 보컬 분리 엔진과 분리 모델을 제공합니다.
- [FFmpeg](https://github.com/FFmpeg/FFmpeg)와 [audio-slicer](https://github.com/openvpi/audio-slicer)는 오디오 처리와 분할 기능을 제공합니다.
