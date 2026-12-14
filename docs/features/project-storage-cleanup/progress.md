# Custodian · macOS 集成记录

2026-12-14 追加[扫描推荐与原生验收](recommendations.md)。首轮记录保留其当时的验收范围，不能代替新版本复测。

## 2026-12-13 基线

当时项目还没有 Git 元数据，原始版本已经独立备份并核对 SHA-256。

## 性能口径（优化前固定）

在同机离线 Release 下交替五轮，1000 条独立原生 ID 记录，每轮新库首次和同库复扫，禁止漏行或报错；暂定新旧中位用时比 ≤1.5 且每轮绝对增量可接受值 100ms（小于 100ms 增量时单列观察）；进程峰值增量目标 ≤32 MiB。新增项目盘点在本地 1 万、10 万文件上分别以 1s、5s 中位为试验目标，要求分配字节计数一致。新进程不代表清空文件系统缓存。只计 Rust 路径，不作为 UI 或后台的性能结论。

## 决策、证据与下一步

- 0 · macOS 27.2.1 26B131，Apple M4、24 GiB、arm64，Node 26.13.1，Rust 1.92 工具链，使用进程级 DEVELOPER_DIR=/Library/Developer/CommandLineTools。未修改 Xcode 许可或全局设置。99 个原始文件指纹和恢复包另存工作区外。原始应用能扫样例、显示历史、操作独立 Codex 历史，Windows 服务与回收有单独实现；网页原型和 experiments 不计作桌面功能。
- A · sharpen 明确以资源为对象。开发者结束项目后，从会话或项目核实来源、占用和保留项，选定旧版，预览、执行、核对、恢复。监控、扫描、清理及删除历史各自授权。规格已改 macOS 优先。尚未满足的目标仍保留。
- B · architect 与 arena 隔离比较。三个样本头中有两个 ID，单用目录合并会少一条，按路径会多一条。等长替换可骗过路径和大小，文件键与摘要均捕获。SQLite 意图原型重启重放为零，同名冲突保留。kqueue 只订阅父目录时漏掉原位写入。八个采样点的事件、轮询、混合方案分别有 4、6、3 次滞后，仅用于方案比较。选择现有 Engine 渐进迁移，独立来源解析、按原生身份归并和持久回执；监控先实现有界元数据复查，完整事件订阅待做。可见评审者为同系列模型，未做跨模型厂商盲评。
- C · poteto-mode 拆分身份、执行、界面三个独立修改面，后续加入监控。沿用 Tauri 阻塞线程及单 Engine 锁，敏感操作串行。长调用仍会占用同一锁。SQLite 追加 project_actions 表和 settings 项，保留旧数据。前端桥接命令使用驼峰参数及蛇形动作名，历史扫描字段向后兼容。V3 首次显示为历史快照，比较须同一版本和来源根。
- D/E · blast-radius 查验去重与采样、报告、SQLite、旧预览、恢复、后台和 IPC，interrogate 在临时副本中攻击后主执行者复跑。下表记录实证，前端探针是 SSR，移动替身只捕获调用。已确认问题回到 C 修改，独立复核和主执行者复测均完成。F 使用仓库本地 verify-custodian，未使用不存在的 verify-nexiq。后续门尚未关闭，不进入人工交付或 reflect、correct。

|编号和用户影响|复现步骤、改前 → 改后|位置及可重跑检查|
|---|---|---|
|R1 高，重复、幽灵或漏项|同仓四条加两份同 ID 副本及空白、损坏记录，原窗口 4→6→8，现窗口 4→4→4。归档目录改为符号链接会使活动 Codex 记录消失，修后保留并报来源不完整。|workspace.rs 的 history 与 scan_workspace，engine 测试 partial_scan_preserves_siblings_and_does_not_follow_archive_links|
|R2 高，错误归属|Claude 同 ID 跨两个无关仓库，原先只算最后一个，现保留会话且归属待核实。打开副本时按主文件身份漏检，原采样 1/0，现 1/1。|session_metadata.rs 与 session_processes.rs，platform 的 reader_is_observed_by_file_identity_and_project_directory|
|R3 高，过期预览仍发起移动|预览后替换 .git、当前包、改根或 release 权限、增加根链接，原先请求移动。重写目标一直跳过。修后含同 inode 等长改写当前版本共 7 项跳过，未变对照仍调用。|project.rs 的 ReleaseGuard、verify_release，platform 的 changed_release_evidence_invalidates_preview 与 stale_item_does_not_block_independent_batch_members|
|R4 中，错误报告|仅归档原显示 -1 KiB 和 +1 KiB，现一条 0 B。损坏记录从假减少改为不可比较。重启服务从 0 改为未知。两个别名从两个项目各 1 条改为一项 2 条。|workspace-model.ts、workspace-pages.tsx、session-detail.tsx、project-cleanup.tsx；node --test acceptance/model.test.cjs|
|R5 中，范围误读|暂停时原同时显示关窗继续检查。修改为恢复后才检查。将后台开关从样例规则移至监控面板也能操作。|project-watch.tsx、watch.rs，engine 测试 read_only_watch_pause_reopen_replace_and_revoke|

