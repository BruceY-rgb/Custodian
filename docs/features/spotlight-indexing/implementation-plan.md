---
goal: 验证真实 npm 安装的 Spotlight CPU 收益并在 Custodian 提供手动排除和恢复指引
version: '1.0'
date_created: 2026-12-18
last_updated: 2026-12-19
owner: Custodian
status: 'In progress'
tags: [feature, macos, spotlight, performance]
---

# Introduction

![Status: In progress](https://img.shields.io/badge/status-In%20progress-yellow)

对应[产品需求](prd.md)。依据 2026-12-18 的本地工作区，HEAD 为 `100db13`，含尚未提交的工具缓存及扫描复核变更。行号仅用于定位，以函数名为准。2026-12-19 第一阶段[实验与恢复](evidence.md)完成。产品开发和发布尚未开始。所有命令从仓库根运行。

> **适用范围**　本文件保留手动引导方案。新的[性能建议 Spec v0.2](spec.md)提出一键排除、恢复与推荐算法，尚未实施。下文不授予系统写入权限，也不覆盖一键模式的验收。

## 1. Requirements & Constraints

- **REQ-001**: SP-01。只从本轮已核实的主仓生成根级 npm 目录建议，按目录身份去重。
- **REQ-002**: SP-02。展示路径、影响和适用场景，不推断是否正在索引或是否已排除。
- **REQ-003**: SP-03。用户主动定位目录、打开系统设置、自己添加条目。目录复核失败必须重新扫描。
- **REQ-004**: SP-04。无需历史、扫描或原项目即可获取手动恢复步骤。
- **REQ-005**: SP-05。建议不参与清理，保持现有授权、撤销、回执和非 macOS 行为。
- **REQ-006**: SP-06。先做可见项目真实安装的同机配对实验，结果可复算。
- **SEC-001**: 不读取或改写系统隐私列表，不调用 mdexclude、私有 Metadata API、mdutil 或自动化点击。禁止借助任意路径、URL、命令参数进行外部启动。实验仅由测试人员在专用账户手动更改专用目录的条目。
- **CON-001**: 沿用 npm、React、TypeScript、Tauri 2、Rust 及已有 AppKit 桥。不新增库、网络服务、登录、数据库字段、持久路径、全盘扫描或常驻采样。
- **GUD-001**: 仅原生 macOS 主窗口提供操作。建议默认折叠，错误就地展示，守护页恢复帮助独立于推荐开关。
- **PAT-001**: 复用本次 `ProjectSelection` 的 inventory 和 epoch，建议有独立令牌。沿用 `scan_workspace_checked` 及 `scan_recommendations_with` 清空旧清单的语义，不复用清理 ID。

### 数据契约与边界

| 对象 | 约定 |
|---|---|
| 扫描响应 | 在 `Workspace.recommendations` 增加 `spotlight?: { token: string, root: string, path: 'node_modules' }[]`。只在启用且有命中时返回，按 root 的 UTF-8 字节序排列。令牌用引擎 `id()` 生成并加 `spotlight:` 前缀。展示路径为 root 加 `/node_modules` |
| 内存 | `ProjectSelection.spotlight` 为 macOS 专属 `BTreeMap<String, Hint>`。键为 token，值保存规范根路径、根和目录的 directory_key、uid。每个已核实根只允许一个条目，沿用当前最多 64 个根的限制。禁止写入 workspace_scans、偏好或回执 |
| 定位请求 | `workbench({request:{action:"reveal_spotlight_directory",inventoryId,token}})`。仅接受当前清单令牌，后端重建路径。返回 null 仅表示已发出显示请求，失效返回 `SP_STALE`，系统调用失败返回 `SP_REVEAL_FAILED` |
| 设置请求 | `workbench({request:{action:"open_spotlight_settings"}})` 无参数，仅启动系统设置应用，不保证跳转到子页。成功返回 null，失败返回 `SP_SETTINGS_FAILED`。两类请求限 main 窗口，来自其他窗口返回 `SP_WINDOW`。非 macOS 不注册这两个枚举分支 |
| 版本兼容 | 旧响应缺字段、格式不合规、浏览器演示或平台未确认时不显示建议。旧清理字段和命令不变。无数据迁移，禁用后无记录需要清理 |

## 2. Implementation Steps

### Implementation Phase 1

- **GOAL-001**: 在写产品代码前，得到 5 对有效数据及重建目录的独立观察结果。若 TEST-002 未达标或发生误改，停止进入下一阶段，在实验记录写明原因。

| Task | Description | Completed | Date |
|---|---|---|---|
| TASK-001 | REQ-006。新增 `experiments/spotlight-indexing/bench.py` 的 prepare、sample、run_pair、score。按第 6 节固定夹具、AB 顺序、统计与失败规则。新增同目录 `bench_test.py` 测试计时和判定。运行 TEST-001。 | ✅ | 2026-12-19 |
| TASK-002 | 依赖 TASK-001。REQ-006。按 TEST-002 在专用 Mac 账户执行测量和恢复，把脱敏逐轮数据、异常、结论写入 `docs/features/spotlight-indexing/evidence.md`。若该目录在原地安装后不再排除，不得改测整个父目录替代。 | ✅ | 2026-12-19 |

### Implementation Phase 2

- **GOAL-002**: 依赖 GOAL-001。仅从已核实的项目根生成建议，清理候选与权限保持原样。TEST-003 至 TEST-005 通过。

| Task | Description | Completed | Date |
|---|---|---|---|
| TASK-003 | REQ-001、REQ-005。新增 `crates/engine/src/project/spotlight.rs` 的 Hint、inspect、rows。inspect 依照下方规则读取元数据。于 `crates/engine/src/project.rs` 的 ProjectSelection 约 150 行加默认空映射，在 inventory::recommendations 的 inspected_roots.push 后约 765 行收集；在 report 约 985 行附加独立字段。执行 TEST-003。 | 否 | 未执行 |
| TASK-004 | 依赖 TASK-003。REQ-003、REQ-005。在 `crates/engine/src/project.rs` 增加 macOS 专属 Engine::spotlight_directory，按下方复核规则返回 PathBuf 或 SP_STALE。禁止消费清理预览或候选。执行 TEST-004。 | 否 | 未执行 |
| TASK-005 | REQ-003、REQ-004。在 `crates/platform/src/mac_files.rs` 新增 reveal_directory，复用现有 custodian_mac_reveal。于 `crates/platform/src/lib.rs` 增加 macOS 包装函数 reveal_spotlight_directory 及 open_spotlight_settings。后者用 std::process::Command 直接执行固定的 `/usr/bin/open`，唯一参数为 `/System/Applications/System Settings.app`，检查退出状态。用替身测试失败分支。 | 否 | 未执行 |
| TASK-006 | 依赖 TASK-004、TASK-005。REQ-003、REQ-004、REQ-005。在 `src-tauri/src/main.rs` 的 Request 约 66 行增两个变体，保留 deny_unknown_fields。workbench 约 262 行注入 Tauri WebviewWindow，仅对新动作核对 label；在 spawn_blocking 内分派，定位时先取引擎锁完成复核，释放锁后请求访达显示。设置入口无需引擎锁或扫描。执行 TEST-005。 | 否 | 未执行 |

**目录规则**

1. `inventory::recommendations` 已检查 projectConflict、cwdFromHeader、本机目录、Git 主仓和项目身份。仅在 artifacts 成功且根已进入 inspected_roots 后调用 inspect。遇到取消沿用 check 返回，不捕获为一般漏检。无需再次运行 `folder::dependency_dirs`。
2. 新增引擎编译特性 `spotlight-hints`，在 `crates/engine/Cargo.toml` 声明空特性，在 `src-tauri/Cargo.toml` 同名转发到 `custodian-engine/spotlight-hints`。TASK-003 同步完成这两处声明。使用 `cfg!(feature = "spotlight-hints")` 控制收集，默认关闭。恢复帮助不受开关影响。
3. 根需为用户家目录的严格后代，排除家目录下 Library、任一以点起头的路径分量、控制字符及双向文本控制字符。调用 `inventory::root_check`，检查根与 `root/node_modules` 的规范路径与原路径一致，均属本用户、同卷、目录、非链接。检查根的 `.git` 为同属同卷非链接目录，依赖目录不含 `.git`，遇到无法确认的元数据跳过。
4. 根下 `package.json`、`package-lock.json` 和 `node_modules/.package-lock.json` 必须是同属同卷、非空、非链接普通文件。仅作为 npm 布局证据，不读取正文，不证明可删除或当前存在索引。缺任一标记就跳过。不会因构建忙碌推断索引状态。使用 `Platform::directory_key` 的设备号和 inode 去重。
5. 再定位时检查非空 inventoryId 与 `self.project.inventory`、当前 `project_epoch()`、令牌及无清理预览，重跑 inspect 并匹配根和目录身份。未找到、换件、标记消失或身份冲突均返回失效。扫描未命中只略过该建议，其他结果不受影响。

### Implementation Phase 3

- **GOAL-003**: 依赖 GOAL-002。无需可清理文件即可从结果页定位目录，重启后仍能查看手动恢复步骤。TEST-006、TEST-007 通过。

| Task | Description | Completed | Date |
|---|---|---|---|
| TASK-007 | REQ-001 至 REQ-005。在 `src/workspace-model.ts` 的 Recommendations 约 114 行加入独立类型 SpotlightHint 与解析函数 spotlightHints。要求 token 前缀正确、绝对 root、path 为固定字面量、令牌和完整路径唯一，不合规时丢弃建议集合。在 `src/bridge.ts` 扩展 Request，在 `src/simple/api.ts` 增加 revealSpotlightDirectory 和 openSpotlightSettings，demo 拒绝调用。执行 TEST-006。 | 否 | 未执行 |
| TASK-008 | 依赖 TASK-007。REQ-002 至 REQ-005。新增 `src/simple/spotlight.tsx` 的 SpotlightHints、SpotlightHelp。在 `src/simple/app.tsx` 约 700 行 Kept 之前、groups 分支之外放建议，在约 796 行守护页范围选择之后放独立帮助。仅 native 且 snapshot.platform 为 macos 时挂载。使用 PRD 原文、details 和 button。用 rec.id 作组件 key，操作时禁重复点击，失效行只能重新扫描，外部打开失败时保留手动步骤。 | 否 | 未执行 |
| TASK-009 | 依赖 TASK-008。REQ-001、REQ-005。在 `src/simple/design.css` 复用现有 panel、hint、ghost 样式，路径允许选择和换行，保留键盘焦点与可滚动区域。于 `acceptance/macos/project_cleanup.py` 的 exercise 和 `acceptance/macos/simple_cleanup.js` 新增独立 spotlight 场景，按 TEST-007 回归。 | 否 | 未执行 |

### Implementation Phase 4

- **GOAL-004**: 依赖 GOAL-003。TEST-008、TEST-009 通过且前置证据完整才开启推荐。关闭建议仍能访问恢复说明。

| Task | Description | Completed | Date |
|---|---|---|---|
| TASK-010 | REQ-002、REQ-003、REQ-004、REQ-006。按 TEST-008 做专用账户真人测试，并在 `docs/features/spotlight-indexing/evidence.md` 追加匿名计数、系统版本和失败原因。 | 否 | 未执行 |
| TASK-011 | 依赖 TASK-010。REQ-005、REQ-006。在 `README.md` 补充边界、恢复路径和证据链接。按 TEST-009 测试开启和关闭两种构建。全部通过后仅在 `src-tauri/Cargo.toml` 的默认特性中加入 spotlight-hints，保留已有特性。记录发布构建、回退演练和未测范围，更新本计划任务状态。 | 否 | 未执行 |

## 3. Alternatives

- **ALT-001**: 直接调用 mdexclude 或私有函数可读写排除列表，但超出首版手动授权，且难以区分用户和应用添加的规则。
- **ALT-002**: 推荐整个项目父目录可覆盖未来创建的子目录，同时会失去源码搜索，故不采用。
- **ALT-003**: 根据保留原因文本或 `mdfind` 无结果判断目录状态，容易混淆未索引、无匹配与已排除。首版只展示元数据支持的建议。

## 4. Dependencies

- **DEP-001**: 依赖既有 `crates/engine/src/workspace.rs:450` 扫描失效机制、`project.rs:659` 主仓核验以及 `crates/platform/src/lib.rs:104` 的目录身份实现。
- **DEP-002**: 依赖已有 `crates/platform/src/mac_files.m:45` 的 NSWorkspace 桥与 macOS 系统设置应用。定位仅请求选中对象，界面不声称已显示成功。
- **DEP-003**: 实测需可交互 Mac、隔离用户、已预热的离线 npm 缓存、可见且允许索引的本机目录和可观察的进程 CPU 计时。只设置临时 HOME 不能隔离真实系统偏好。无条件时记为未测，维持关闭。

## 5. Files

- **FILE-001**: 新建 `experiments/spotlight-indexing/bench.py`、`experiments/spotlight-indexing/bench_test.py`、`docs/features/spotlight-indexing/evidence.md`。分别负责实验、计算校验、脱敏记录。
- **FILE-002**: 修改 `crates/engine/Cargo.toml`、`crates/engine/src/project.rs`，新建 `crates/engine/src/project/spotlight.rs`。包含发现、复核和模块内测试。
- **FILE-003**: 修改 `crates/platform/src/lib.rs`、`crates/platform/src/mac_files.rs`、`src-tauri/Cargo.toml`、`src-tauri/src/main.rs`。复用现有 Objective-C 源文件，不改构建桥。
- **FILE-004**: 修改 `src/workspace-model.ts`、`src/bridge.ts`、`src/simple/api.ts`、`src/simple/app.tsx`、`src/simple/design.css`，新建 `src/simple/spotlight.tsx`。
- **FILE-005**: 修改 `acceptance/model.test.cjs`、`acceptance/macos/project_cleanup.py`、`acceptance/macos/simple_cleanup.js`、`README.md`。计划和 PRD 原位维护。

## 6. Testing

TEST-001 的 7 项单测通过。TEST-002 的 5 对安装全部有效，配对节省中位数 23.42 CPU 秒，降幅中位数 91.7%，重建和恢复已核验。见[实验记录](evidence.md)和[逐轮数据](measurements.json)。本轮使用当前账户的隔离目录和临时工具，例外见下。TEST-003 至 TEST-009 未执行。

- **TEST-001**: `python3 -B experiments/spotlight-indexing/bench_test.py`。构造已知 CPU 计时序列，覆盖新进程、PID 重用、缺失读数、计时倒退、零基线、反向效果和阈值等号。用 5 对 A=30、B=24 验证通过，用 3 对下降和 2 对持平验证拒绝。确认报告不会泄露路径。
- **TEST-002**: 按下方协议执行 5 对同机安装，保存每轮观测、顺序、排除状态核对、重建观察和恢复结果。只有满足 SP-06 及 PRD 的性能门槛才通过。
- **TEST-003**: `cargo test --locked --manifest-path crates/engine/Cargo.toml --features spotlight-hints spotlight`。临时家目录内两个同名主仓，跨来源重复扫描得到两条准确路径。隐藏路径、根外、嵌套包、链接、缺标记、跨卷或异主元数据替身、仅索引、冲突、工作树均零命中。比对开关两侧清理条目及字节，忽略随机清单 ID。
- **TEST-004**: 同一引擎测试命令。覆盖正常复核、旧 epoch、清单错配、伪造 token、换件、取消、预览中和重启。断言失效不调用外部动作，提示令牌传入 preview_project 被拒绝，正常清理 ID 仍可用。
- **TEST-005**: `cargo test --locked --manifest-path crates/platform/Cargo.toml` 与 `cargo test --locked --manifest-path src-tauri/Cargo.toml --features spotlight-hints`。注入替身检查固定程序和参数、失败码、非主窗口及额外 path、url 字段拒绝。测试进程不拉起真实设置或访达。
- **TEST-006**: `node --test acceptance/model.test.cjs`。旧数据、重复 token、伪造相对路径、空列表和正常响应，确保 `Preferences` 的选中集合、可移量、分组和回执不因新字段改变。未启用及非 macOS 不显示建议。
- **TEST-007**: `python3 -B acceptance/macos/project_cleanup.py --simple --spotlight`。在 exercise 的既有 release 构建参数中仅对此模式追加 `--features spotlight-hints`。用可见隔离项目和合成来源测试有、无可清理项，切换工具、取消、复扫、错误、恢复帮助、键盘操作和 650×540 长路径。另用 `npm-lock-v3` 夹具验证隐藏安装索引按既有规则移走后，复扫不再推荐，帮助仍可访问，撤销文件不提示已恢复搜索。外部动作在测试驱动中拦截，独立比较目录身份、文件摘要及回执。不得打开真实设置。
- **TEST-008**: 在专用 Mac 账户用内测构建执行 5 人任务。每人独立完成识别、定位、添加、退出重开、找到说明和移除，记录是否需要提示。安排一条无关的既有规则核对，人工确认无误改、源码仍能搜索。至少 4 人全程成功，误改为零；另验证项目消失后仍能找到帮助。
- **TEST-009**: 开启时运行 `npm run verify:macos`、TEST-003 至 TEST-007；关闭时运行 `npm run verify` 并复测守护帮助。Windows 构建环境运行 `cargo check --locked --manifest-path src-tauri/Cargo.toml --target x86_64-pc-windows-msvc`，验证不显示新入口。记录跳过项。默认脚本的原生回归不会替代专项场景。

### 同机实验协议

2026-12-19 本轮例外：用户授权在当前登录账户新建专用项目，仅切换该测试项目的 node_modules 并恢复。系统设置窗口两次读取失败后，用户另行授权本轮临时工具使用 mdexclude 底层接口，逐次回读并核对无关条目，结束后恢复。该授权仅替代本轮实验的专用账户和人工切换步骤，不改变 SEC-001 对产品的约束。应用和仓库内采样器均不写系统设置。初次离线安装缺少 Vite，在计时前按锁文件从 npm 官方源补齐缓存，重新离线预热。测量期间只用离线模式。账户未隔离，全机背景活动可能影响小样本。

1. 在专用测试账户执行 `python3 -B experiments/spotlight-indexing/bench.py prepare`。只在新建的 `~/CustodianSpotlightLab` 中复制本仓库 package.json 和 package-lock.json，建立临时 Git 主仓和唯一命名的源码探针。记录清单 SHA-256、Node、npm、macOS、硬件与电源状态。使用固定缓存离线预装一次，若缓存不足则停止并记录。禁止拷贝本机真实依赖或在用户项目运行。
2. 固定工作负载 `npm ci --offline --ignore-scripts --no-audit --no-fund`。安装运行在实验项目，记录安装前后目录设备号与 inode、实际文件数与耗时。仅指标采集器启动安装，应用本身永不执行项目命令。A 不排除，B 只在搜索隐私中手动加入已存在的根级 node_modules。不能排除父目录。每轮人工核对设置，供电、缓存、版本、前台负载一致。
3. 执行 `python3 -B experiments/spotlight-indexing/bench.py run`，顺序 AB、BA、AB、BA、AB。每轮在依赖目录放入唯一文本探针，确认 A 能搜到、B 列表精确覆盖且搜不到，两组均能找到根下源码探针。等待后台平稳，连续 30 秒目标进程合计 ≤ 2 CPU 秒再开始。每次等待最多 10 分钟，超时记未确认。安装后先完成计时，再创建新探针复查。目录重建后排除丢失单列为功能失败，不剔除后重跑。人为干扰、采样异常、安装失败或对照状态不明整对作废，原始数据保留，最多按原顺序补两对。若 A 的依赖探针始终不可搜索，记录基线不支持此建议，停止实验。
4. sample 每 0.5 秒用系统进程快照读取名称、PID、启动时间及累计 CPU 秒；只保留三个目标进程族的汇总。对已有进程减起点读数，对窗口中新生进程从零累计，退出时保留最后读数。采样中断超过 2 秒、身份不清或计时倒退标记无效。记录短命进程漏计和全机噪声限制。安装前取起点，安装结束后 75 秒取终点。未观察到任何目标进程不得报告节省。
5. score 逐对计算 `d = A - B` 和 `r = d / A`，A 必须大于零。独立取 d、r 的中位数，至少 4 个 d 为正，且中位数分别 ≥ 5 秒、≥ 0.20。保存 A/B 全部值和无效原因。禁止把 5 轮当作 5 台设备。若样本太小，不得改用复制大目录的数据补足。
6. 另在同一沙盒测试把已排除目录改名移开后重装，不计入主对照。记录新旧目录的实际覆盖情况。最后手动移除仅为实验添加的条目，核对无关条目不变和探针恢复。中断也必须展示恢复清单。重建后需重设的行为写入帮助；恢复未确认须保留记录，暂不发布。

### 追溯表

| PRD | 任务 | 验证 |
|---|---|---|
| SP-01 | TASK-003、TASK-007、TASK-009 | TEST-003、TEST-006、TEST-007 |
| SP-02 | TASK-008、TASK-010 | TEST-007、TEST-008 |
| SP-03 | TASK-004、TASK-005、TASK-006、TASK-007、TASK-008、TASK-010 | TEST-004、TEST-005、TEST-007、TEST-008 |
| SP-04 | TASK-005、TASK-006、TASK-008、TASK-010 | TEST-005、TEST-008、TEST-009 |
| SP-05 | TASK-003、TASK-004、TASK-006、TASK-007、TASK-009、TASK-011 | TEST-003、TEST-004、TEST-005、TEST-006、TEST-007、TEST-009 |
| SP-06 | TASK-001、TASK-002、TASK-010、TASK-011 | TEST-001、TEST-002、TEST-008、TEST-009 |

## 7. Risks & Assumptions

- **RISK-001**: 依赖目录重建可能导致排除关系变化。主对照失败则暂停推荐。重建专项有差异时说明何时需要重新检查。
- **RISK-002**: 元数据检查与访达显示之间仍有换件窗口。仅请求定位，要求用户再次检查所选对象。任何定位失败不自动向上选择父目录。
- **RISK-003**: 单机结果与锁文件规模相关。Spotlight 采样只估计全机相关进程 CPU，无法精确归因单个应用。发布描述限定机器与任务，禁止承诺百分比。
- **ASSUMPTION-001**: 首版优先证据充分的 npm 布局，允许遗漏被删除的隐藏安装索引、嵌套包和其他管理器。目录标记不能证明用户希望排除它。
- **ASSUMPTION-002**: 推荐阈值、测试人数和首版覆盖范围为提案，未获用户逐项确认。系统设置路径在目标机器不可用时以手动步骤为准。

### 发布与回退

内测构建通过 `npm run tauri -- build --no-bundle --features spotlight-hints -- --locked` 显式启用。先在待发布工作区临时启用默认特性进行 TEST-009，完成后恢复关闭态做对照。通过全部条件后在默认构建中开启，沿用现有分发流程。出现误推荐、搜索范围扩大或结果不可复现时，从 Tauri 默认特性中移除 spotlight-hints 并重新打包，回归关闭态。恢复帮助继续可用。回退、卸载及清理撤销均不得修改用户设置，发布说明保留人工恢复步骤。

## 8. Related Specifications / Further Reading

- [本功能 PRD](prd.md)与[现有扫描核对流程](../scan-review/p0.md)、[工具分组与授权](../scan-review/tool-cache.md)。
- [Apple 搜索隐私](https://support.apple.com/zh-sg/guide/mac-help/mchl1bb43b84/mac)与[索引重建](https://support.apple.com/zh-cn/102321)说明。
- [mdexclude 测量条件](https://github.com/mattt/mdexclude#measurements)及[其私有 API 方案](https://github.com/mattt/mdexclude#how-it-works)仅作对照，无运行时依赖。
