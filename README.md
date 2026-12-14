# Custodian · macOS 本地验证版

Custodian 帮助开发者按资源、项目、来源和会话检查本地占用。当前是开发验证版，macOS 优先。完整退役项目、停止外部开发服务和真实项目无人值守清理尚未开放。详见[当前能力和验收缺口](docs/features/project-storage-cleanup/progress.md)。

## 在 macOS 上试用

1. 在「监控范围」勾选来源并只读扫描。macOS 会列出本机发现的 Codex 和 Claude Code 数据目录。要体验样例，请只选「隔离样例」。重新打开时先显示上次快照，点击「重新只读扫描」获取新采样。记录活跃度只说明历史时间，当前回合和待批状态未知。
2. 保持「自动查找可回收的旧安装包」开启。工作台列出所选来源关联项目的推荐总数、占用与保留数。点「查看清理建议」，核对已选文件的完整路径，可选地取消个别项，再点「确认移入废纸篓」。不需要逐个打开会话。重开窗口后点击「扫描并查看建议」重新授权检查。只有压缩索引、工作目录失效或未能确认 Git 身份的项目不会自动纳入。
3. 也可进入「项目清理」，手填绝对路径，或在「会话清单」的项目组选择「检查产物」。按 Agent 或会话筛选只帮助定位项目，扫描和预览范围始终是选定目录。当前只读盘点包括依赖、构建目录、缓存、发布包、项目文件和 Git 工作树登记。选择一个类别核查影响。盘点支持取消。
4. 实际项目文件操作仅对符合条件的旧 Electron 安装包开放。要求项目声明 release 输出，匹配包名与版本且保留当前版本，目标被 Git 忽略、未跟踪，且通过当前可见范围内的身份和使用检查。旧包仍可能是唯一副本。手工盘点默认不勾选，可通过「查看全部建议」直接预览当前筛选下的可选项。确认后移至系统废纸篓，项目清理记录能尝试原位恢复。原路径已占用时保留两份文件。源码与会话历史不会随项目操作一起处理。
5. 在「监控设置」添加本地 Git 主项目，核对登记时和当前的根目录及 release 第一层条目。可暂停、撤销或关窗继续运行。监控只提醒，不授权清理。缓存规则和可停服务仅针对「隔离样例」，不作用于真实项目。
6. 内嵌前端的本地验证包可用 `npm run tauri -- build --bundles app --no-sign -- --locked` 构建，路径为 `src-tauri/target/release/bundle/macos/Custodian.app`。未签名、未公证，仅供本地验证。禁止为试用绕过系统安全设置。

## M1 隔离样例与会话详情

Custodian M1 用两份隔离缓存、一份固定保留文件和一对本机监听服务，验证桌面选择、操作预览、系统执行与 SQLite 回执。执行时由 Rust 核对预览所绑定的资源身份。首次打开桌面应用，在「监控范围」选择隔离样例并开始只读扫描。工作台显示扫描摘要，会话清单提供来源 A、B 的资源详情和逐项预览，扫描报告显示最近两次快照和 SQLite 回执。本机可选的 Codex 与 Claude Code 来源只读会话索引与记录头部以识别标题、工作目录及分支。项目优先使用原生项目归属，再使用 Git 根目录或工作目录；无法归属的会话单列。

macOS 清单显示会话记录已分配的磁盘空间，会话与项目可分别查看占用。每次扫描都通过 libproc 采集当前用户可见进程的驻留内存。详情列出采样时间、进程名、PID 和关联依据，包括打开会话记录和项目工作目录。单凭 Agent 可执行文件名不关联会话。项目与工作台的进程汇总按 PID 去重。关联进程可查阅，停止动作限于已核实的隔离服务。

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