## 真实 CLI 与窗口

临时根内真实 Codex CLI 0.169.0 与 Claude Code 2.1.212 各两个 PTY，独立调试版 WKWebView，模型为本机固定响应。只记录终端关键标记与数目，不保留对话。与改前使用同构脚本，重复和损坏记录在四个进程退出后人工注入。以下秒数来自单次集成验证，从脚本开始累计。

|秒|原生情况|可见信号与实际界面|结论|
|---|---|---|---|
|19.8|两条无输出 sleep 仍在运行|四个原生 ID，Codex 各打开一份记录，Claude 只有项目目录关联。均为近期活跃。|只表达历史活动。未将静默判结束。|
|22.4、26.1|两条中断，再次发起后均可继续|清单 4 条，项目关联未升级为独占内存。|没有回合事件流。|
|29.4–31.9|两端均出现原生权限确认|文件、进程采样与普通等待无法可靠区分，仍显示近期活跃。|审批提示漏报 2/2，误报 0 次不代表有审批能力。|
|32.9、37.4、44.8|应用重启，之后四个 CLI 全退出并复扫|重启旧采样显示待重扫，复扫未匹配进程，保留 4 条历史。|不把进程退出等同于任务完成。|
|45.3、45.7|新增副本、空白和损坏样本|仍为 4 条。|已识别历史漏检 0/4，额外行从 4 降到 0。实时状态延迟没有可测链路。|

## 实验室性能

Release 引擎使用 acceptance/macos/measure.py，临时目录每轮新库，交替五轮，文件系统缓存未清空。1000 条同一合成输入 SHA-256 为 f9fd4fac1ea165ab20b270e65d21ab6b583a689b58c1760d05f4a8b9050c4f35。时间单位毫秒，括号为范围。峰值为 time -l 最大常驻集，仅该进程。同期有编译等本机活动。最终代码重跑结果见[引擎逐轮记录](../../evidence/macos/release-engine.json)和[窗口逐轮记录](../../evidence/macos/release-launch.json)。

|对象|首次|复扫|峰值 MiB|两扫 CPU 秒|数据库字节|
|---|---:|---:|---:|---:|---:|
|原引擎|30.02 (29.23–34.14)|28.95 (28.72–30.92)|16.78|0.06|675840|
|新引擎|34.46 (33.49–53.56)|35.30 (34.01–45.59)|30.94|0.07|1515520|
|1 万个单字节文件|15.67 (15.09–34.14)|14.33 (12.52–15.87)|9.41|0.02|106496|
|10 万个单字节文件|171.47 (167.08–346.59)|177.22 (166.28–219.18)|13.11|0.35|106496|

新增盘点的每轮结果与独立 st_blocks 求和一致。旧引擎没有同口径项目盘点接口。新增身份、路径和快照证据使库增大约 124%，不能当作已完成存储优化。debug 引擎仅测监控调用，1000 文件 30 次中位 6.01 ms，16 项目各 1000 文件 20 次中位 96.21 ms，无变化误报。这不是后台 CPU。长时泄漏、唤醒、I/O、完整 UI 性能、外接卷及大文件压力仍需单列。

内嵌资源的新旧 Release 各启动 5 次，每轮新用户数据根。进程启动至应用记录 opened 的中位数从 223.3 ms（213.7–604.6）变为 226.1 ms（221.9–642.2）。两秒后主进程 RSS 中位数由 105.69 增至 106.50 MiB。这个时点早于稳定空闲，不含独立 WebKit 进程，也不等于首屏可操作时间。实际关窗监控单轮 60 个采样点，主进程 RSS 首末 110736 / 92656 KiB，最后一次 CPU 0.1%。不能据此判断长期泄漏或后台开销差异。

