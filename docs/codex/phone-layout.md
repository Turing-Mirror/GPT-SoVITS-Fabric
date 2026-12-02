# 任务卡：网页端手机布局（GPT-SoVITS Fabric，Gemini Neon）

分支：Neptune。方案见 `docs/lan-web-v1.md` 的「手机界面」一节，这里是执行细则。

## 范围

只改 `app/src/` 下的前端文件和 `app/package.json`、`app/package-lock.json`。不改 `app/src-tauri/`，不改 `app/i18n/locales/*.json`（Codex 正在改后台和语言包）。需要新文案时，不要写死在代码里，把键名、中文、英文列进 `docs/codex/phone-layout-keys.md`，代码里先用这些键名调用 `t()`，我来补进语言包。

## 前置

1. 把 `app/package.json` 里 `trm-ui` 的提交号从 `44d6e48228bf0e9626837aa10d7ecf4c03a65585` 升到 `cc71c08`（取完整 40 位哈希，在 `F:\Dev\Turing-Mirror\TRM-UI` 运行 `git rev-parse cc71c08`），再 `npm install`。这一版带有 `DialNav`（转盘导航）和 `BottomSheet`（底部面板），组件源码在 `F:\Dev\Turing-Mirror\TRM-UI\src\trm\components\`。
2. 升级后先跑 `npx tsc --noEmit -p .` 和 `npx vitest run`，确认没有因升级出错。现有唯一已知失败是 `src/lib/diagnostics.test.tsx` 的 "has no drift from the pinned eight diagnostic locale catalogs"，与本任务无关，不要修。

## 要做的

只在网页端（`isLan()`，见 `src/lib/host.ts`）且窄屏时生效；桌面软件里的界面一像素都不能变。

1. 断点：宽度不小于 1024 像素为现有桌面布局；768 到 1023 像素侧栏可折叠、双列自适应；小于 768 像素为手机布局。断点写成常量，集中在一处。
2. 手机布局：
   - 顶部 44 像素轻顶栏，显示当前页名称。
   - 页面导航改用 `DialNav` 放在底部，选中项居中，左右拨动，松手后再切换页面；软键盘弹起时收起（组件自带 `hideOnKeyboard`）。
   - 弹窗改为 `BottomSheet`；下拉选择（`Select`）改为底部选项面板。优先做一个通用的适配层，不要逐个弹窗改。
   - 触屏上输入框字号 16 像素，避免 iOS 聚焦时放大。
   - 去掉悬停才出现的操作，改为常显或长按；点按区域不小于 44 像素。
3. 页面优先级：合成、角色、广场、监控先做好；标注页只提供播放、改文字、删除条目；训练页只提供进度查看、开始和停止。
4. 设计规则：保持现有视觉，颜色只用现有令牌（浅色、简洁），不加表情符号。动效用 `transform` 和 `opacity`，时长不超过 300 毫秒，配合 `prefers-reduced-motion`。

## 验证

- `npx tsc --noEmit -p .`、`node scripts/check_i18n.mjs`、`npx trm-design-check`、`npx vitest run` 全部通过（除上面那条已知失败）。
- 用浏览器预览在 375×812、768×1024、1280×800 三个尺寸各看一遍合成页、角色页、广场页、其他页，截图放进 `temp/phone-layout/`（该目录已被 Git 忽略；若没有忽略，先告诉我）。
- 为断点切换和弹窗适配层补测试。

## 交付

- 提交到 Neptune 分支，提交信息用英文，结尾加一行 `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`。不要推送。
- 汇报：改了哪些文件、哪些页面做完、哪些没做及原因、截图位置、需要补的文案键。
