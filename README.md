<p align="center">
  <img src="docs/brand/custodian.svg" width="100%" alt="Custodian">
</p>

<p align="center">
  <strong>查看 AI 编程助手的项目占用，在 Mac 上安全清理</strong>
</p>

<p align="center">
  macOS 支持扫描、核对和撤销。Windows 提供只读项目预览。<br>
  Custodian 提供建议，你决定哪些移入废纸篓。
</p>

<p align="center">
  <a href="https://github.com/BruceY-rgb/Custodian/releases/download/v0.1.0-rc.1/Custodian-0.1.0-rc.1-macOS-arm64.dmg"><strong>macOS · Apple 芯片</strong></a>
  ·
  <a href="https://github.com/BruceY-rgb/Custodian/releases/download/v0.1.0-rc.1/Custodian-0.1.0-rc.1-Windows-x64-setup.exe"><strong>Windows · x64 只读预览</strong></a>
  ·
  <a href="https://github.com/BruceY-rgb/Custodian/releases/tag/v0.1.0-rc.1">RC 1 版本说明与校验值</a>
  ·
  <a href="#清理原理">清理原理</a>
  ·
  <a href="#开发者交流">交流与反馈</a>
</p>

<p align="center">
  <img src="docs/media/scan-clean-undo.gif" width="800" alt="在新版 Custodian 中点击扫描，查看构建产物和旧安装包，点击清理，再点击撤销。窗口提示已恢复全部 5 项。">
</p>

<p align="center">
  <strong>扫描 → 查看建议 → 清理 → 撤销</strong><br>
  <sub>macOS 原生实录 · 隔离测试项目 · 已剪辑并标注点击</sub>
</p>

<details>
<summary>查看 4 张分步截图，点击图片可放大</summary>

| ① 扫描 | ② 查看建议 |
| --- | --- |
| [![主窗口已选中 Codex 和 Claude Code，点击扫描](docs/media/scan.png)](docs/media/scan.png) | [![建议整理 41 MiB 构建产物和 15 MiB 旧安装包与缓存](docs/media/suggestions.png)](docs/media/suggestions.png) |
| **③ 移入废纸篓** | **④ 撤销并恢复** |
| [![5 项文件已移入废纸篓，结果页提供撤销按钮](docs/media/cleanup.png)](docs/media/cleanup.png) | [![撤销完成，窗口底部提示已恢复全部 5 项](docs/media/restored.png)](docs/media/restored.png) |

这次演示中，Custodian 将 5 项共 56 MiB 的测试内容移入废纸篓。撤销后，验收脚本核对了这 5 项的内容和另外 14 个保留文件，均与扫描前一致。

</details>

## macOS 清理流程

RC 1 已接入[扫描复核流程](docs/features/scan-review/p0.md)。上方录像与截图来自 Beta 2。新版本增加了执行前的核对步骤。

1. 选择来源，先做只读扫描。结果会列出未检查的范围和保留原因。
2. 普通构建生成的[部分 Cargo 元数据、TypeScript 或 JavaScript 增量缓存和 npm 隐藏索引](docs/features/scan-review/automatic.md)、[有独立副本的大型 Cargo 元数据和项目内 npm 缓存](docs/features/scan-review/large-cache.md)，以及[有本机双构建记录的 Cargo 检查产物](docs/features/scan-review/build-provenance.md)可以预选。旧安装包和符合条件的工作树需手选。其他构建目录和依赖目录只供查看。
3. 点击「全部查看」调整选择，或直接点「核对清单」。按项目核对完整路径和影响，点击「移入废纸篓」才会执行。
4. 在结果页查看跳过与未核实的项目，按项恢复或撤销本批次。重开后可在「项目」的「清理记录」中恢复。移入废纸篓仍占用空间。

