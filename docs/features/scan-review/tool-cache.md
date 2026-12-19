# 工具缓存、过期扩展与旧日志 · 2026-12-18

## 任务卡

用户在 Mac 上使用多个编程助手后，希望从主窗口扫描各工具的缓存，按来源确认要移走的文件，并能从清理记录中恢复。没有项目会话时也能使用。沿用现有核对、废纸篓和撤销流程。禁止启动 Mole、执行外部项目脚本、读取会话正文来推断缓存、扩大已保存的检查范围、移动忙碌或身份不明的文件、覆盖同名新文件。

在隔离 HOME 预设 Codex、Cursor、两种浏览器 MCP 缓存以及 Claude Code 和 Cursor Agent 旧日志。手选，零预选，目标为命中全部正例，控制项零移动。用应用外设备号、inode 和 SHA-256 检查未选、换件、撤销和重启冲突，比较五轮同输入发布构建。基线 main 100db131965d294e6655a38b478fdabe819bd6de。

## 按产品选择和核对

开发者希望点一次图标，就能看到同一工具留下的项目产物、缓存、旧日志和保留原因。首页、引导、守护和扫描结果统一使用[产品分组](../../../src/simple/products.ts)。引擎沿用独立的授权键。旧授权只覆盖其中一部分时显示「部分」，点按可选全，「管理范围」可展开分项。结果默认「按工具」，「按类型」仍可跨工具查看。共享项目按已核实的会话项目路径归组，同一候选可以在多个工具下看到，选择、总量和执行都只算一次。未确认关联的文件放在「其他项目」。保留项可展开查看，不能加入清理清单。

本轮正例在原有六项基础上加入 Claude 和 Codex 桌面缓存、Claude 桌面日志、Cursor 编辑器日志及 VS Code 四类文件。否定样本覆盖伪安装包、刚下载的安装包、未知日志、已安装扩展、工作区状态、离线存储和本地存储。只使用隔离样本测试移动与撤销。

### 编辑器占用、Gemini 浏览器和 Codex 缓存 · 2026-12-18

**任务和验收条件**　开发者要知道编辑器有大量占用却不能选的原因，退出后可以直接重扫。补齐上次与 Mole 对照发现的可重建缓存。保留按产品查看、按类型全选、逐项排除和撤销。原有授权不得自动扩展，新增候选零预选，运行中的编辑器资料零移动。真实数据只读，移动只在一次性测试配置中验证。

**运行提示**　[引擎](../../../crates/engine/src/project/tools/activity.rs)通过同一个进程加载的主程序和当前用户目录的打开记录识别编辑器。只检查已授权的产品。结果总览和明细区分「正在运行」「目录被占用」「无法确认」。仅凭目录繁忙不能断定是哪个程序在用。请先保存并完全退出指定的编辑器，再点「重新扫描」。不会代用户结束进程。界面读取结构化状态，避免依赖保留原因的文字或某一个候选文件。退出后仍要重新核对，独立 Cursor Agent 日志沿用自己的占用检查。

**实现和取舍**　范围在引擎中分别授权，由原有产品卡片聚合。复用 Custodian 的占用、目录身份、独占空间和摘要核验，执行前再查。长时间读取超过占用快照的有效期会重新检查应用占用。图形缓存的索引和数据块互相引用，单独移动其中一块会留下残缺缓存，因此整目录要么一起可选，要么全部保留。图形目录有独立的回执类型，按固定路径、父目录身份和内容树核验。只允许系统废纸篓和原有恢复流程。保留旧回执读取能力，不接入 Mole，不调用安装器。

