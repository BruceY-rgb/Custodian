# Agent 产品图标

- Codex 使用 OpenAI 官方 ChatGPT macOS 应用随附的 `Contents/Resources/icon-codex-light.png`。
- Claude Code 使用 Anthropic 提供的 [Claude 官方标志](https://claude.ai/favicon.svg)。

图标随桌面应用打包，本机显示时无需联网。
- Gemini CLI 使用 Google Gemini macOS 应用随附的 `Contents/Resources/AppIcon.icns`（取 256 px 版本，`iconutil` 本地转换，未联网）。Gemini CLI 与该应用同属 Gemini 品牌，仅用于标识来源。

支持的 Agent 与图标一一对应：Claude Code → `claude.svg`，Codex → `codex.png`，Gemini CLI → `gemini.png`。其余商标归各自所有者，仅用于指明受支持的产品。新增 Agent 时同步放入图标并核对 `src/simple/app.tsx` 与 `src/simple/popover.tsx` 的图标映射。