## 验收矩阵

|编号|状态|观察、执行边界与缺口|
|---|---|---|
|E2E-01|PASS|新建配置根，首次窗口勾选两个来源并只读扫描，4 条历史。|
|E2E-02|PASS|启动前已有的两类历史与项目文件可见。范围限已选择的来源。|
|E2E-03|PASS|选择发布包，窗口只列出两份 DMG，旧版可选，当前版保留。未逐类验证其他组合。|
|E2E-04|NOT RUN|从会话列表进入项目并保留全部历史已验证。尚未证明单会话对项目生成物的独占归属。|
|E2E-05|NOT RUN|未实现安全核验和移除已合并工作树。|
|E2E-06|NOT RUN|只读读取主仓登记，全部工作树均保留。合成登记与真实 Git 列表交叉验证，缺少真实脏工作树测试。|
|E2E-07|PASS|macOS 自建回环服务，专属管道、UID、父进程、PID、启动时间、地址和端口核验，目标在 57 ms 时已退出，30100 ms 端口仍空。未验证跨端口重拉。|
|E2E-08|PASS|同名对照进程持续监听，独立 lsof 核对；旧授权、错误路径及 PID、所有者、启动时间或端口不符均拒绝。|
|E2E-09|PASS|双来源四条合成记录，主项目按目录身份归组，单选一个旧 DMG，8 个控制文件 SHA-256 全部保持；另有真实 CLI 同仓观察。|
|E2E-10|NOT RUN|全项目退役未打通，完整源码、临时分支、外部依赖和服务不开放批量处置。|
|E2E-11|NOT RUN|已测硬链接拒绝、符号链接跳过。多项目共享依赖和写入者的完整生命周期尚未覆盖。|
|E2E-12|PASS|原生隔离缓存回收、定位 API 和恢复。项目包真实回收和恢复，未提供项目包专用访达定位。|
|E2E-13|NOT RUN|项目撤权已核实列表清空。样例到期规则撤权有引擎回归，真实项目不执行后台清理规则。|
|E2E-14|NOT RUN|实际关窗后 WebView 销毁、约 60 秒识别变化、进程重开后可撤权。未实点菜单栏生命周期全链。|
|E2E-15|PASS|独立合成仓库的替换、占用、同 inode 原位改写、仓库变更、权限和范围变更均阻止移动。未证明所有竞态。|
|E2E-16|NOT RUN|批次部分跳过、模拟中断、重启防重放、真实回收后重启与恢复通过。未在实际移动系统调用中途强退。|
|E2E-17|NOT RUN|归档根链接、挂载边界检查、替换登记有局部证据；未实际拔卷或撤销系统隐私权限。|
|E2E-18|PASS|原引擎创建新 V3 数据库，当前引擎读取并复扫为 V4。旧快照、后台设置、来源撤权、控制文件均保持，无新增回执。仅覆盖紧邻版本和此样本。|

### 从原生窗口观察的使用体验

在隔离 WKWebView 中使用测试脚本操作构建后的真实控件。由回环静态服务器提供产物与测试驱动，Tauri 使用 Release 原生后端、SQLite 与系统调用，不是 Mock IPC。另对内嵌资源应用包做启动测试。未进行真实用户研究。项目示例是新建 Git 仓库、Electron 配置、随机字节的两个 .dmg 样本，不是经过签名或可安装的真实发行包。

从首次默认勾选样例开始，切换三项来源后，点开始、会话清单、检查产物、扫描、勾旧包、预览、确认，共 10 次点击。加入类型下拉筛选的后续复验另计一次选择。已进入清单后需 5 次。预览直接显示项目绝对路径和将操作的文件，保留项可展开，警示旧版可能只有一份。控制文件为两个来源的四份记录、源码、当前版、配置和忽略规则。重启后原路径存在新文件时拒绝恢复；由观察器另存测试冲突文件后再恢复，内容哈希一致。同卷进废纸篓不声称已经释放相同容量。

末轮原生窗口脚本各阶段用时含进程启动和等待，移动 1.55 秒、冲突检查 0.58 秒、恢复 0.80 秒、撤销 0.46 秒。额外 256 MiB 稀疏文件用于取消检查，点击取消至界面响应 67 ms（单次、约 60 ms 轮询精度）。取消中断递归与摘要计算，不能抢占已发出的系统调用。另有专门测试验证取消后旧预览不可用。

