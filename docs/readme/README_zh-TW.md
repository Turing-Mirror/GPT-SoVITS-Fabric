<div align="center">

<!-- lang-nav -->
[简体中文](../../README.md)　　繁體中文　　[English](./README_en.md)　　[日本語](./README_ja.md)　　[한국어](./README_ko.md)　　[Español](./README_es.md)　　[Français](./README_fr.md)　　[Русский](./README_ru.md)
<!-- lang-nav -->

<p><img src="images/hero.png" alt="GPT-SoVITS Fabric" width="860"></p>

GPT-SoVITS Fabric 是以 [GPT-SoVITS](https://github.com/RVC-Boss/GPT-SoVITS) 為基礎開發的 Windows 語音合成軟體。<br>合成、角色管理、標註和訓練都在同一個用戶端中完成，安裝後依照引導即可使用。

**[下載 Windows 版](https://www.turingmirror.com/releases/gpt-sovits-fabric/setup.exe)**　　[官方網站](https://www.turingmirror.com/products/gpt-sovits-fabric/)　　[版本發布](https://github.com/Turing-Mirror/GPT-SoVITS-Fabric/releases)

</div>

## 主要功能

### 語音合成

選擇角色和一段 3 到 10 秒的參考音訊，輸入文字即可合成。支援單筆與批次合成、串流輸出，也可以加入輔助參考音訊來融合音色。常用參數可以依角色儲存，結果可匯出為 WAV 或 FLAC。

### 推論引擎

預設使用 CUDA 或 CPU 推論，支援 GPT-SoVITS v1 到 v5 系列的角色。也可以下載 Vulkan 資源，透過 [gsv.cpp](https://github.com/KakaruHayate/gsv.cpp) 執行 v5turbo 的中文與日文合成。

### 角色庫

每個角色包含 SoVITS 與 GPT 權重、參考音訊、標註、封面及建議參數，統一以角色套件管理。角色套件可以匯入及批次匯出，資料、封面和權重都能在軟體中修改。

### 標註與訓練

標註編輯器會在儲存前檢查缺少的音訊、空白文字、重複項目和語言標記。人聲分離、音訊切分和自動轉錄可用於整理訓練素材。訓練流程涵蓋從素材準備到 SoVITS 與 GPT 微調的每個步驟，多項任務可以排入佇列，並在中斷後繼續執行。

### 社群資源

在社群頁面瀏覽並下載角色套件、引擎資源、基礎模型和人聲分離模型，下載支援多執行緒與斷點續傳。登入 TRM 帳號後可以投稿自己的角色。

### 本機 API 與 MCP

軟體隨附背景服務和 `gpt-sovits-fabric-mcp.exe`，本機程式或支援 MCP 的用戶端可以查詢角色並啟動合成，說明請參閱 [API v1](../api-v1.md)。

## 快速開始

1. 安裝 GPT-SoVITS Fabric。首次啟動時依照引導下載執行環境和引擎資源：NVIDIA 顯示卡請選擇 CUDA 版，其他顯示卡請選擇 CPU 版。
2. 在「社群」下載角色套件，或在「模型」匯入本機角色套件。
3. 開啟「合成」，選擇角色和參考音訊，輸入文字後開始合成。

## 社群

| 平台 | 帳號 |
| --- | --- |
| 嗶哩嗶哩 | [圖靈鏡](https://space.bilibili.com/3546871148579062) |
| 抖音 | [圖靈鏡](https://v.douyin.com/6NxXcrKK9cc) |
| 小紅書 | [圖靈鏡](https://www.xiaohongshu.com/user/profile/65f56bf1000000000b00e094) |
| YouTube | [圖靈鏡](https://www.youtube.com/@TuringMirror) |
| QQ 群組 | 圖靈鏡社群，群組號碼 1077458748 |

<details>
<summary>QQ 群組 QR Code</summary>
<br>
<img src="../../app/src/assets/qq_group.jpg" alt="QQ 群組 QR Code" width="200">
</details>

## 開發

<details>
<summary>架構、開發與測試</summary>

### 架構

桌面外殼使用 Tauri、Rust 和 React，推論與訓練由背景程序執行。CUDA 推論、訓練和人聲分離由內嵌的 Python Worker 執行，Vulkan 推論則由本機的 gsv.cpp 服務執行。桌面介面與本機 API 共用同一套任務流程。

```text
GPT-SoVITS Fabric.exe（Tauri + Rust + React，桌面用戶端與本機 API）
    ├─ CUDA、訓練、分離  →  Runtime（Python 3.12，PyTorch 2.7.1）+ tools/*_worker.py
    └─ Vulkan 合成       →  gsv_server.exe（gsv.cpp，支援 v5turbo）
```

軟體保留了上游的 Gradio 網頁介面，可在「其他」頁面啟動。

### 環境需求

開發需要 Windows 10 或 11、Node.js 20 以上版本、Rust Stable（x86_64-pc-windows-msvc）、Visual Studio C++ 建置工具、WebView2，以及用於執行建置指令碼的 Python 3.12 以上版本。

### 開發與測試

建置步驟、疑難排解和設計慣例請參閱 [Windows 開發 v1](../development-v1.md) 與 [設計決策紀錄](../DECISIONS.md)，封裝與發行請參閱 [發行說明](../release.md)。

```bash
cd app && npm test                            # 前端單元測試
cd app/src-tauri && cargo test --locked --lib # Rust 單元測試
cd app && npm run dev                         # 僅在瀏覽器中預覽介面
```

</details>

## 授權條款與聲音使用授權

原始碼採用 [MIT 授權條款](../../app/src-tauri/engine-payload/LICENSE)。模型權重、角色套件和第三方資源遵循各自的授權條款。使用他人的聲音進行訓練或合成前，請先取得本人授權。

## 致謝

- [GPT-SoVITS](https://github.com/RVC-Boss/GPT-SoVITS) 提供核心聲學模型與上游基礎。
- [gsv.cpp](https://github.com/KakaruHayate/gsv.cpp) 提供 Vulkan 推論引擎。
- [RVC Fabric](https://github.com/Turing-Mirror/RVC-Fabric) 提供桌面端架構與介面基礎。
- [PyMSS](https://github.com/RVC-Project/Retrieval-based-Voice-Conversion-WebUI) 與 [Ultimate Vocal Remover](https://github.com/Anjok07/ultimatevocalremovergui) 提供人聲分離引擎與分離模型。
- [FFmpeg](https://github.com/FFmpeg/FFmpeg) 與 [audio-slicer](https://github.com/openvpi/audio-slicer) 提供音訊處理與切分功能。