macOS 主分支在首页按工具选择[扫描范围](docs/features/scan-review/tool-cache.md)。Claude、Codex、Cursor、VS Code、Gemini CLI 和 MCP 各有一个入口，只显示检测到的来源。点按图标选择该工具的全部已识别范围，或从「管理范围」分项选择。升级后原有选择不变，标注「部分」时可点按补齐。扫描结果默认按工具归类，共享的项目文件只计一次。

**Docker 扫描与旧构建缓存清理（主分支）。** 在首页点亮 Docker 图标，或在「管理范围」开启「Docker 本地占用」，再点「扫描」。仅本窗口有效。支持已运行的本机 Docker Desktop 标准配置。展开[镜像、容器、卷和内置构建缓存](docs/features/docker-cleanup/spec.md)查看明细和保留原因。报告分列 Docker 估计可回收、安全可清理和受保护空间。估计可回收可能包含受保护项，不能将三列相加。Docker 与已选的 Agent 和编辑器并行读取，共用一次扫描和停止操作。混合扫描后可点「仅重新扫描 Docker」，保留文件结果和选择。

点「按项目复核」按 Compose 项目查看镜像独占估计、已退出容器的可写层和卷占用，展开每项可查看引用与保护原因。跨项目共享或归属未核实的资源单列。标记复核只记录本次进度。

**Docker 清理建议。** 自动推荐已核实的悬空镜像和符合条件的旧构建缓存。缓存须超过七天未使用、不可变、未共享、未在用且没有子项依赖，执行仅支持内置 BuildKit v0.34.0。已退出的容器和没有容器引用的带标签镜像可点「核对删除」，需自行判断可写层、日志或本地镜像是否仍有价值。卷只读。默认不勾选，每次单独确认一条，**不会移入废纸篓，无法撤销**。Docker 不进入常规文件清单或后台清理。

**按类型选择缓存。** 点击工具卡片，可查看各类文件的已统计占用、可选大小和已选数量。点击方框可一次勾选整类的全部可选项，点击名称可展开明细，逐项排除或查看保留原因。每页 50 项，全选跨页生效。已统计占用包括近期文件、被占用的文件和离线存储等保留项。日志和离线安装包可能没有副本，请先核对用途。

**编辑器运行时。** 扫描检测到 VS Code 或 Cursor 正在运行时，请保存工作，完全退出提示中的编辑器，再点「重新扫描」。Custodian 不会代你退出。编辑器目录仍被占用或无法核实占用时，相关内容会保留。

**新增缓存。** 在「管理范围」里可选 Gemini CLI 下的 Antigravity 浏览器缓存，Codex 下的远程插件目录快照和组件下载包，以及 Codex、Claude、VS Code 和 Cursor 的图形缓存。图形缓存按完整目录核对。缓存默认不勾选，移走后应用可能需要重新下载或编译。已安装插件、登录信息和本地存储会保留。

**Cursor 和 VS Code 过期扩展。** 在「管理范围」里展开对应编辑器，启用「已标记移除的扩展目录」。扫描后打开该编辑器的「过期扩展」，可勾选整组或展开查看版本和路径。只处理编辑器在标准安装目录中明确标记移除的版本。仍被该编辑器任一配置引用、目录被占用或状态无法核实的版本会保留。过期版本默认不勾选，确认后将整个版本目录移入废纸篓。撤销只恢复目录，保留编辑器的移除标记，不会重新启用扩展。

## 安装 0.1.0 RC 1

- **macOS · Apple 芯片**　从菜单栏完全退出旧版，打开 DMG，把 Custodian 拖入「应用程序」。首次试用建议只扫描，或在可丢弃的项目中验证清理和撤销。
- **Windows · x64**　运行安装程序，需要 Microsoft Edge WebView2 Runtime。扫描后在「项目」查看会话占用。本版不提供项目清理、回收或恢复。
- **核对下载**　从版本说明下载 `SHA256SUMS.txt`。Mac 使用 `shasum -a 256 文件名`，Windows PowerShell 使用 `Get-FileHash 文件名 -Algorithm SHA256`。

