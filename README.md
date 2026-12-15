<p align="center">
  <img src="docs/brand/custodian.svg" width="100%" alt="Custodian">
</p>

<p align="center">
  <strong>清理 AI 编程助手留在 Mac 上的文件</strong>
</p>

<p align="center">
  一次扫描，找出旧安装包、构建缓存和闲置依赖。<br>
  Custodian 提供建议，你决定哪些移入废纸篓。
</p>

<p align="center">
  <a href="https://github.com/BruceY-rgb/Custodian/releases/download/v0.1.0-beta.2/Custodian-0.1.0-beta.2-macOS-arm64.dmg"><strong>下载 Beta 2</strong></a>
  ·
  <a href="https://github.com/BruceY-rgb/Custodian/releases/tag/v0.1.0-beta.2">版本说明</a>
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

## 第一次使用

在 Apple 芯片 Mac 上打开 DMG，将 Custodian 拖入「应用程序」。如果安装过旧版，请先从菜单栏完全退出。

1. **扫描。** 选择 Codex、Claude Code 或 Gemini CLI，点「扫描」。Custodian 通过本地会话记录找到项目。扫描不会移动文件，可以随时停止。
2. **查看建议。** 点「全部查看」核对文件路径和勾选状态。想保留的文件可以取消勾选，闲置工作树需要你主动勾选。
3. **清理或撤销。** 主窗口点「清理」或「移入废纸篓」会直接执行当前选择。需要恢复时，在结果页点「撤销」。文件留在废纸篓期间仍会占用磁盘空间。

> [!IMPORTANT]
> Beta 2 未使用 Apple Developer ID 签名，也未经 Apple 公证。若 macOS 阻止打开，请保留系统安全设置。首次试用建议只扫描，或用可丢弃的测试项目体验清理。

## 清理原理

**扫描时符合条件，点击清理时还要再查一次。** 假如你在扫描后重新编译，旧缓存被同名文件替换，即使路径没变，Custodian 检测到文件身份或内容变化也会中止操作或跳过该项。

![清理流程。归属不明的项目跳过，未勾选的文件留在原处。点击清理后复查身份、内容和占用，通过才移入废纸篓。撤销时不覆盖同名文件。](docs/brand/cleanup-flow.svg)

| 检查对象 | 满足哪些条件才会推荐或允许选择 |
| --- | --- |
| 构建产物 · `target`、`.next` | 核对 Cargo 或 Next.js 的生成标记、Git 忽略规则和占用情况。最近 7 天更新过，或检测到打包好的应用时，不会预选。 |
| npm 依赖 · `node_modules` | 锁文件已提交，安装记录与锁文件匹配，至少闲置 7 天。发现手动修改、外部链接或正在使用的迹象时保留。重新安装可能需要联网。 |
| 闲置工作树 · Git worktree | 只考虑 Codex、Claude Code 创建且闲置至少 7 天的项目副本。检查未提交改动、未推送提交和独有的本地文件。即使通过检查，也不默认勾选。 |
| 旧安装包、编译缓存 | 对部分 Electron 磁盘映像核对发布配置、版本和文件格式。对 TypeScript 增量缓存核对编译配置和输入文件指纹。旧安装包仍可能是唯一副本。 |

**撤销也有条件。** Custodian 会检查废纸篓中的对象和原目录。原位置已被占用时，它会保留新文件。若废纸篓已清空或内容不完整，可能无法恢复。重要文件请另留备份。

### 想核对实现？

- [项目识别与清理执行](crates/engine/src/project.rs) 只接受本次扫描清单里的对象，拒绝重复选择。内部执行计划有效期为 5 分钟，重复提交同一计划会返回已有回执。
- [文件夹规则](crates/engine/src/project/folder.rs) 和 [缓存校验](crates/engine/src/project/cache.rs) 分别检查目录身份、文件占用和构建依据。项目归属冲突或只有会话索引时，跳过自动检查。
- [新版界面测试](acceptance/macos/simple_cleanup.js) 在原生窗口里操作勾选、清理和撤销。[独立验收脚本](acceptance/macos/project_cleanup.py) 从文件系统检查移动结果，并比对保留文件与恢复文件的哈希。

## 检查范围与隐私

- **本机处理。** 会话元数据用于定位项目。校验部分编译缓存时还会在本机读取源文件计算指纹。扫描快照和逐项回执保存在本地，可能包含项目路径。
- **能力边界。** Gemini CLI 支持[只读会话识别](crates/engine/src/gemini.rs)。发现历史记录无法证明当前任务正在运行或等待审批。新版项目清理不删除会话历史，也不会停止外部开发服务。
- **菜单栏。** 点击图标可快速扫描。浮窗点「清理」后还有一次确认。需要逐项挑选或限制检查范围时，请使用主窗口。右键菜单可完全退出应用。

## 开发者交流

<p align="center">
  <strong>Custodian 微信交流群</strong><br><br>
  <!-- 开放后替换为实际群二维码，并同步更新 alt 和下方说明。 -->
  <img src="docs/media/wechat-placeholder.svg" width="128" alt="微信群二维码预留位，暂未开放"><br>
  <sub>群二维码将在开放后公布。</sub>
</p>

欢迎在 [GitHub Issues](https://github.com/BruceY-rgb/Custodian/issues) 讨论 Agent 适配、清理规则和使用体验。[报告问题](https://github.com/BruceY-rgb/Custodian/issues/new)时，请附上 macOS 版本、芯片型号、操作步骤、预期和实际结果。反馈公开可见，请隐去用户名、项目路径和对话内容。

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
| `npm run verify:macos` | 在可交互的 macOS 桌面追加原生验收。先测新版界面，再回归旧工作台。使用临时项目、合成会话、系统废纸篓和回环服务，不清空废纸篓。 |
| `npm run bundle:macos` | 生成带本地临时签名的 `src-tauri/target/release/bundle/macos/Custodian.app`，供本机验证。 |

<details>
<summary>本地数据、旧工作台与 Windows 原型</summary>

macOS 默认数据目录为 `~/Library/Application Support/local.custodian.m1`，Windows 为 `%LOCALAPPDATA%\local.custodian.m1`。独立复测时可将 `CUSTODIAN_RUN_ID` 设为新的 UUID，在 `runs/<UUID>` 下隔离本轮应用数据。测试真实文件操作时，还需要单独的临时项目和 Agent 配置。

| 文件 | 内容 |
| --- | --- |
| `custodian.sqlite3` | 扫描快照、授权记录和逐项回执 |
| `window-events.jsonl` | 窗口创建、销毁时间及主进程 PID |
| `fixtures/<UUID>/`、`baselines/<UUID>/` | 隔离样例和性能测量数据 |

[旧工作台](src/entry.tsx)保留在 `#legacy` 入口，供回归测试使用。[历史验收记录](docs/features/project-storage-cleanup/recommendations.md)中的隔离样例、会话详情和监控设置对应旧界面。会话归档、永久删除和停止样例服务属于独立测试范围。

Windows 目前仅有原型。本轮没有发布 Windows 安装包。需安装 MSVC C++ 构建工具、Windows SDK 和 WebView2。可在普通用户、NTFS 和新样例环境下运行以下命令。第二行启动可选的 Python 3 验收观察器。

```powershell
npm run tauri -- build --no-bundle
py -3 acceptance/windows/run.py src-tauri/target/release/custodian.exe
```

[Windows 验收方法](docs/m1-verification.md) · [原型构建记录](docs/evidence/m1/windows-cross-build.json) · [项目清理规格](docs/features/project-storage-cleanup/spec.md)

</details>
