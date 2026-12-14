# Custodian · macOS 本地验证版

Custodian 帮助开发者按资源、项目、来源和会话检查本地占用。当前是开发验证版，macOS 优先。完整退役项目、停止外部开发服务和真实项目无人值守清理尚未开放。详见[当前能力和验收缺口](docs/features/project-storage-cleanup/progress.md)。

## 在 macOS 上试用

1. 首次打开时点「开始扫描」，默认检查本机发现的 Codex 和 Claude Code。扫描会显示当前阶段和已发现的容量，可随时停止。要调整来源、关闭「自动查找旧安装包、构建产物和闲置工作树」、直接选择项目文件夹或只体验「隔离样例」，请展开「自定义检查范围」。
2. 在「清理」页勾选希望处理的类别，跳过的类别仍然可见。点「查看并清理」核对已选文件，也可单独保留某个文件。相同窗口和扫描范围内复扫会记住排除项，每次都要重新确认。只有点「移入废纸篓」才会移动。可以在结果页尝试批量恢复，也可从「项目清理」的清理记录单项恢复。原路径被占用时保留两份文件。废纸篓内的文件仍占空间。
3. 自动检查只覆盖本次所选来源能核实的本地 Git 主项目。Codex 压缩记录可用首行与原生身份核对归属。只有索引、身份冲突或目录失效时不据此推荐。重开后先显示上次快照，用「开始扫描」重新检查。历史活动不能证明当前回合或审批状态。
4. 「清理」页还会列出两类文件夹。构建产物限 Cargo 的 `target` 和 Next.js 的 `.next`，须有对应工具的标记、被 Git 忽略且没有程序使用；7 天内更新过或含打包好的应用时不会预先勾选。闲置工作树限 Claude Code 和 Codex 自己创建的目录，须超过 7 天未用、没有改动、提交都已推送，且没有 `.env`、`data` 等独有的本地文件；始终由你勾选。显示的大小只算该文件夹独占的空间，不含 APFS 克隆共享的部分。
   单文件的可回收范围限部分旧 Electron 磁盘映像和 TypeScript 增量编译缓存。旧包须匹配发布配置，保留当前版本，旧包仍可能是唯一副本。验证缓存会在本机读取配置并对输入源文件计算指纹，不保存源码。两类文件均须被 Git 忽略、未跟踪，并通过身份及占用复查。详见[规则、限制和原生验收](docs/features/project-storage-cleanup/recommendations.md)。
5. 「项目清理」可单独盘点项目、取消扫描，或用「查看全部建议」预览当前筛选下的候选。展开「已保留」查看依赖、构建目录、项目副本、关联程序和监听端口。副本会标注登记和锁等信息。复扫时可识别同一项目同一端口两次观察到的进程是否一致，无法确认时会提示。项目操作不移除源码或会话历史。「监控设置」中的项目监控只提醒，可暂停或撤销。自动到期处理和停止服务仅限隔离样例。
6. 内嵌前端的本地验证包可用 `npm run tauri -- build --bundles app --no-sign -- --locked` 构建，路径为 `src-tauri/target/release/bundle/macos/Custodian.app`。未签名、未公证，仅供本地验证。禁止为试用绕过系统安全设置。

## M1 隔离样例与会话详情

Custodian M1 用两份隔离缓存、一份固定保留文件和一对本机监听服务，验证桌面选择、操作预览、系统执行与 SQLite 回执。执行时由 Rust 核对预览所绑定的资源身份。首次打开桌面应用，在「监控范围」选择隔离样例并开始扫描。「分析」显示扫描摘要，会话清单提供来源 A、B 的资源详情和逐项预览，扫描报告显示最近两次快照和 SQLite 回执。本机可选的 Codex 与 Claude Code 来源只读会话索引与记录头部以识别标题、工作目录及分支。项目优先使用原生项目归属，再使用 Git 根目录或工作目录；无法归属的会话单列。

macOS 清单显示会话记录已分配的磁盘空间，会话与项目可分别查看占用。每次扫描都通过 libproc 采集当前用户可见进程的驻留内存。详情列出采样时间、进程名、PID 和关联依据，包括打开会话记录和项目工作目录。单凭 Agent 可执行文件名不关联会话。项目与分析页的进程汇总按 PID 去重。关联进程可查阅，停止动作限于已核实的隔离服务。

