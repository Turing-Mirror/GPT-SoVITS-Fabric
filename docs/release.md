# GPT-SoVITS Fabric 发版

整体流程和两款 Fabric 共用的地址见官网仓库 `docs/fabric-release-v1.md`。本文写 GPT-SoVITS Fabric 的具体操作。

使用 `scripts/publish_asset.py` 上传 CNB 附件前，维护者在当前终端设置 `CNB_TOKEN` 环境变量，或由 CI 的秘密变量注入。脚本只从环境读取令牌，不从本机文件或 Git 配置提取。不要将令牌值写入仓库或命令记录。

安全修复 v1b 同时修改了原生程序和 Python 负载，首次交付须使用完整安装包。构建前运行 `python scripts/prepare_engine_payload.py --check`；重新获取上游负载时，准备脚本会重新应用受限模型加载和本机 Gradio 认证入口。发布后，已使用 OpenAI 接口的客户端需要从应用设置复制新密钥。

## 安全更新格式 v1

安装包和界面补丁现在均需发布者签名。使用现有 Tauri 更新公钥和 release 环境的 `TAURI_SIGNING_PRIVATE_KEY`、`TAURI_SIGNING_PRIVATE_KEY_PASSWORD`；不创建第二套正式密钥。

工作流同时构建 `GPT-SoVITS-Fabric-GUI-X.Y.Z.zip`。release job 用 `tauri signer sign` 分别签名文件及其 `.manifest.json`，再生成 `.release.json`。清单签名绑定 `product`（Tauri identifier）、`version`、`package_type`、`sha256`、`min_app_version`；包文件另有独立 `signature`。客户端在解压前验证两份签名，仅接受比程序和已认证界面版本更高的版本。

界面补丁的最低程序版本由 workflow 输入 `gui_min_app_version` 设置，留空时为本次发布版本。它必须是确实支持此界面命令的最低原生版本；不应为绕过检查而调低。安装包的最低版本配置为 workflow 的 `FULL_UPDATE_MIN_VERSION`，默认 `0.0.0`。

本地构建和签名示例：

```powershell
python scripts/build_gui_patch.py
node scripts/sign_update.mjs --sign dist/GPT-SoVITS-Fabric-GUI-X.Y.Z.zip X.Y.Z gui_patch 最低程序版本
node scripts/sign_update.mjs --verify dist/GPT-SoVITS-Fabric-GUI-X.Y.Z.zip
```

运行签名前应在环境中提供现有签名秘密；不要将它写进命令行、清单或仓库。`.release.json` 中的 `signature`、`signed_manifest`、`manifest_signature`、`min_app_version`、`package_type` 必须原样复制到发布仓 `catalog/sources.json` 的 `app` 段。`signed_manifest` 是已签名的精确 UTF-8 字符串，不得重新排版。GUI 补丁还需将 `app.url` 指向相应 ZIP；`app.version`、`sha256`、大小与该补丁一致。`build_catalog.py` 保留这些字段，`cnb_release.py` 会下载并核对完整安装包的 `.release.json` 后再更新清单。

首次交付本修复应使用完整安装包。新的客户端会拒绝旧的无签名清单和补丁；仅在网站填 SHA-256 不足以恢复更新。签名后的文件可放在现有下载镜像，镜像不持有签名密钥。本任务只修改本地脚本与 CI，没有发布或部署。

## 1. 准备版本

运行 `python scripts/shell_version.py --set X.Y.Z` 同步版本号。在 `docs/releases/X.Y.Z.md` 写用户能看到的变化，每行一条。推送 `main`。

## 2. 构建安装包

打开 [Build GPT-SoVITS Fabric](https://github.com/Turing-Mirror/GPT-SoVITS-Fabric/actions/workflows/windows-release.yml)，点 **Run workflow**，选择 `main`，勾选 **Prepare release**。Actions 签名并验证后，在 [Releases](https://github.com/Turing-Mirror/GPT-SoVITS-Fabric/releases) 生成本版草稿，附件为 `GPT-SoVITS-Fabric-Setup-X.Y.Z.exe` 和同名的 `.sig`、`.sha256`。

## 3. 公开 GitHub Release

把 `docs/releases/X.Y.Z.md` 的内容填入草稿说明，点 **Publish release**。

## 4. 发布到 Cloudflare

在源码根目录运行：

```powershell
python scripts/cnb_release.py --publish
```

版本号默认读取 `app/package.json`，也可以用 `--version` 指定。脚本读取 GitHub 上已公开的 Release 并核对签名，将版本化安装包和固定名 `GPT-SoVITS-Fabric-Setup.exe` 上传到 Cloudflare R2 的 `trm-releases/gpt-sovits-fabric/`。两份 CDN 下载的 SHA-256 与大小均核对通过后，才删除同前缀中的旧版本化安装包。

清单直接维护于相邻的 `GPT-SoVITS-Fabric-Releases` 本地检出，可用 `--catalog` 指定目录。脚本更新 sources、校验文件、changelog、updater 和 index，使用 `https://cdn.turingmirror.com/f/gpt-sovits-fabric/` 下的版本化安装包地址，只本地提交，不 clone 或 push CNB。省略 `--publish` 在临时副本演练，不修改本地发布仓。发布前本地发布仓须干净。

复用 Wrangler 的 Cloudflare 登录；多个账户时设置 `CLOUDFLARE_ACCOUNT_ID`，需要时以 `TRM_WRANGLER` 指定 CLI。详见官网的 `docs/fabric-release-v1.md`。

## 5. 同步官网

在官网仓库运行 `npm run sync:releases -- gpt-sovits-fabric X.Y.Z`，从本地发布仓同步完整 `index.json`、updater、更新日志和公告图片，构建后推送 `main`，Cloudflare Pages 自动部署。部署完成后确认 `https://www.turingmirror.com/releases/gpt-sovits-fabric/updater.json` 是新版本。