> [!IMPORTANT]
> 这是发布候选版。macOS 应用仅有临时签名，未经 Apple Developer ID 签名或公证。Windows 安装程序未签名。系统可能阻止启动，请保留系统安全设置。

## 清理原理

**扫描时符合条件，点击清理时还要再查一次。** 假如你在扫描后重新编译，旧缓存被同名文件替换，即使路径没变，Custodian 检测到文件身份或内容变化也会中止操作或跳过该项。

![清理流程。归属不明的项目跳过，未勾选的文件留在原处。点击清理后复查身份、内容和占用，通过才移入废纸篓。撤销时不覆盖同名文件。](docs/brand/cleanup-flow.svg)

| 检查对象 | 满足哪些条件才会推荐或允许选择 |
| --- | --- |
| 构建产物 · `target`、`.next` | 仅显式通过本机 `--cargo-check` 生成、空闲且逐项核验通过的根 `target` 可推荐。常规构建可核验同名库中已有完整副本的元数据，以及部分 Rust 调试构建的增量对象。只考虑单链接且可核实独占空间的文件。已有目录不补签，`.next` 保留。 |
| npm 依赖 · `node_modules` | 锁文件和安装记录无法证明目录内没有手动修改。源码构建保留整目录，单独核实的编译缓存和能从项目锁文件原样还原的 npm v3 隐藏索引另列。 |
| 项目内 npm 内容缓存 | 只推荐项目已有的 `.npm` 或 `.npm-cache` 中可核实的副本。本地依赖保留原包。公开依赖按锁文件、两端索引和摘要核对[跨项目共享缓存](docs/features/scan-review/shared-npm.md)。全局缓存始终保留，不计入可回收量。 |
| 项目内 Yarn、pnpm 缓存 | [核验项目副本](docs/features/scan-review/reuse.md)时检查安装方式、锁文件、全局原件和内容摘要。保留 PnP 引用、当前 pnpm 存储、全局缓存与已安装依赖。切回旧缓存可能需要重新下载。 |
| 闲置工作树 · Git worktree | 只考虑 Codex、Claude Code 创建且闲置至少 7 天的项目副本。检查未提交改动、未推送提交和独有的本地文件。即使通过检查，也不默认勾选。 |
| 旧安装包、编译缓存 | 对部分 Electron 磁盘映像核对发布配置、版本和文件格式。对 TypeScript 增量缓存核对编译配置和输入文件指纹。旧安装包仍可能是唯一副本。 |

连续扫描时，应用会在内存中短暂复用未变大文件的摘要。预览和移动前都会重新检查。Rust 增量对象重建时可能提示旧对象缺失，重编后原目录可能已失效。Vite 和 Webpack 的缓存暂时保留。

**撤销也有条件。** Custodian 会检查废纸篓中的对象和原目录。原位置已被占用时，它会保留新文件。若废纸篓已清空或内容不完整，可能无法恢复。重要文件请另留备份。

### 想核对实现？

- [项目识别与清理执行](crates/engine/src/project.rs) 只接受本次扫描清单里的对象，拒绝重复选择。内部执行计划有效期为 5 分钟，重复提交同一计划会返回已有回执。
- [文件夹规则](crates/engine/src/project/folder.rs) 和 [缓存校验](crates/engine/src/project/cache.rs) 分别检查目录身份、文件占用和构建依据。项目归属冲突或只有会话索引时，跳过自动检查。
- [新版界面测试](acceptance/macos/simple_cleanup.js) 在原生窗口里操作勾选、清理和撤销。[独立验收脚本](acceptance/macos/project_cleanup.py) 从文件系统检查移动结果，并比对保留文件与恢复文件的哈希。

## 检查范围与隐私

- **本机处理。** 会话元数据用于定位项目。校验部分编译缓存时还会在本机读取源文件计算指纹。扫描快照和逐项回执保存在本地，可能包含项目路径。
- **能力边界。** Gemini CLI 支持[只读会话识别](crates/engine/src/gemini.rs)。发现历史记录无法证明当前任务正在运行或等待审批。新版项目清理不删除会话历史，也不会停止外部开发服务。
- **菜单栏。** 源码构建在主窗口统一扫描和核对，浮窗只显示概况并跳转。右键菜单可完全退出应用。

