---
goal: 在隔离环境验证扫描后按项目复核与恢复
version: '1.0'
date_created: 2026-12-16
last_updated: 2026-12-16
owner: Custodian
status: 'In progress'
tags: [feature, research, macos]
---

# Introduction

![Status: In progress](https://img.shields.io/badge/status-In%20progress-yellow)

以 [PRD](prd.md) 为输入，基于 c1f31d4。分研究版和本次正式接入两轮。正式接入更新见第 10 节。仓库脚本从根目录运行。

## 1. Requirements & Constraints

- **REQ-001**: R1、R2 对应只读扫描、来源与按项目去重。
- **REQ-002**: R3、R4 对应证据分级、保留项与显式确认。
- **REQ-003**: R5、R6 对应可验证恢复、分类质量与可复现实验。
- **SEC-001**: 仅临时 HOME 和合成记录。第三方输入不进 ProjectSelection，不赋予删除或终止能力。
- **CON-001**: 无真实历史、无系统清理、无全局 hooks、无发布、无大规模生产重构。原型与生产静态入口隔离。
- **GUD-001**: 先给可读影响和保留原因，再展开路径证据。无权限、无候选和检查失败是不同状态。
- **PAT-001**: 一个扫描世代一份身份集合。只有后端签发预览，确认后按回执恢复。

## 2. Implementation Steps

### Implementation Phase 1

- GOAL-001: 固定事实基线与可重复反例。通过条件是每种策略的误报和漏报均可重算，含失败结果。

| Task | Description | Completed | Date |
|---|---|---|---|
| TASK-001 | R1、R6 · 对照 src/entry.tsx:15、src/simple/app.tsx:235、src/simple/popover.tsx:100 与 src-tauri/src/main.rs:312 的 scope、选项和错误流，记入 research.md。TEST-001 | ✅ | 2026-12-16 |
| TASK-002 | R2、R3、R6 · 在 crates/platform/examples/review_probe.rs 的 main 中用临时根调用 scan_workspace、scan_recommendations 两次。experiments/scan-review/bench.py 的 seed、inspect、score 使用相同目录交替运行固定 Mole 与引擎五轮。TEST-002 | ✅ | 2026-12-16 |
| TASK-003 | R1、R3、R5 · 运行 experiments/scan-review/lifecycle.py 的 codex、service 和监测探针，验证真实线程、模拟启动器退出、原生恢复及冲突。依赖 TASK-002 的二进制。TEST-003 | ✅ | 2026-12-16 |

### Implementation Phase 2

- GOAL-002: 研究版原型能从首次扫描走到恢复，三种视角共用同一份数据。依赖 GOAL-001。

| Task | Description | Completed | Date |
|---|---|---|---|
| TASK-004 | R1–R5 · experiments/scan-review/index.html 以 id 为选择键、project 为根、agents 为多值引用。render 按 group 切换，review、confirm、receipt 状态分离。仅模拟复查与冲突。TEST-004 | ✅ | 2026-12-16 |
| TASK-005 | R2–R6 · experiments/scan-review/ui.cjs 对三种入口运行相同选择和恢复，记录操作、时间、风险、空状态和窄窗，写入 verification.md。依赖 TASK-004。TEST-004、TEST-005 | ✅ | 2026-12-16 |
| TASK-009 | R3、R4、R5 · 在 experiments/scan-review/selection.js 将同范围选择与单次票据分开。acceptance/macos/project_cleanup.py 增加独立 --review 模式，调用 experiments/scan-review/native.js，按临时根、文件指纹、选择和回执交叉验证。依赖 TASK-004。TEST-008 | ✅ | 2026-12-16 |
| TASK-010 | R3、R6 · bench.py 对照生成清单与未知覆盖，check_labels.py 反证同名路径、内容边界与链接。resume.py 使用离线 tsc 验证缓存与依赖影响。TEST-009 | ✅ | 2026-12-16 |

### Implementation Phase 3

- GOAL-003: 生产接入，本次已获实施授权。依赖 GOAL-002。发布仍需独立标注和真人验收。本轮仅在隔离环境验证执行。

| Task | Description | Completed | Date |
|---|---|---|---|
| TASK-006 | R2、R3 · crates/engine/src/project.rs:609 与 project/folder.rs:487、740、942 以显式 suggested、retained、warnings 表示准入和覆盖，另加 fingerprint。未证明完整的目录不进可执行集合，旧包需确认。src/workspace-model.ts:71 的未知枚举降为保留。TEST-006 | ✅ 实现及隔离回归 | 2026-12-16 |
| TASK-007 | R1、R4 · src/simple/app.tsx:272、324 和 popover.tsx:100 共用已授权 scope，空范围阻断，菜单栏只交接主窗。按 projectKey 聚合。src/simple/api.ts 的 preview 返回与所选 id/root/path/bytes 双向一一对应才显示确认。改选清空预览。保留 project.rs:1060–1106 的 epoch、300000 ms 和现场核验。依赖 TASK-006。TEST-006 | ✅ 实现及隔离回归 | 2026-12-16 |
| TASK-008 | R5、R6 · src/simple/app.tsx:347 的 undo 逐条替换回执，使用 SQLite project_actions 重开读取。无需新表或账号。隔离发行构建复验通过后才考虑邀请试用。开关关闭时只读，回滚前端和规则时保留既有回执读取与恢复。依赖 TASK-007。TEST-007 | ✅ 实现及隔离回归 | 2026-12-16 |

## 3. Alternatives

- **ALT-001**: 路径加闲置天数。成本低，无法排除夹带手稿。
- **ALT-002**: 按 Agent 分组。共享引用需要跨组核对，作为辅助视角。
- **ALT-003**: 直接调用外部清理器。无法复用同一预览和回执边界，暂只做独立只读对照。

## 4. Dependencies

- **DEP-001**: macOS、Xcode Command Line Tools、Rust 1.92、Node、已锁定依赖和本机三款 CLI。交互测试需要 Playwright 与 Chrome。
- **DEP-002**: 外部对照固定 Mole 12fcc3e4438b68c8ac2f1d5581c86fd58660565c。缺少该检出时只运行引擎，不判竞品通过。

## 5. Files

- **FILE-001**: crates/platform/examples/review_probe.rs，编译为独立 example。
- **FILE-002**: experiments/scan-review/，隔离样例、交互原型和测试。
- **FILE-003**: docs/features/scan-review/，需求、计划、研究和脱敏证据。生产路径见第三阶段。
- **FILE-004**: .impeccable.md，记录本次扫描复核设计约束。

## 6. Testing

- **TEST-001**: npm run verify:macos，分开记录单测、默认窗口与旧工作台。重试保留首次失败。
- **TEST-002**: bench.py 断言同一指纹，所有轮次结果稳定，至少保留 team 正例并挡住 env、notes、linked、shared。额外报告伪装文件及漏检，不以脚本成功代替安全通过。
- **TEST-003**: lifecycle.py 与原生 watch、revoke、service，检查监听存活、消失、控制进程、文件哈希及 30 秒复查。
- **TEST-004**: node experiments/scan-review/ui.cjs，三视角同一任务，预览前无移动，返回保留选择，移动后可恢复，冲突不覆盖。
- **TEST-005**: 复测 650×540、宽窗、部分扫描、取消和零选择。真人盲测另行记录。
- **TEST-006**: 扩充 crates/platform/tests/folder.rs、acceptance/macos/simple_cleanup.js。整目录夹带唯一文件、重复 ID、变更来源、双窗口旧计划及扫描失败必须零执行。按 PRD 指标复测召回。
- **TEST-007**: 原生重复恢复、崩溃重开、同卷独占测量与四周真人日记全部通过才提交发布评审。本轮无发布和数据库迁移，回滚研究版只需移除独立实验入口。
- **TEST-008**: node --test experiments/scan-review/selection.test.cjs 及 project_cleanup.py --review，B 忙碌后复现，旧票据失效，新票据只含 A，B、C 哈希与身份不变。
- **TEST-009**: check_labels.py 的错误命中为零。resume.py 五轮离线验证，分别报告构建和恢复。

## 7. Risks & Assumptions

- **RISK-001**: 来源自报 cwd、旧分支引用、inode 及后缀都不足以证明创建者或可再生性。疑点仅进入保留区。
- **RISK-002**: 底层恢复有效不保证用户能找到入口，脚本速度也不等于真人速度。
- **ASSUMPTION-001**: 项目优先、复核准确性优先均待真人验证。商业模式与开源程度不影响隔离代码。

## 8. Related Specifications / Further Reading

[研究](research.md) · [实验与质量门](verification.md) · [现有施工规格](../project-storage-cleanup/spec.md) · [桌面验证](../../m1-verification.md)

## 9. 研究轮交接（接入前）

2026-12-16 · 前两阶段已完成研究与隔离验证。[本轮结果](verification.md)包含工程与原生回归、脚本对照、六项返工及未执行清单。TEST-002 现有策略误选 5 项，结构过滤漏选和误选各 1。TEST-005 真人部分未执行。TEST-008 原生实验通过，未接入默认页。TEST-009 未建立真实生成清单覆盖率。生产阶段 TEST-006、TEST-007 未运行，发布阻断。新增可选驱动不进入默认 CI。

## 10. 正式 P0 接入

启动 GOAL-003 中的实现与隔离验收。TASK-006 在 folder::collect 阻断未证实的目录，硬化工作树忽略项，文件返回显式 suggested 和包含身份、内容、配置的 fingerprint。决策以 items、retained、warnings 和 suggested 表达，避免并存两套状态。TASK-007 在 src/simple/review.ts 集中核对身份与范围，app.tsx 复用现有布局区分预览与执行，popover.tsx 交接，新增按预览 ID 取消的 IPC。TASK-008 接通 project_receipts，按 ID 核验恢复结果。调整 acceptance/model.test.cjs 和 macOS 驱动覆盖 TEST-006、TEST-007、TEST-008，保留原有 IPC 反例。正式发布、独立标注集和真人门仍另验。紧急回退优先关闭推荐动作，保留回执读取与恢复，不回退到旧的默认勾选策略。无表结构变化。

独立反证补充 TASK-006 与 TEST-006。Git 索引可能隐藏改动，主仓链接可能指回同一文件，macOS 资源分支不在普通数据摘要内。候选和执行复查均须拒绝这些输入，复跑同一反例。核对时还须比较项目、分支、理由，恢复必须有明确状态。

### 正式接入结果 · 2026-12-16

TASK-006 至 TASK-008 已实现。[验收明细](p0.md)与[运行记录](p0-evidence.txt)给出实际范围。TEST-006 的误选反例、失效与部分执行通过，完整目录漏选 3 项，双窗口极端时序未穷举。TEST-007 的恢复、重开和冲突通过，最终包启动因已有实例受阻，强退、同卷独占和四周真人日记未验。TEST-008 的独立 IPC 与默认窗口三根复扫通过。Windows x64 仅交叉构建。保留发布评审待办。

## 11. 构建来源增量

- **REQ-004**: R7–R9 复用原扫描授权、一次性预览、原生目录回收和回执。无新的 WebView 写入权限。
- **GOAL-004**: 真实 Cargo 空闲检查产物 3/3 命中，反例零误移，未登记样本保持原判。
- **ALT-004**: 结构过滤误收伪装手稿。单次快照会吸收构建中插入的文件。采用同路径双构建并关闭增量和 rustc 信息缓存，避免 JSON 规范化遗漏字节。
- **DEP-003**: 仅 macOS 写入端使用本地 Cargo、rustc、临时目录、TOML 解析和独占发布。平台无关层验证版本和相对路径。应用数据中保存版本化记录，沿用 SQLite 清理回执，无迁移。

| Task | Description | Completed | Date |
|---|---|---|---|
| TASK-011 | R7 · crates/engine/src/project/provenance.rs 和 src-tauri/src/main.rs 提供显式 --cargo-check，私有副本、冻结编译、全量 SHA256、身份核对与不覆盖发布。TEST-010 | ✅ 开发与隔离验证 | 2026-12-16 |
| TASK-012 | R8 · project.rs 和 project/folder.rs 的 collect、verify、intact 分别核对记录和恢复内容。src/simple/review.ts、app.tsx 仅接入已核实类型，保留视觉。依赖 TASK-011。TEST-011 | ✅ 开发与隔离验证 | 2026-12-16 |
| TASK-013 | R9 · 验证跨平台证据格式、Windows 编译和 macOS 默认原生流程。依赖 TASK-012。TEST-012 | ✅ 开发与隔离验证 | 2026-12-16 |

- **TEST-010**: 引擎单测覆盖不一致、路径、身份。真实 Cargo 合成项目验证前置拒绝和输出变更。
- **TEST-011**: 复用 experiments/scan-review/bench.py，扩展真实构建对照与 acceptance/macos/project_cleanup.py 进行默认窗口回收、变更和恢复。复测缓存与排除。
- **TEST-012**: npm run verify:macos，Windows Rust 目标编译，分列运行和未运行项。

回退先撤销目录推荐入口，保留回执读取和恢复。记录写入失败保留产物，不做自动补签。禁止回退到无凭证推荐。无发布。

独立反例修订 TASK-011、TASK-012 和 TEST-010。只接受完整可解码的本地 Cargo 依赖记录，输入逐项属于暂存源集合，外部依赖直接拒绝。两轮中仅允许已验证的依赖项排列顺序不同，正式凭证仍记录发布那份文件的原始摘要。目录根、子项和文件检查扩展属性，拒绝额外数据。默认模型拒绝父子冲突和伪装缓存。原反例必须复跑。

TASK-011 给本机记录加规范编码校验和，捕捉仍能解析的单字节损坏。只读摘要接口跨平台，不从记录内的名称打开文件。TASK-012 恢复后若新增内容令目录不匹配，保留在原位并标为待复核，避免再次移动未知文件。

TEST-012 首轮遇到 tests/process_attribution.rs 并发清理临时目录时 NotFound。与先前发布包样例相同，进程号加时间读数不保证线程唯一。改用原子序号与独占建目录，保持并发检查与断言，重跑对应测试和完整质量门。

TEST-011 追加控制项。自建名为 cargo 的等待进程只将工作目录设为项目根，未打开产物时也应暂缓。初次观察运行和退出后均选中。将 Cargo、rustc 和 rust-analyzer 活动纳入占用复核，进程退出后同一份记录重新可见。

### 构建来源阶段交接 · 2026-12-16

TASK-011、TASK-012、TASK-013 已完成代码与可运行的验收。[实际结果](build-provenance.md)与[脱敏证据](build-evidence.txt)记录 TEST-010 真实 24 个生成目录和 5 个拒绝案例、TEST-011 原生恢复与夹入手稿、TEST-012 完整工程和平台验证。最终应用 GUI 启动被现有实例阻断，Windows 真机、真人试用与发布仍待验。旧无凭证目录未放开。

## 12. 日常构建推荐和工作台清理

- **GOAL-005**: 未主动签发的真实构建可从默认入口得到单文件建议，所有移动仍受原生边界限制。无新表或监控权限。
- **ALT-005**: 同批对照单文件冗余校验、工具结构和纯命名。后者不能建立可恢复性。按真实重建试验确定最终子集。

| Task | Description | Completed | Date |
|---|---|---|---|
| TASK-014 | R10 · project/cache.rs 与 project.rs 新增 Cargo、npm 与 TS 配置发现和文件核验，mac_files.rs 收窄可回收路径，simple/review.ts 校验类型。TEST-013 | 已完成 | 2026-12-16 |
| TASK-015 | R11 · project.rs 在同轮合并占用查询，异常保守回退，保留预览和执行重验。TEST-014 | 已完成 | 2026-12-16 |
| TASK-016 | R12 · entry.tsx、vite 配置、src 旧视图与样式、model.test.cjs 迁至单一工作台，迁出共享类型。project_cleanup.py 的旧视图驱动改为原生 IPC 测试。TEST-015 | 已完成 | 2026-12-16 |
| TASK-017 | R13 · 验证共享规则、Windows 目标、原生回收与恢复。依赖前三项。TEST-016 | 已完成 | 2026-12-16 |

- **TEST-013**: 用真实离线构建、对照篡改和重新构建验证。只使用隔离临时项目与新配置。
- **TEST-014**: 按来源和样本固定五轮交替对照，回归忙碌与临时恢复。
- **TEST-015**: npm run build、node --test acceptance/model.test.cjs，检查打包图和原生驱动。旧画面断言按新入口或 IPC 等价行为替换。
- **TEST-016**: npm run verify:macos 与 Windows 交叉编译。保留旧回执读取能力。回退关闭新增候选，旧入口回滚与后端独立，无发布。

TASK-014 细化。Cargo 只处理 target/{debug,release}/deps 中与同名库内字节完全相同的单链接 Rust 元数据。npm 只核对可从项目锁文件原样导出的隐藏索引。tsc 扩充受限配置名、常见输出目录与显式 allowJs 根文件。引擎与平台共用只读路径解析器。占用先用扫描轮次状态排除，在本轮结束前用带完整路径的批量 lsof 再核对，出现歧义时逐项处理。独立预览及移动不复用扫描结果。目录和子项不能同时授权。真实构建与再编译由 acceptance/macos/automatic_fixture.py 和 experiments/scan-review/automatic.py 核对。

独立复核调整 TASK-014 与 TEST-013。对全部候选检查项目工具活跃状态，包括 tsc --watch 编译间歇。拒绝无相对路径前缀的编译输入及离线占位文件。支持 files 显式列出、outDir 与缓存所在目录一致且编译记录输出为 ./ 的配置。仅修正工作台缓存分组的影响说明，维持原有视觉。以真实 watch 启停、篡改文件表和 outDir 样本复测。


### 日常构建阶段交接

TASK-014 至 TASK-017 的实施及计划内测试已完成。TEST-013 的 46 个文件与无改时复测、TEST-014 的两组五轮对照、TEST-015 的单一工作台和 TEST-016 的 24 个原生场景与 Windows 交叉构建见[本轮报告](automatic.md)与[脱敏证据](automatic-evidence.txt)。Windows 真机和真人试用未运行。已有应用进程阻止了额外的打包启动对照，未关闭用户实例。回退时先关闭新增路径发现，保留按回执恢复既有文件的路径校验器，旧 UI 可单独回退。

## 13. 大体积文件实施

- **GOAL-006**　按可核对的独占空间发现大文件，保持既有授权、逐项回执与恢复能力。
- **ALT-006**　名称规则、只比索引与整目录移动无法排除混入手稿。选择已有冗余内容与文件系统独占信息共同校验。

| Task | Description | Completed | Date |
|---|---|---|---|
| TASK-018 | R14 · automatic.rs 定位库段，project/cache.rs 共用受限文件打开和分块摘要，macOS 文件描述符获取独占字节。大文件优先，计入 2 GiB 限额。TEST-017 | ✅ | 2026-12-16 |
| TASK-019 | R15 · 从 npm v3 直接依赖 SRI 推导固定目录路径，package.json 和原包作为独立旁证，内容上限 256 MiB，库上限 512 MiB。依赖上一项。TEST-018 | ✅ | 2026-12-16 |
| TASK-020 | R16 · project.rs、simple/review.ts、mac_files.rs 共享授权边界，保持布局，绑定来源、体积和身份。TEST-019 | ✅ | 2026-12-16 |
| TASK-021 | R17 · 实验和验收复用隔离构建，报告可复现收益、性能成本和跨平台限制。依赖前三项。TEST-020 | ✅ | 2026-12-16 |

- **TEST-017**　构建真实大型库，截断、同尺寸修改、链接与 APFS 克隆对照，分块取消。
- **TEST-018**　真实 npm pack、install 和离线 ci，缺包、伪路径及替换反例。
- **TEST-019**　自动推荐核对后移入系统废纸篓、撤销和确认后证据变化原件保留。
- **TEST-020**　同组五轮交替比较，npm run verify:macos 与 Windows 交叉构建。既有回执无新表，回退禁用发现但保留恢复路径。未授权发布。

独立复核返工。TEST-017 加入库尾截断，逐个核对 ar 成员边界直到文件末尾。TEST-018 加入索引错误与原包被写入，校验 npm v5 索引行自带的 SHA-1 和原包占用。SHA-1 只判断索引记录完整，内容仍需 SHA-512 和原包 SHA-256 双重核对。


### 大体积文件交接 · 2026-12-16

TASK-018 至 TASK-021 已完成。TEST-017 覆盖分块中断和库损坏，TEST-018 覆盖离线重装与缓存反例，TEST-019 通过默认窗口两项新场景，TEST-020 已跑五轮对照、工程、原生和交叉构建。详见[验证报告](large-cache.md)和[实测数据](large-evidence.txt)。按原计划回退时先禁用大型文件发现，保留 npm 内容路径的恢复验证逻辑，无数据库迁移。下一阶段保留独立启动和 Windows 原生验证。

## 14. 跨项目 npm 缓存

- **GOAL-007**　按可核验的独占量去重推荐，核实全局副本并保留。
- **ALT-007**　目录遍历和单项目锁文件均不能证明全局缓存无其他消费者。改为以已授权锁记录反查固定缓存路径，跨项目按摘要共享全局证据，只在本轮内存使用。

| Task | Description | Completed | Date |
|---|---|---|---|
| TASK-022 | R18 · crates/engine/src/automatic.rs 严格解析 npm v3 公开依赖及 SRI，project/cache/shared.rs 以固定索引和内容路径核实全局副本，按项目根去重。TEST-021 | ✅ | 2026-12-16 |
| TASK-023 | R19 · 依赖上项，project/cache.rs 和 project.rs 绑定两份索引与全局身份，限定项目相对路径。扫描复用证据，预览和移动独立核验。TEST-022 | ✅ | 2026-12-16 |
| TASK-024 | R20 · 依赖上项，src/simple/review.ts 准入明确来源的相对路径，acceptance/macos 生成隔离 npm 内容，验证移动和恢复、原件变化。TEST-023 | ✅ | 2026-12-16 |
| TASK-025 | R21 · 依赖前三项，experiments/scan-review 比较两个探针、真实锁与反例，验证 Windows 目标及 npm run verify:macos。TEST-024 | ✅ | 2026-12-16 |

- **TEST-021**　跨项目同包、一项目多会话、作用域和传递依赖、非标准 URL、无本地副本。
- **TEST-022**　错误摘要、配置覆盖、占用、链接、索引损坏、不可独占、保留全局目录。
- **TEST-023**　核对预览、系统回收与撤销，确认后改原件须跳过，离线重装。
- **TEST-024**　同机交替五轮，记录两版耗时和字节，复跑工程及原生门禁。

不增加表或外部服务。回退时禁用共享发现，保留原有固定相对路径的回执恢复。无对外发布。

TEST-021 返工。项目清单和锁的根记录一同移除依赖，packages 里的旧条目仍使两个项目误报引用。增加从声明出发的有界依赖遍历，优先匹配最近的安装路径，再向上查找提升依赖。仅使用匹配的公开记录。重复、孤立和环路加入回归。扫描时按库批量查询 Git，只认输出的具体路径，预览与执行仍按项查询。

### 共享缓存交接 · 2026-12-16

TASK-022 至 TASK-025 完成。TEST-021 验证可达关系与去重，TEST-022 验证保守退出和两项目互不影响，TEST-023 验证恢复和变更跳过，TEST-024 覆盖五轮对照、原生与交叉构建。见[实测报告](shared-npm.md)和[脱敏记录](shared-evidence.txt)。未在 Windows 真机或用户实际工作区执行清理。无数据库迁移、提交或发布。

## 15. 多工具缓存与复扫

- **GOAL-008**　新增三类独占项目副本，复扫减少重复哈希，预览与移动仍完整复查。
- **ALT-008**　排除仅依赖文件名、无边界的 YAML 路径、运行项目脚本、复用已签发预览和跨进程缓存。

| Task | Description | Completed | Date |
|---|---|---|---|
| TASK-026 | R22 · automatic.rs 限定路径，project/cache/stores.rs 解析受限直接依赖、两端索引和安装状态，校验副本。不读任意配置路径。TEST-025 | ✅ | 2026-12-16 |
| TASK-027 | R23 · project/cache/incremental.rs 核对独立 Rust 对象、work-products 与库成员，project.rs 接入有界发现和保留原因。TEST-026 | ✅ | 2026-12-16 |
| TASK-028 | R24 · lib.rs 与 project/cache/large.rs 引擎内缓存摘要。候选流程限定只读复用，确认路径独立。TEST-027 | ✅ | 2026-12-16 |
| TASK-029 | R25 · 依赖前三项。src/simple/review.ts 验证来源，acceptance/macos 与 experiments/scan-review 复测，打包核对。TEST-028 | ✅ | 2026-12-16 |

- **TEST-025**　真实包安装、切换、离线重装、索引和声明变化、PnP 和共享保留。
- **TEST-026**　真实构建、归档截断、手改、对象缺失后重编、原件占用。
- **TEST-027**　旧新版五轮、命中统计、改写和预览失效反例。
- **TEST-028**　工程、原生工作台与 IPC、Windows 交叉编译。回退先关闭新增发现及复用，保留回执路径。数据库不变，无发布。

本轮四项已完成。[验证详情](reuse.md)和[脱敏记录](reuse-evidence.txt)涵盖真实安装与离线重建、复扫反例、交替实测、原生工作台和交叉构建。未验证 Windows 实机、真人体验，未发布。新覆盖有首扫开销，暂不推广到更宽松的安装布局。