关窗开关原先藏在样例规则里，第一次自动化找不到可用开关。改为在项目监控区直接开关后，监控已在后台运行。脚本曾把常驻开关当成未撤销记录，现同时检查项目行与数据库。服务验收初版假定 lsof 只返回 PID，本机临时回环探针对 -Fp 也返回文件描述符。已按字段解析并要求精确匹配对照 PID、监听地址和退出码。执行停止会占用引擎锁约 30 秒，界面提前说明。后续需让复查在单独任务中进行。服务核验缺失时统一显示未核实，禁止操作。

## 支持范围与代码入口

|来源|能证明的事实|不能证明或执行的事|
|---|---|---|
|Codex CLI|选择 CODEX_HOME 或默认配置，读取活动与归档目录，按来源、配置根身份、UUID 合并。普通记录核对头部和文件名。0.169.0 临时历史归档、恢复、删除已验。|压缩文件仅匹配索引、文件名及帧签名，未解压验内容，不允许据此执行。索引缺失或冲突列为待核实。|
|Claude Code|CLAUDE_CONFIG_DIR 或默认 projects 下的文件名与头部 sessionId 匹配。冲突项目不自动绑定。|仅查前 64 行、最多 512 KiB，后续切目录可能漏掉。无历史处置和审批桥。|
|Codex Desktop|BLOCKED。常用应用目录未发现独立 Codex.app，没有可核验的隔离 Desktop 实例。|没有把 Codex 目录、同名进程、ChatGPT 内置 CLI 或另启的 App Server 当作 Desktop 实测。|
|其他|仅手动登记 Git 主项目，按目录定位。|没有验证其他 Agent 的私有存储和写操作。|

|对象|证据和使用判断|允许的操作及恢复|
|---|---|---|
|会话记录|原生 ID 归并文件引用，设备号与 inode 避免重复计分配空间。头部事实与实际进程打开记录分开。|历史单独授权，符合条件的 Codex 普通历史可归档与取消，永久删除不能恢复。|
|项目源码、依赖、虚拟环境、构建、缓存|按显式根统计 st_blocks；目录名称只作分类。跳过符号链接，硬链接计一次。深度、总量、跨卷或权限导致部分扫描时禁止候选。|只读。未证明独占或可重建时不提供清理。样例缓存另有回收、恢复、永久删除和排队规则。|
|旧发布包|仅支持配置输出为 release 的 Electron 三段数值版本，当前包存在，旧包独占，Git 忽略且未跟踪，lsof 在可见范围没有打开者。|手动选择，5 分钟预览，复查文件键、摘要、目录及权限、清单、仓库和当前版身份，按项写回执。仅本地废纸篓，可尝试无覆盖恢复。不能排除其他项目符号引用、不可见进程、ACL 或最终检查后的竞争。|
|Git 工作树与临时分支|只解析主仓登记，分支有本地基准时核验祖先关系。外部登记路径没有访问授权。|全部保留。工作树内容、未推送改动、真实引用未经核对，不删分支。|
|服务、端口|进程名仅为候选，工作目录只是项目关联。内存采样按 PID 去重。未关联、断线和重启不显示已完成。|只能通过本轮自建进程私有管道正常退出。端口接管或身份不明不可操作。停止无恢复承诺。|
|临时文件、测试数据、Docker|项目内普通文件计入占用，其他目录和 Docker 对象没有独立归属证明。|未知保留，未接 Docker API，不清容器、镜像或卷。|

M1–M2 入口为 crates/engine/src/workspace.rs 46、120、352，session_metadata.rs 63、73，crates/platform/src/session_processes.rs 85。M3–M6 入口为 crates/engine/src/project.rs 449、499、531、600 与 checkouts.rs，crates/platform/src/mac_files.rs 170、mac_services.rs 211。M7 入口为 watch.rs 76、144、178 与 src-tauri/src/main.rs 147、295。M8 展示链为 src/bridge.ts、main.tsx 172、workspace-model.ts 113、194、session-list.tsx 77、session-detail.tsx 208、project-cleanup.tsx 146、project-watch.tsx 6、workspace-pages.tsx 517、operations.tsx。架构保留 Rust 作为授权和执行边界，前端选择不直接变成路径删除。项目、样例与会话历史的账本仍是独立模块，未形成覆盖所有资源的统一授权模型。