## 开发者交流

<p align="center">
  <strong>Custodian 微信交流群</strong><br><br>
  <!-- 开放后替换为实际群二维码，并同步更新 alt 和下方说明。 -->
  <img src="docs/media/wechat-placeholder.svg" width="128" alt="微信群二维码预留位，暂未开放"><br>
  <sub>群二维码将在开放后公布。</sub>
</p>

欢迎在 [GitHub Issues](https://github.com/BruceY-rgb/Custodian/issues) 讨论 Agent 适配、清理规则和使用体验。[报告问题](https://github.com/BruceY-rgb/Custodian/issues/new)时，请附上操作系统版本、处理器架构、操作步骤、预期和实际结果。反馈公开可见，请隐去用户名、项目路径和对话内容。

## 开发与验证

[![macOS 构建与测试](https://github.com/BruceY-rgb/Custodian/actions/workflows/check.yml/badge.svg?branch=main)](https://github.com/BruceY-rgb/Custodian/actions/workflows/check.yml)

准备做跨模块优化、调整清理规则或重做主要交互时，从[大规模优化工作流](docs/optimization-workflow.md)开始。文档提供可复制的启动提示词、验收标准和失败后的返工路径。

安装 Node.js 22 或更新版本、npm、rustup 和 Xcode 命令行工具。仓库固定使用 Rust 1.92.0，其他依赖见 [Tauri 环境说明](https://v2.tauri.app/start/prerequisites/)。

```sh
npm ci
npm run tauri -- dev
```

| 命令 | 用途 |
| --- | --- |
| `npm run verify` | 构建前端，执行视图测试、原生脚本语法检查和五个 Rust 包的测试。与 GitHub CI 一致。 |
| `npm run verify:macos` | 在可交互的 macOS 桌面追加原生验收。先测新版工作台，再通过原生 IPC 回归独立操作。使用临时项目、合成会话、系统废纸篓和回环服务，不清空废纸篓。 |
| `npm run bundle:macos` | 生成带本地临时签名的 `src-tauri/target/release/bundle/macos/Custodian.app`，供本机验证。 |

<details>
<summary>本地数据、单一工作台与 Windows 预览</summary>

macOS 默认数据目录为 `~/Library/Application Support/local.custodian.m1`，Windows 为 `%LOCALAPPDATA%\local.custodian.m1`。独立复测时可将 `CUSTODIAN_RUN_ID` 设为新的 UUID，在 `runs/<UUID>` 下隔离本轮应用数据。测试真实文件操作时，还需要单独的临时项目和 Agent 配置。

| 文件 | 内容 |
| --- | --- |
| `custodian.sqlite3` | 扫描快照、授权记录和逐项回执 |
| `window-events.jsonl` | 窗口创建、销毁时间及主进程 PID |
| `fixtures/<UUID>/`、`baselines/<UUID>/` | 隔离样例和性能测量数据 |

[桌面入口](src/entry.tsx)只加载新版工作台与菜单栏。旧版手选目录、会话详情与归档、隔离样例和监控设置已没有独立界面，后端仍保留。[历史验收记录](docs/features/project-storage-cleanup/recommendations.md)中的界面步骤仅适用于旧版本。

Windows 只读预览保留项目清理限制。安装 MSVC C++ 构建工具、Windows SDK 和 WebView2 后可构建本地测试版本。旧版 Windows 观察器依赖已移除的样例界面，当前不能用来验收新版工作台。

```powershell
npm run tauri -- build --no-bundle
```

[Windows 验收方法](docs/m1-verification.md) · [原型构建记录](docs/evidence/m1/windows-cross-build.json) · [项目清理规格](docs/features/project-storage-cleanup/spec.md)

</details>
