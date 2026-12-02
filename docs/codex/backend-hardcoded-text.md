# 任务卡：后台写死的界面文字改走语言包（GPT-SoVITS Fabric）

分支：Neptune。只改 `app/src-tauri/src/**/*.rs`、`app/src-tauri/engine-payload/**/*.py` 和 `app/i18n/locales/*.json`。不改 `app/src/` 下的前端文件（Gemini Neon 正在改前端），不改 trm 目录。

## 背景

界面语言是英文时，后台生成的文字仍显示中文。后台语言由 `crate::i18n::t(key)` 按当前语言查 `app/i18n/locales/{code}.json`；前端已经在启动和换语言时调用 `i18n_set_locale` 同步语言。凡是直接写在 Rust 或 Python 字符串里、会显示给用户的文字，都要改成查语言包。

## 范围

1. 下列文件中会显示给用户的中文字符串（返回给前端的错误、状态、标题、说明、浏览器页面、列表分隔符）：
   - `community_account.rs`：全部错误文字、默认昵称「图灵镜用户」、登录完成后浏览器里显示的 HTML 页面（标题和正文都要按当前语言）。
   - `gsv_cpp.rs`：Vulkan 相关全部提示。
   - `synth.rs:39`「无效的推理引擎。」
   - `download.rs:211`「已取消」
   - `separate.rs:373` `"{msg}（{detail}）"`：改用已有的 `s.labelWithDetail`（`{v0}（{v1}）`）。
   - `engine_assets.rs:476`、`selfcheck.rs:193-194`、`shell_extras.rs:768` 的列表分隔符「、」：查当前语言包里已有的列表分隔写法（先在 zh-CN.json 中搜索「、」或 `listSep`、`clauseSep` 一类键；没有就新增 `s.listSep`）。
   - `annot.rs:521`「｜」：先判断它是显示给用户的还是文件格式的一部分。是文件格式就不动，并在汇报里说明。
   - `local_api.rs:89-102` 与 `379-413`：本机接口的名称、说明、参数名。先查这些文字最终显示在哪里（本机接口页面、OpenAPI 文档或别的地方），显示给用户的就改走语言包。
   - `shell_extras.rs:348`「<用户目录>」：若会出现在用户能看到的诊断摘要里，改走语言包。
2. `engine-payload` 下的 Python 工作进程：搜索发给界面的中文消息（`message`、`error`、`detail` 一类字段）。已有 `message_code` 机制的保持不动；直接把中文句子发给界面的，改成发 `message_code`，前端用 `msg.*` 键显示。逐条列出，改不了的说明原因。
3. 不在范围内：`log::`、`eprintln!`、写进日志文件的文字（例如 `window_watch.rs`、`ui_assets.rs`、`gpu_pref.rs`、`paths.rs`、`train.rs` 的清理日志、`worker.rs` 的日志）。这些是给开发者看的，保持原样。拿不准的列出来问我。

## 写法

- 新键放进 `s` 命名空间，键名用有意义的英文驼峰，例如 `s.accountHttpsRequired`、`s.vulkanUnavailable`。不要用随机哈希。
- 带参数的用 `crate::i18n::te` / `t2` / `t_vars`，占位符与现有写法一致。
- 新键加到全部 8 个语言包，值先一律填中文原文。翻译由我来做，你不要翻译。
- 把新增的全部键名和中文原文列进 `docs/codex/backend-hardcoded-text-keys.md`（一行一个：`键名 | 中文`）。

## 完成标准

- `cargo build` 通过；`cargo test --lib` 中与改动相关的测试通过（原本就失败的测试列出名字，不要修）。
- `node scripts/check_i18n.mjs` 通过（在 `app` 目录运行）。
- 再扫一遍：`app/src-tauri/src` 中除日志外不再有显示给用户的中文字符串。
- 提交到 Neptune 分支，提交信息用英文，结尾加一行 `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`。不要推送，不要合并到 main。
- 汇报：改了哪些文件、新增多少键、哪些没改及原因。
