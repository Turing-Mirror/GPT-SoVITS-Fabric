<div align="center">

<!-- lang-nav -->
[简体中文](../../README.md)　　[繁體中文](./README_zh-TW.md)　　[English](./README_en.md)　　日本語　　[한국어](./README_ko.md)　　[Español](./README_es.md)　　[Français](./README_fr.md)　　[Русский](./README_ru.md)
<!-- lang-nav -->

<p><img src="images/hero.png" alt="GPT-SoVITS Fabric" width="860"></p>

GPT-SoVITS Fabric は、[GPT-SoVITS](https://github.com/RVC-Boss/GPT-SoVITS) を基に開発された Windows 向けの音声合成ソフトウェアです。<br>音声合成、キャラクター管理、注釈、学習を一つのクライアントで行えます。インストール後は、案内に従って利用を開始できます。

**[Windows 版をダウンロード](https://www.turingmirror.com/releases/gpt-sovits-fabric/setup.exe)**　　[公式サイト](https://www.turingmirror.com/products/gpt-sovits-fabric/)　　[リリース](https://github.com/Turing-Mirror/GPT-SoVITS-Fabric/releases)

</div>

## 主な機能

### 音声合成

キャラクターと 3 秒から 10 秒の参照音声を選び、テキストを入力すると音声を合成できます。個別合成、一括合成、ストリーミング出力に対応しており、補助の参照音声を追加して声質を混ぜることもできます。よく使うパラメーターはキャラクターごとに保存でき、結果は WAV または FLAC で書き出せます。

### 推論エンジン

標準では CUDA または CPU で推論を実行し、GPT-SoVITS v1 から v5 系列のキャラクターに対応しています。Vulkan リソースをダウンロードすると、[gsv.cpp](https://github.com/KakaruHayate/gsv.cpp) を通じて v5turbo による中国語と日本語の音声合成も行えます。

### キャラクターライブラリ

各キャラクターには SoVITS と GPT の重み、参照音声、注釈、カバー画像、推奨パラメーターが含まれ、一つのキャラクターパッケージとして管理されます。キャラクターパッケージはインポートや一括エクスポートができ、情報、カバー画像、重みはソフトウェア内で変更できます。

### 注釈と学習

注釈エディターは、保存前に音声の欠落、空のテキスト、重複する項目、言語タグを確認します。ボーカル分離、音声分割、自動文字起こしを使って学習素材を整理できます。学習フローは素材の準備から SoVITS と GPT のファインチューニングまでの各段階を網羅しており、複数のタスクをキューに登録し、中断後に再開できます。

### コミュニティのリソース

コミュニティページで、キャラクターパッケージ、エンジンリソース、ベースモデル、ボーカル分離モデルを閲覧してダウンロードできます。ダウンロードはマルチスレッドと中断後の再開に対応しています。TRM のアカウントでログインすると、自分のキャラクターを投稿できます。

### ローカル API と MCP

バックグラウンドサービスと `gpt-sovits-fabric-mcp.exe` が同梱されており、ローカルプログラムや MCP 対応クライアントからキャラクター情報の取得や合成の開始ができます。詳細は [API v1](../api-v1.md) を参照してください。

## クイックスタート

1. GPT-SoVITS Fabric をインストールします。初回起動時に案内に従ってランタイムとエンジンリソースをダウンロードします。NVIDIA 製のグラフィックスカードでは CUDA 版、それ以外のグラフィックスカードでは CPU 版を選択します。
2. 「コミュニティ」でキャラクターパッケージをダウンロードするか、「モデル」でローカルのキャラクターパッケージをインポートします。
3. 「合成」を開き、キャラクターと参照音声を選択して、テキストを入力した後に合成を開始します。

## コミュニティ

| プラットフォーム | アカウント |
| --- | --- |
| ビリビリ | [图灵镜](https://space.bilibili.com/3546871148579062) |
| ドウイン | [图灵镜](https://v.douyin.com/6NxXcrKK9cc) |
| 小紅書 | [图灵镜](https://www.xiaohongshu.com/user/profile/65f56bf1000000000b00e094) |
| YouTube | [图灵镜](https://www.youtube.com/@TuringMirror) |
| QQ グループ | 图灵镜コミュニティ、グループ番号 1077458748 |

<details>
<summary>QQ グループの QR コード</summary>
<br>
<img src="../../app/src/assets/qq_group.jpg" alt="QQ グループの QR コード" width="200">
</details>

## 開発

<details>
<summary>アーキテクチャ、開発、テスト</summary>

### アーキテクチャ

デスクトップシェルには Tauri、Rust、React を使用し、推論と学習はバックグラウンドプロセスで実行します。CUDA 推論、学習、ボーカル分離は組み込みの Python ワーカーが担当し、Vulkan 推論はローカルの gsv.cpp サービスが担当します。デスクトップ画面とローカル API は、同じタスク処理フローを共有しています。

```text
GPT-SoVITS Fabric.exe（Tauri + Rust + React、デスクトップクライアントとローカル API）
    ├─ CUDA、学習、分離  →  Runtime（Python 3.12、PyTorch 2.7.1）+ tools/*_worker.py
    └─ Vulkan 音声合成   →  gsv_server.exe（gsv.cpp、v5turbo に対応）
```

上流プロジェクトの Gradio ウェブインターフェースも同梱されており、「その他」ページから起動できます。

### 環境要件

開発には Windows 10 または 11、Node.js 20 以降、Rust Stable（x86_64-pc-windows-msvc）、Visual Studio C++ ビルドツール、WebView2、およびビルドスクリプトを実行するための Python 3.12 以降が必要です。

### 開発とテスト

ビルド手順、トラブルシューティング、設計上の取り決めについては、[Windows 開発 v1](../development-v1.md) と[設計判断の記録](../DECISIONS.md)を参照してください。パッケージ化とリリースについては、[リリースガイド](../release.md)を参照してください。

```bash
cd app && npm test                            # フロントエンドの単体テスト
cd app/src-tauri && cargo test --locked --lib # Rust の単体テスト
cd app && npm run dev                         # ブラウザーでのみ画面をプレビュー
```

</details>

## ライセンスと音声の利用許諾

ソースコードには [MIT ライセンス](../../app/src-tauri/engine-payload/LICENSE)を適用しています。モデルの重み、キャラクターパッケージ、サードパーティーのリソースには、それぞれのライセンスが適用されます。他人の声を使って学習や合成を行う前に、本人の許可を得てください。

## 謝辞

- [GPT-SoVITS](https://github.com/RVC-Boss/GPT-SoVITS) は、中核となる音響モデルと上流の基盤を提供しています。
- [gsv.cpp](https://github.com/KakaruHayate/gsv.cpp) は、Vulkan 推論エンジンを提供しています。
- [RVC Fabric](https://github.com/Turing-Mirror/RVC-Fabric) は、デスクトップのアーキテクチャと画面の基盤を提供しています。
- [PyMSS](https://github.com/RVC-Project/Retrieval-based-Voice-Conversion-WebUI) と [Ultimate Vocal Remover](https://github.com/Anjok07/ultimatevocalremovergui) は、ボーカル分離エンジンと分離モデルを提供しています。
- [FFmpeg](https://github.com/FFmpeg/FFmpeg) と [audio-slicer](https://github.com/openvpi/audio-slicer) は、音声処理と音声分割の機能を提供しています。