## G 阶段质量门

|质量门|状态|依据和后续要求|
|---|---|---|
|隔离样本安全|PASS|所测 8 个控制文件零改动，观察到零误删、误停、越权。原路径冲突、过期预览和无管道拒绝均有独立证据。样本之外不能承诺零风险。|
|安全全覆盖|NOT RUN|缺外部共享引用、卷离线、完整撤权、不同宿主及并发替换场景。|
|核心单包路径|PASS|真实 macOS 系统废纸篓与恢复、可复跑原生窗口及保留哈希。|
|完整产品功能|NOT RUN|完整项目退役、长期自动规则、外部服务、真实工作树退役、跨根及断线会话仍缺。等待审批的两个真实样本均未展示状态，若作为实时追踪验收该项为 FAIL。|
|工程回归|PASS|npm run build 和 9 项前端回归，Rust 正常集 37 项通过。另跑 3 个默认忽略的原生用例。scan 与 src-tauri 无单元用例，按构建与原生窗口验证。需要真实历史库的只读探针未用。|
|Desktop 原生|BLOCKED|需要可独立启动、允许临时配置根的 Desktop 实例。|
|Windows 原生|N/A|按最新决定后置，未主张通过。|
|限定性能预算|PASS|新旧 Release 扫描中位比 1.15 与 1.22，峰值增加 14.16 MiB，盘点及文件核对达试验目标。|
|整体性能|NOT RUN|未测长期内存、完整进程树 I/O、唤醒、开关监控的成对开销及大规模 UI。30 秒服务复查占用引擎锁。|
|体验|NOT RUN|已操作实际窗口并改进提示、开关和恢复流程；未做多窗口尺寸、辅助技术、人类试用与菜单栏全链。|
|H / I|NOT RUN|不具备完整交付条件，尚未请求交付授权。人工复核后才进入 reflect 和 correct。|

## 复跑与回退

在项目根执行。下列原生测试会弹窗，仅在允许创建隔离测试根、回环服务和测试文件时使用。避免真实项目或现有会话介入。

```sh
export DEVELOPER_DIR=/Library/Developer/CommandLineTools
npm run build
node --test acceptance/model.test.cjs
for dir in crates/engine crates/platform crates/scan crates/baseline src-tauri
do
  cargo test --offline --locked --manifest-path "$dir/Cargo.toml" || break
done
cargo test --offline --locked --manifest-path crates/platform/Cargo.toml --test project --test fixture -- --ignored
cargo test --offline --locked --manifest-path crates/engine/Cargo.toml native_isolated_history_actions -- --ignored
/usr/bin/python3 -B acceptance/macos/project_cleanup.py --watch --cancel --service
/usr/bin/python3 -B acceptance/macos/session_detail.py
CARGO_NET_OFFLINE=true npm run tauri -- build --bundles app --no-sign -- --locked
```

原生测试用新 UUID 隔离日志。重复执行时按本轮控制文件核验。旧版本源码解到独立目录后，使用 `acceptance/macos/upgrade.py BASELINE_SOURCE` 和 `acceptance/macos/measure.py BASELINE_SOURCE`。启动对比用 `acceptance/macos/launch.py BEFORE_BINARY AFTER_BINARY`，需退出其他 Custodian 实例。原版可在独立副本 npm run build 后执行 `cargo build --offline --locked --release --manifest-path src-tauri/Cargo.toml --features tauri/custom-protocol`。不启动默认真实配置。

当前内嵌应用位于 src-tauri/target/release/bundle/macos/Custodian.app，主二进制 SHA-256 为 7ed2cc82153e9b7a8fa0d6ddc5cf4cc6b57e83d43b18ac2fe47a07e06f633eba。仅供本机测试，未签名、公证或发布。建议只选隔离样例。若需回退，先从新版回执完成必要恢复、暂停监控和样例规则、退出应用。将 before.tar.gz 解到空目录，用 before.sha256 核验后从独立副本运行，采用新的 CUSTODIAN_RUN_ID。保留新旧数据库及回执，勿覆盖现有工作、勿用旧程序写入新版库。回退代码不会撤销已执行的系统动作。

下一轮优先解决有明确授权边界的真实工作树退役、共享与在用证据、自动规则撤权以及长任务占锁。另需独立 Desktop 测试环境，避免对当前聊天或个人数据做破坏性验证。未发布、未推送、未修改全局配置。