- [组件和插件目录](../../../crates/engine/src/project/tools/packages.rs)只识别格式符合规则的文件。目录快照上限 128 MiB。组件包校验 CRX3、ZIP 边界和 SHA-256 文件名，不解包或验证发行者签名。
- [图形缓存](../../../crates/engine/src/project/tools/gpu.rs)仅接受已知布局，核对索引、块头、分配位图、内部流范围和外部文件集合。实现参考 Chromium 的[地址定义](https://github.com/chromium/chromium/blob/main/net/disk_cache/blockfile/addr.h)及[磁盘结构](https://github.com/chromium/chromium/blob/main/net/disk_cache/blockfile/disk_format.h)。未覆盖的版本、链式块、未知文件和最近更新的组全部保留。
- 独立复核复现两种误入选。Codex 正在使用应用配置时，远程插件目录仍可选。图形缓存内部流指向不存在的第 65535 块时，目录仍可选。修复后原样本均被拦截。独立复核使用同一模型的不同会话，未做跨模型验证。
- 本机初扫暴露了第三个问题。Antigravity 的文件普遍带有系统隔离属性。仅在其指定缓存内识别短格式的 `com.apple.quarantine`，将属性摘要纳入核对，不清除标记。格式异常或有其他未知属性时继续保留。其他工具和项目的属性规则不变。

**本机只读结果**　使用临时数据库和仅调用引擎扫描接口的本地探针。额外沙箱拦截 `ps` 时所有项目保留，换用正常 macOS 进程权限重新核对。没有改变安装版本、真实授权或执行清理。

| 来源 | 本次结果 | 说明 |
| --- | --- | --- |
| Gemini CLI 下的 Antigravity | 2,862 个可选项，168,165,376 B | 网页 1,746、代码 1,094、组件 18、图形目录 4。另保留 10 个索引或未识别文件，共 106,496 B。两者之和与上次 Mole 的 168,271,872 B 一致，目录合并后项数不同 |
| Codex | 插件目录 69.3 MiB、组件约 65.3 MiB、图形约 14.9 MiB | 占用、近期更新或元数据，全部保留 |
| 其他图形缓存 | Claude 18.9 MiB、VS Code 6.6 MiB | 占用或近期更新，全部保留。未找到 Cursor 真实标准目录 |

**隔离对照**　macOS 27.2.1 arm64、Rust 1.92.0、Node 26.13.1。基线为本轮开始前含 Build 4 改动的 main 工作区，非裸 HEAD。先保存对应的 release `review_probe`，再构建当前版本。两者 SHA-256 前 16 位分别为 `8749fe3280b76590` 和 `40bc6735a80bcb8c`。对照时已包含隔离属性处理，之后仅调整移动时的占用复查和单测。样本脚本摘要 `5a0b451038d1b4c98f2dfbe07973fe4c4be8a87c595e50258ce1222006e9649e`。

```sh
cargo build --release --locked --manifest-path crates/platform/Cargo.toml --example review_probe
/usr/bin/python3 -B experiments/scan-review/tool_cache.py "$BEFORE" crates/platform/target/release/examples/review_probe --browser
```

同一生成配置，五轮交替，每次进程内连续两次从开始读取范围到引擎返回推荐。正例占用 2,289,664 B，另有 47 项保留对照。基线 14/24，新增 10 项后每次均为 24/24。未重复、未预选、未命中对照项，文件身份和摘要未变。单独授权、编辑器隔离、活跃应用、链接和配置冲突均通过。同期运行其他验收，时间范围重叠，未证实加速。

| 耗时中位数及范围 | 改前 | 改后 |
| --- | --- | --- |
| 初扫 | 1,962 ms（1,423–2,566） | 2,272 ms（1,516–3,072） |
| 复扫 | 2,037 ms（1,415–2,468） | 1,625 ms（1,490–2,181） |

**原生验收记录**　工作区指纹 `5568efc5a60734936a43a54a773c9f7c639f418297144d64a1e5c13532c8c90c`。按下列方式计算本轮相关代码和样本的合并摘要。运行前须在隔离测试配置中核实目标，原生驱动只使用生成的文件和临时进程。

```sh
(git ls-files -mo --exclude-standard -- crates src public/agents acceptance experiments/scan-review/{tool_cache,chromium_cache}.py | grep -v mole_probe | LC_ALL=C sort | xargs shasum -a 256) | shasum -a 256
DEVELOPER_DIR=/Library/Developer/CommandLineTools GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1 CARGO_NET_OFFLINE=true npm run verify:macos
```

| 环节 | 证据 |
| --- | --- |
| 构建及测试 | PASS。前端 36 项，五个 Rust 清单均通过，含引擎 83 项。按仓库设置忽略 6 个历史和原生测试，托盘 API 弃用警告仍在。单独在受限沙箱跑引擎曾因占用查询权限失败，在正常 macOS 进程权限下复跑通过 |
| 原生主窗口 | PASS。[驱动](../../../acceptance/macos/project_cleanup.py)和[交互断言](../../../acceptance/macos/simple_cleanup.js)的 24 个场景通过。含 26 项手选、78 项保护对照。窗口记录扫描 4,435 ms、预览 2,093 ms、执行至可撤销 20,179 ms。外部核对内容、设备号、inode、回执和 4 个隔离标记。单次观测，不代表千项执行时间 |
| 编辑器提示 | PASS。最初复制系统程序时系统限制文件标志，改用普通复制后程序仍被系统终止。改为本地编译只等待标准输入的进程，限定临时应用路径和工作目录。两者同时运行时只剩 8 个无关候选，分别点开卡片都有明确提示。只关闭样本进程后点击重扫，16 个候选均出现，零预选、零回执。未启动或退出用户的真实编辑器 |
| 批量与冲突 | PASS。2,049 项跨 41 页选择、排除、重新全选、逐项核对并取消，零回执。撤销扩展标记、Cursor 配置重新引用及换件均跳过。重启遇同名项目保留新文件，移开冲突后恢复成功 |

最终 `npm run verify:macos` 退出码 0。除上述主窗口场景外，14 个原生 IPC 场景通过。以下结论只覆盖本轮隔离回归，真人试用、长期资源变化和实际可释放空间均未测。

| 验收项 | 结果 |
| --- | --- |
| E2E-01、02、03、06、09、11 | PASS。隔离启动、会话及项目回归、来源隔离、共享文件和占用保护 |
| E2E-07、08 | PASS。只停止临时测试服务，131 ms 和 30,173 ms 后复核。对照进程、端点及文件保持不变 |
| E2E-12、15 | PASS。移动、撤销、重启冲突与跳过换件通过。取消扫描和单项目盘点均为 17 ms |
| E2E-13、14 | 关窗观测和撤权 IPC 通过。60 个样本首尾 RSS 为 129,328 和 129,248 KiB，末次 CPU 0.0%。菜单栏真人试用与后台自动处置 NOT RUN |
| E2E-04、05、10、16、17、18 | NOT RUN。未执行独占文件退役、分支处置、整项目退役、移动中强退与拔卷、系统隐私权限切换或跨版本安装。发布 N/A |

回退可先从「管理范围」关闭新增来源，在清理记录中恢复已移动的项目。保留新回执的读取和恢复实现，避免旧构建无法识别图形缓存回执。仍存在占用采样与系统移动之间的时间窗口。

### Cursor 过期扩展 · 2026-12-18

此前只有 VS Code 能扫描过期版本。现在两个编辑器共用[一套核验规则](../../../crates/engine/src/project/tools/obsolete.rs)，各自绑定独立的授权、扩展目录、配置目录和来源凭据。Cursor 卡片增加「过期扩展」，原有「Cursor 缓存」和「Cursor 扩展与日志」授权均不自动包含它。不会按版本新旧推测是否可移除。

从当前用户家目录下的标准相对路径识别编辑器。Cursor 读取 `.cursor/extensions/.obsolete`、同目录的 `extensions.json` 和 `Library/Application Support/Cursor/User/profiles/*/extensions.json`。只读取对应编辑器的索引，扩展根和编辑器数据目录任一被占用都保留。逐次检查覆盖扫描、预览、移动，撤销时从记录路径重新确定所属编辑器并复核父目录和内容。仅恢复版本目录，不写标记或索引。

本轮使用 macOS 27.2.1 arm64、Rust 1.92.0、Node 26.13.1 和 release 原生窗口。按下文相同口径计算的源码指纹为 `7576e4a978b4faf2e6085f028a95fb8f8a5d43e983e4260644f4817d511e5623`，`tool_fixture.py` 的 SHA-256 为 `0ec1666ad67c872668999d8115e1c367e7f9b50196b126450665fa382dbe663f`。

- `npm run verify` 和 `--simple --tools-only` 通过。34 项前端测试、5 个 Cargo 清单和 7 个原生工具场景。VS Code 默认引用 2.0.0，Cursor 默认引用 1.0.0，各自另有命名配置。16 个候选完成废纸篓往返，含 VS Code 的 1.0.0 和 Cursor 的 2.0.0。复核文件身份、内容、回执路径和 60 个保留对照。仅选 Cursor 时只有一张卡片，过期扩展组可全选、取消。核对后在 Cursor 命名配置里重新引用 2.0.0，执行跳过且无可撤销动作。
- `tool_cache.py --editors` 通过。打开 Cursor 设置或扩展文件、破坏 Cursor 默认索引都使相关候选消失。设置占用或索引损坏时，VS Code 的合格版本仍可选择。五轮交替的 14 项缓存对照与后续扩展检查分开，未据此估计过期扩展扫描耗时。
- 完整回归 `npm run verify:macos` 通过，包含 23 个原生窗口和 14 个 IPC 场景。6 个 Rust 用例按原配置忽略，构建仍提示 Tauri 托盘 API 已弃用。
- 本机未找到 Cursor 标准扩展目录，真实 Cursor 数据未验证。所有移动和撤销均限定在临时样本。

### 按类型批量选择 · 2026-12-18

[类型明细](../../../src/simple/cache-list.tsx)将网页缓存、代码缓存、扩展安装包、诊断日志、离线缓存和过期扩展分开。按工具查看时只选当前工具，按类型查看时覆盖已启用工具中同类型的候选。复选框只影响有候选 ID 的项目。部分勾选时再点击补齐整组，全部勾选时点击清空整组。分组、明细、预览和回执都沿用同一清单。分页只控制一次渲染多少行，用户无需反复扫描。

- 已统计占用为规则目录内已核实的候选和保留项的分配字节数之和，按文件系统块数换算。保留项缺少字节数时不推算。已统计占用会受 APFS 克隆、共享存储和应用活动影响，不等于可释放空间。工具缓存统计不包括全部用户配置、源码或其他未授权目录。
- 工具扫描不再使用每来源 12 项、20,000 条目、累计 512 MiB 或单文件 256 MiB 的截断。按块读取并响应取消。扩展元数据和 ZIP 结构仍有独立的格式安全边界。项目内 Cargo、npm 等各自的核验规则未改变。
- 候选按 ID 索引核对。系统占用查询按参数大小分块，移动前对工具文件每组最多 64 项复查占用，超过 750 ms 会刷新，异常时单项复核。内容、路径和文件身份逐项重验。快照与系统调用之间仍有竞争窗口。移动和撤销按项目记录回执。整组操作可能部分成功。
- [过期扩展](../../../crates/engine/src/project/tools/obsolete.rs)使用独立授权键。只接受 [VS Code 明确标为移除的版本](https://github.com/microsoft/vscode/blob/main/src/vs/platform/extensionManagement/node/extensionManagementService.ts)且必须是标准目录下的直接子目录。核验默认和其他配置的扩展索引、清单发布者、名称和版本。保留被引用、含链接、身份不符、含 Git 目录或无法确认的版本。扫描、预览和移动前均复核，平台移动时再次核对标记。目录指纹覆盖相对路径、身份、权限与普通文件内容。恢复时核对废纸篓内的目录内容和恢复结果，拒绝覆盖。标记和扩展配置保持不变。

本次本地验收源码和样本指纹分别为 `9f7b4c46ea9c5db326ba5d0ad02716afe058cc39003692126824746cdbc1ac0b` 和 `6705edd117e39e589f53002080e9095f7d5889b5334c12dff67962a2fdf35fac`，计算方法同下。

| 检查 | 本轮证据 |
| --- | --- |
| 分组与授权 | 33 项模型测试通过，含 10,001 项的汇总、单项排除及预览差异。首次连续展开多个分组时只保留了最后一次状态，改用基于前一状态的更新并逐组断言，原生复测通过 |
| 规模测试 | 隔离 HOME 生成 2,049 个同类文件，逻辑容量超过 512 MiB。原生窗口一次选中、第二页排除、重新全选，逐一核对 41 页完整路径，取消后所有内容不变，零新增回执。未执行数千文件的移动。另用一次性临时 HOME 在发布版引擎下生成 20,001 个有效网页缓存文件（分配 81,924,096 B）和一个文本对照，单次只读扫描用时 15.12 s，全部命中，零警告，文件未变。时间包含进程启动，不代表用户环境中的预期耗时 |
| 扩展与恢复 | 15 个隔离候选通过废纸篓往返，含一个过期扩展目录。默认和其他配置引用的版本、标记为 false 的版本、清单错配与链接均未移动。核对后撤回标记与替换 VSIX 的测试均跳过。重启冲突后恢复通过 |
| 真实目录 | 仅使用限定来源的读探针和临时数据库检查。没有处置真实文件。未测多用户、长期资源开销或跨系统版本 |

本轮 `npm run verify:macos` PASS。构建、33 项模型测试、5 个 Cargo 清单、22 个原生窗口场景及 14 个 IPC 场景通过。沿用仓库配置忽略 6 个 Rust 测试，仍有 Tauri 托盘 API 弃用警告。E2E-01、02、03、06、07、08、09、11、12、15 的隔离回归通过。2,049 项样本从开始扫描到显示结果耗时 5,124 ms，完整选择、核对和取消场景共 11.79 s。预览未移动大批量样本。15 项隔离移动和恢复场景保留了 53 个对照。取消扫描 11 ms，取消项目盘点 12 ms。服务退出后 95 ms 和 30,151 ms 复核通过。E2E-13、14 仅验证 IPC 关窗监测和撤权，60 次采样首尾 RSS 为 126,128、121,456 KiB。菜单栏人测、后台自动处置和 E2E-04、05、10、16、17、18 NOT RUN。未打包或发布。

### 上一轮合并入口和编辑器验收 · 2026-12-18

在 macOS 27.2.1 arm64 上运行。Rust 1.92.0，Node 26.13.1，Tauri 使用 release 配置与隔离 HOME。相对路径按 C 序排列，逐文件计算 SHA-256 后对输出再取 SHA-256。范围为本轮变动的 crates、src、public/agents、acceptance、tool_cache.py 和 chromium_cache.py，排除 Mole 探针和文档。指纹为 `3ce64a3d7c0cd6f4324ee08b55995285bfe8d46927f6b3a0e387c6feab4ab1eb`。样本脚本指纹为 `6cb5b794d7560f463a0710274de4c7d0c645e5b97311e8001156eaa03fb4a138`。

| 检查 | 当前结果 |
| --- | --- |
| 主窗口与授权 | PASS。31 项前端测试通过，20 个原生窗口场景通过。升级后原有授权保留，手动启用新增范围。Claude 卡片同时显示项目发布包、CLI 和桌面日志、桌面缓存。单独选 VS Code 只出现该工具的四个可选文件 |
| 交互复核 | PASS。用打包后的前端和合成 IPC 数据，在浏览器验证六个产品各显示一个图标，部分授权不会自动扩展。共享文件从 Claude 选中后，Codex 中同步选中，总计 1 MiB。仅有保留项时能查看 VS Code 离线数据的保留原因 |
| 预览与恢复 | PASS。首次 13 项测试在等待核对时超时。合并预览占用查询，并按大批量移动场景调整测试观察时限。补入桌面旧日志后，14 项全量场景扫描 2,218 ms，预览 859 ms，移动至可撤销 12,556 ms。单次观察，含窗口轮询。窗口外核对设备号、inode、SHA-256、回执和 46 个对照。VSIX 同内容换件被跳过，重启冲突文件未覆盖，移走冲突后恢复原件 |
| 真实目录 | 仅只读检查。使用临时数据库和限定工具来源的引擎探针，未在个人目录执行移动或撤销。编辑器打开时保留，离线存储不纳入可移量。未验证所有版本、平台或实际释放空间 |

`npm run verify:macos` PASS。构建、前端测试、五个 Cargo 清单、原生主窗口 20 场景及 IPC 14 场景通过。六个 Rust 测试按仓库配置忽略。Tauri 托盘 API 仍有弃用警告。

| 任务 | 本轮结果及范围 |
| --- | --- |
| E2E-01、02、03、06、09、11 | PASS。隔离启动、原有会话与项目回归、授权、共享与占用保护 |
| E2E-07、08 | PASS。测试服务退出后 100 ms 和 30,140 ms 复核，独立对照保持不变 |
| E2E-12、15 | PASS。系统废纸篓往返、换件、重启冲突和恢复。取消扫描及项目盘点分别为 13 ms 和 14 ms |
| E2E-13、14 | 关窗监控和撤权 IPC 通过，60 个样本首尾 RSS 为 126,304 和 121,616 KiB，末次 CPU 0.1%。菜单栏人工试用及后台自动处置 NOT RUN |
| E2E-04、05、10、16、17、18 | NOT RUN。未测试独占文件退役、分支处置、整项目退役、强退和拔卷、系统隐私权限切换及跨版本安装。发布 N/A |

### 上一轮编辑器隔离对照

使用下方初版的构建命令生成两个 `review_probe`，运行 `/usr/bin/python3 -B experiments/scan-review/tool_cache.py <基线探针> <当前探针> --editors`。引擎打开后计时，包含来源发现、会话扫描和推荐。固定 14 项样本共 592,422 B，分配 643,072 B，另有 29 个内容对照，五轮交替顺序，每轮首次扫描后同一进程复扫。

| 扫描 | 基线中位数及范围 | 当前中位数及范围 |
| --- | --- | --- |
| 初扫 | 605 ms（477–1,440） | 1,364 ms（897–2,209） |
| 复扫 | 783 ms（433–1,170） | 1,638 ms（897–2,064） |

覆盖 PASS。基线只扫原有会话来源，每轮工具文件命中 0/14。新版本开启全部九项工具范围，每轮命中 14/14，未预选、未重复。分别指定来源也与预期一致。打开编辑器设置后，该编辑器目录的所有候选均消失，独立的 Cursor Agent 旧日志仍可列出。样本内容哈希与文件身份校验通过。同期有其他验收任务，计时仅记录观测，不能单独归因或推算真实用户数据耗时。没有测试长期 I/O、唤醒或系统净释放量。

## 清理范围

从首页或「守护」选择检查范围，扫描后进入对应的工具卡片。已有用户需要手动启用新增来源。新用户可以在引导页取消任何来源。扫描范围和清理选择分开保存，工具文件每次扫描后都要重新勾选。核对页显示绝对路径、原因和已分配空间。移入废纸篓后可以立即撤销，或重开应用从「项目 → 清理记录」恢复。清空废纸篓后无法通过 Custodian 恢复。

| 独立来源 | 家目录下的规则 | 可选条件 |
| --- | --- | --- |
| Gemini 浏览器缓存 | `.gemini/antigravity-browser-profile` 的 Default 浏览器缓存、组件包和指定图形目录 | 不检查 Gemini 会话、登录资料、浏览历史和本地存储。网页、代码和图形至少 24 小时，下载包至少 7 天未修改 |
| Codex 插件目录缓存 | `.codex/cache/remote_plugin_catalog` 中的 16 位小写十六进制 JSON 快照 | 至少 7 天未修改。核对版本、时间和插件列表。保留已安装插件、应用工具、运行时及临时仓库 |
| Codex 组件缓存 | `Library/Application Support/Codex` 下的 `component_crx_cache` 和 `extensions_crx_cache` | 至少 7 天未修改的完整下载包，保留元数据 |
| Codex、Claude、VS Code、Cursor 图形缓存，各自独立 | `Library/Application Support/{Codex,Claude,Code,Cursor}` 中指定的 GPU、Dawn、Graphite 和 GPUPersistentCache 目录 | 整组文件至少 24 小时未修改，全部核验通过才允许整目录选择 |
| Codex 缓存 | `Library/Caches/Codex` 下的 `Default`、`codex-browser-app` 和 `Default/Partitions/codex-*` | 仅浏览器缓存。Codex CLI 会话和认证文件保留 |
| Claude Code 日志 | `Library/Caches/claude-cli-nodejs/<项目>/errors` 或同级 `mcp-logs-*` | 仅时间命名的旧 JSONL 诊断日志。每行需有有效时间和 debug 或 error 文本。保留整个 `~/.claude` |
| Cursor 缓存 | `Library/Application Support/Cursor` 的浏览器缓存及 `.local/share/cursor-agent/logs/*.log` | 旧日志每行需有时间和可识别的级别。保留 User、扩展和工作区数据 |
| Codex 桌面缓存 | `Library/Application Support/Codex` | 仅识别浏览器缓存，保留更新包和应用状态 |
| Claude 桌面缓存 | `Library/Application Support/Claude` | 浏览器缓存及 `Cache.noindex/Cache_Data` |
| Claude 桌面日志 | `Library/Logs/Claude` | 仅匹配明确列出的日志名，逐行校验时间和日志级别 |
| VS Code 缓存 | `Library/Application Support/Code` | 浏览器缓存、编译缓存、扩展安装包、旧日志。离线存储只报告占用 |
| VS Code 过期扩展 | `.vscode/extensions/.obsolete` 中值为 true 的直接子目录名 | 只支持稳定版、三段版本号、无平台后缀或 darwin-arm64、darwin-x64、universal。默认配置和其他配置均无引用才允许选择 |
| Cursor 过期扩展 | `.cursor/extensions/.obsolete` 中值为 true 的直接子目录名 | 与 VS Code 共用版本名、清单、文件树和占用校验，仅核对 Cursor 自己的默认和其他配置 |
| Cursor 扩展与日志 | `Library/Application Support/Cursor` | 与 VS Code 共用编译缓存、安装包和旧日志规则。离线存储只报告占用 |
| MCP 缓存 | `.cache/chrome-devtools-mcp/chrome-profile/Default` 和 `Library/Caches/ms-playwright-mcp/mcp-*/Default` | 仅浏览器缓存。保留 Cookie、登录状态、本地存储、配置、下载的浏览器和其他 MCP 服务器 |

[工具目录参考 Mole V1.77.0](https://github.com/tw93/Mole/blob/93c4541fecc7d2e0f1e4c590498de37b84ad42aa/lib/clean/dev.sh#L5572-L5615)、[MCP 范围](https://github.com/tw93/Mole/blob/93c4541fecc7d2e0f1e4c590498de37b84ad42aa/lib/clean/dev.sh#L6952-L7069)和 [Cursor Agent 日志](https://github.com/tw93/Mole/blob/93c4541fecc7d2e0f1e4c590498de37b84ad42aa/lib/clean/dev.sh#L7373-L7387)。Claude Code 缓存目录采用[公开问题中的样例](https://github.com/anthropics/claude-code/issues/69427)，路径可能随版本变化。未引入 Mole 二进制、脚本或运行依赖。

编辑器目录参考 [Mole 的 VS Code 与 Cursor 规则](https://github.com/tw93/Mole/blob/93c4541fecc7d2e0f1e4c590498de37b84ad42aa/lib/clean/app_caches.sh#L586-L681)。只支持稳定版 Code 的标准目录和 Cursor，保留 User、workspaceStorage、未标记移除或配置仍在引用的扩展、GPU 缓存和未知格式。WebStorage 下只统计符合分片与桶路径的 CacheStorage 普通文件占用，无法保证其中没有用户的唯一副本。保留量不计入可选字节。

- 编译缓存限定在 `CachedData/<40 位提交哈希>/chrome/{js,wasm}`。扩展安装包限定在 `CachedExtensionVSIXs`，检查发布者、名称、三段版本号和支持的平台后缀，至少 7 天未修改。核验 ZIP 中央目录及两个本地文件名 `extension.vsixmanifest`、`extension/package.json`，不解压、不执行，也没有校验签名或文件内容。保留 ZIP64、多卷和带注释的包。
- 编辑器日志只识别日期目录以及其下的 window、exthost 和扩展 ID 层级，逐行核验时间与级别。编辑器数据目录被占用或无法确认占用时保留。批量预览共用一次占用快照并按文件列表复核，实际移动前每个文件重新检查。

- 浏览器文件至少 24 小时未修改。仅在 `Cache`、`Cache/Cache_Data`、`Code Cache/js` 和 `Code Cache/wasm` 接受 16 位十六进制名加 `_0` 或 `_1`。检查 [Chromium Simple Cache 文件结构](https://raw.githubusercontent.com/chromium/chromium/main/net/disk_cache/simple/simple_entry_format.h)与[落盘版本 5](https://raw.githubusercontent.com/chromium/chromium/main/net/disk_cache/simple/simple_backend_version.h)。未做完整浏览器索引、键散列和 CRC 校验。保留索引及未知格式。日志至少 7 天未修改，每行不超过 64 KiB。时间取文件修改时间，无法据此断定最后使用时间。
- 工具缓存逐文件核验。识别不到、被占用、存在链接、权限异常或独占空间无法确认时保留。浏览器范围内有打开文件时保留该规则根下的缓存，日志按所在目录检查。占用判断来自本机打开文件快照，存在检查与实际移动之间的时间窗口。
- 仅为识别格式和核对摘要在本机读取文件，不把日志正文或浏览器缓存内容写入清单。日志可能是唯一副本。保留不在规则内的用户笔记。手工伪造出完全相同结构的文件仍可能被列为候选。

## 方案和影响

两份独立设计都主张工具和项目分开枚举。候选 A 复用目录树凭据，候选 B 按来源限定根和叶目录。按范围、恢复、路径与占用、选择体验、成本分别评为 5/5/4/4/4 与 5/5/5/4/4。最终使用 B 的范围和 A 的平台路径复核，清理单位进一步缩小到单文件。整个缓存目录中可能夹有手稿，批量移动目录还会增加重建后的撤销冲突。当前支持一次选择同类型的全部可选文件，仍只覆盖已验证的格式。VS Code 和 Cursor 过期扩展单独核实整个版本目录。

- [发现与验证](../../../crates/engine/src/project/tools.rs)由 Rust 固定规则确定路径。主窗口和独立扫描请求共用同一份清单。仅选工具时不要求项目或会话。勾选原有 Codex 或 Claude Code 会话来源并不会授权工具清理。
- [选择与预览](../../../src/simple/review.ts)核对来源、路径、总量和指纹。引擎只接收当前清单和候选 ID，重新扫描、取消、过期或使用过的预览均不能继续授权。核对和移动前重读文件身份、各级目录、占用和 SHA-256。执行仍走 [Custodian 回执](../../../crates/engine/src/project.rs)与 [macOS 系统废纸篓](../../../crates/platform/src/mac_files.rs)，恢复复核目录身份，拒绝覆盖。
- 后台监控、菜单栏跳转、会话归属、依赖清理和 Windows 引擎没有新增自动动作。旧项目 manifest 的 JSON 形状不变。回退时先用新版恢复仍需撤销的工具文件，再关闭新增来源或回退实现。旧版本无法理解新增工具回执。

## 初版四个来源的反例与复验

两个同模型独立审查者在隔离副本运行，实施方复跑全部发现，合并重叠项，未丢弃发现。

1. `python3 repro.py` 原为 5 项，期望 2 项。无效时间、截短的 32 字节缓存也入选。修正后为 2 项，打开 Cursor 日志后仅余 1 项。第二份 `python3 verifylogs.py` 的 Claude Code 和 Cursor 候选数从 2、3 降到预期的 1、2。把伪时间、损坏的后续行及缺失尾记录加入[固定样本](../../../acceptance/macos/tool_fixture.py)。
2. `node scope.cjs` 模拟目录消失，原有来源按钮隐藏但仍向引擎发送该来源。修正后所选来源仍显示，可点按取消。此项使用真实前端模块和模拟 IPC。
3. 沙箱内占用信息不全，正例全部保留。具备系统占用检查权限后重跑。第一次完整原生回归在旧配置等待新增来源自动启用时超时，改为先断言原有两项未变，再逐个点击开启。未修改产品授权逻辑来适应测试。

## 初版四个来源的验收记录

环境为 macOS 27.2.1 arm64、Cargo 1.92.0、Node 26.13.1、系统 Python 3.9.6。原生窗口和引擎探针使用 release。样本脚本 SHA-256 为 `9ceb72b034e717fcf900b24c28a4a45e4af72e360c1f46681da492487ba1e60c`。

| 质量门 | 结论与证据 |
| --- | --- |
| 主窗口 | PASS。[默认入口自动操作](../../../acceptance/macos/simple_cleanup.js)全部 20 个场景通过。原有来源保持已选，新来源需点按开启。工具场景扫描至结果 1,102 ms，手选 6 项核对 2,537 ms，移入至可撤销 2,463 ms。单次观察，含 WebView 轮询。非真人试用 |
| 安全执行 | PASS。[窗口外观察](../../../acceptance/macos/project_cleanup.py)核对 6 个确切路径及回执，撤销后逐项检查设备号、inode、SHA-256，36 个对照哈希不变。仅启用 Codex 缓存时只列出 1 项，核对后换成同内容同 mtime 的新 inode，状态为 skipped。另一次只移动 1 项，重启后保留冲突文件，移开冲突后原件恢复 |
| 扫描边界 | PASS。[只读对照](../../../experiments/scan-review/tool_cache.py)在无会话样本下按来源分别命中 1、1、2、2 项。只选 Codex 会话、目标被打开、同一浏览器根下 Cookie 被打开、目录换成符号链接，预期目标均未入选。无重复、无默认选择。6 个正例逻辑合计 290,044 B，分配 311,296 B，19 个内容对照及附加链接。未推算实际释放空间 |
| 浏览器格式 | PASS。[独立 Chrome 样本](../../../experiments/scan-review/chromium_cache.py)只访问临时回环页。第一次对图标请求也返回了主页面，生成两条缓存。限定根路径后获得 1 份 65,987 B 的真实缓存，将副本放入临时 MCP 路径并调旧 mtime，初扫和复扫均正确识别，零预选，内容相同。没有启动 MCP 客户端或读取真实配置 |
| 发布、迁移与人测 | N/A。未提交、打包、发布。NOT RUN 真实 Agent 账号和版本矩阵、个人目录实扫、多用户及长时资源曲线。不推断真实设备命中率 |

### 复跑

先在项目根准备已锁定依赖。下列原生验收只对测试样本发起废纸篓和恢复动作，需要交互式 Mac。单跑工具入口可在构建后使用 `/usr/bin/python3 -B acceptance/macos/project_cleanup.py --simple --tools-only`。

```sh
export DEVELOPER_DIR=/Library/Developer/CommandLineTools
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1 CARGO_NET_OFFLINE=true
npm run verify:macos
lab=$(mktemp -d /private/tmp/custodian-tools.XXXXXX)
git archive 100db131965d294e6655a38b478fdabe819bd6de | tar -xf - -C "$lab"
cargo build --release --locked --offline --example review_probe --manifest-path "$lab/crates/platform/Cargo.toml"
cargo build --release --locked --offline --example review_probe --manifest-path crates/platform/Cargo.toml
probe=crates/platform/target/release/examples/review_probe
/usr/bin/python3 -B experiments/scan-review/tool_cache.py "$lab/$probe" "$probe" --editors
# 可选，使用已安装的 Google Chrome 和新的临时用户目录
/usr/bin/python3 -B experiments/scan-review/chromium_cache.py "$probe"
```

### 对照范围

本轮源码和测试指纹为 `1211f8065112bf0d8105703f3ca6823c70869affbc75d9dcb1a7da650ee0a72b`。按相对路径 C 序排列本轮改动的 crates、src、acceptance 文件及两个新增实验脚本，逐行 `shasum -a 256` 后再对输出作一次 SHA-256。未计文档和前一轮遗留的 Mole 探针。

| 任务 | 状态 | 本轮证据 |
| --- | --- | --- |
| E2E-01、02、03 | PASS | 全新启动、会话与压缩记录回归、同名项目、现有安装包保留。工具单独扫描不依赖历史 |
| E2E-04、05、10 | NOT RUN | 未做独占文件退役、合并分支处置和整项目退役 |
| E2E-06、09、11 | PASS | 工作树保护测试，重复引用、打开文件、链接、扩展属性、来源隔离和身份变化。限定当前测试用户 |
| E2E-12、15 | PASS | 系统废纸篓、立即撤销、跨重启冲突和重试。核对后同内容换件跳过。IPC 取消扫描 7 ms、取消单项目盘点 11 ms，均为本轮单次观察 |
| E2E-13、14 | NOT RUN | 未启用后台自动处置或人工试用菜单栏。关窗与撤权按独立 IPC 验收 |
| E2E-16、17、18 | NOT RUN | 已覆盖部分失败及旧 manifest 反序列化，未做移动中强退、拔卷、系统隐私权限切换或跨版本安装 |
| E2E-07、08 | PASS | 目标服务首次退出检查 66 ms，30,101 ms 后复核无监听，独立对照 PID、端点和文件不变。同端口换进程后重新识别 |

`npm run verify:macos` 整体 PASS，包含构建、25 项前端测试、5 个 Cargo 清单、原生默认窗口 20 场景与 IPC 14 场景。关窗后 60 次抽样，RSS 首尾为 131,808 / 120,112 KiB，末次 CPU 0.5%，撤权成功。6 个标为 ignored 的 Rust 测试没有运行，包括两项真实历史操作或读取探针、四项单独废纸篓探针。原生窗口另行实际执行废纸篓往返。现有 Tauri 托盘 API 弃用警告未改。

### 扫描比较

同机同样本，交替五轮。每个进程在打开引擎后计时至清单返回，同进程再扫一次。不含应用启动或人手选择耗时。旧版检查原有三个来源，新版额外发现并启用四个工具来源。表内单位为毫秒。

| 场景 | 五次观测 | 中位数 | 范围 | 每轮工具候选 |
| --- | --- | --- | --- | --- |
| 基线初扫 | 252、240、235、235、233 | 235 | 233–252 | 0/6 |
| 本轮初扫 | 415、421、418、411、410 | 415 | 410–421 | 6/6 |
| 基线复扫 | 233、232、234、233、238 | 233 | 232–238 | 0/6 |
| 本轮复扫 | 417、414、424、419、406 | 417 | 406–424 | 6/6 |

覆盖率 PASS，20 次扫描未出现集合偏差或文件变更。代价为初扫中位数增加 180 ms，复扫增加 184 ms。同步构建期间另一次对照的初扫中位数为 279 和 492 ms，未混入表格。性能提升未设为目标，未测大规模个人缓存、长期 I/O 和唤醒开销。回收量及卷净变化无法从移入废纸篓字节数推导。