在「会话清单」点开一行，「资源」和「文件树」共用勾选状态。底部「预览操作」列出将处理和保留的对象。隔离缓存默认移入系统回收站，可在本次预览内改选永久删除。macOS 已验证版本的 Codex 本地会话历史需要单独勾选，可选归档或永久删除；归档回执提供取消归档。Claude Code 行显示该版本可核对的文件与进程，历史删除能力待原生验证。

## 质量检查

安装依赖后运行 `npm run verify`，依次构建前端、运行视图和选择一致性测试、检查原生验收脚本语法、测试五个 Rust 包。GitHub Actions 在 macOS 上的 push 和 pull request 使用同一命令。

在可交互的 macOS 桌面运行 `npm run verify:macos` 可追加原生验收。它会启动临时配置，用合成会话、临时 Git 项目、真实系统废纸篓和本机回环服务测试回收、恢复、冲突、取消、关窗监控及撤销。不会清空废纸篓。请保留测试窗口，等待命令退出。原生质量门需单独通过。

## 启动

**Windows x64 原型工作台验证包。** 在已安装 WebView2 Runtime 的 Windows 桌面上，完整解压 ZIP，双击 `custodian.exe`。要记录一轮 M1 验收，在解压目录运行 `py -3 run.py .\custodian.exe`。包内含前端、SQLite、加载器和所需的 LLVM 运行库。此包由 macOS 交叉构建，未签名。旧版验证包仅本地留存 · [构建与哈希](docs/evidence/m1/windows-cross-build.json)

**从源码启动。** 在项目根目录运行以下命令。可使用 Node.js 22 或更新版本、npm、rustup 和系统桌面构建环境。项目固定 Rust 1.92.0。Windows 构建需要 MSVC C++ 构建工具、Windows SDK 和 WebView2，macOS 需要 Xcode 命令行工具。系统组件的安装步骤见 [Tauri 开发环境](https://v2.tauri.app/start/prerequisites/)。

```sh
npm ci
npm run tauri -- dev
```

开发命令同时启动 Vite 和 Tauri。以下命令供后续独立的 Windows 原生验证使用。

```powershell
npm run tauri -- build --no-bundle
py -3 acceptance/windows/run.py src-tauri/target/release/custodian.exe
```

第二行是可选的验收观察器，使用 Python 3 标准库。桌面程序本身无需 Python。观察器在普通用户、NTFS 和新样例上运行，会依次提示何时点击界面，并独立读取磁盘、进程、端口和回执。开始前从托盘退出其他 Custodian 实例。macOS 可从详情抽屉处理隔离文件，也可测量扫描用时。

在安装 Codex CLI 0.169.0 的 Apple Silicon Mac 上，可运行 `npm run build` 后执行 `/usr/bin/python3 -B acceptance/macos/session_detail.py`。验收窗口创建独立配置和样例，逐项验证移入废纸篓、恢复、永久删除、Codex 归档和取消归档。原始桌面回执仅本地留存。

## 回执和关窗

在「扫描报告 → 逐项回执」查看逐项记录、原路径、系统采样及未选文件的前后哈希。可以从已移入条目定位或恢复该份缓存。服务通过本应用创建的子进程管道正常退出，关闭整个应用也会释放测试服务的管道。托盘的「退出 Custodian」结束后台，托盘的「打开 Custodian」可重建窗口。

启用后台运行后，关闭主窗口销毁 WebView，Rust 主进程继续检查到期项。规则按持久化的到期时间、来源授权代次和项目身份执行。再次启用来源时，在「监控设置 → 后台规则」中复核该来源。关窗期间到期的回执与窗口销毁、重开时间可以交叉核对。

默认数据目录为 Windows 的 `%LOCALAPPDATA%\local.custodian.m1` 或 macOS 的 `~/Library/Application Support/local.custodian.m1`。独立复跑时设置环境变量 `CUSTODIAN_RUN_ID` 为新 UUID，本轮所有样例和证据会保存在其 `runs/<UUID>` 子目录。停止后仍可保留该目录复查。

| 证据 | 位置 |
|---|---|
| 文件初态、扫描快照、来源授权代次、逐项回执 | `custodian.sqlite3` |
| 原始测试文件 | `fixtures/<UUID>/` |
| 窗口创建、销毁时间及主进程 PID | `window-events.jsonl` |
| 十万文件与两次扫描用时、清单指纹 | `baselines/<UUID>/corpus/`、`scans.json` |
| Windows 逐时点私有工作集与测量摘要 | 同一测量目录下的 `working-sets.jsonl`、`report.json` |
| 独立观察器的现场比对、结果及错误 | 本轮目录的 `acceptance.json` |

[M1 验收方法与本次实测记录](docs/m1-verification.md)
