# Mole CLI 复用验证 · macOS · 2026-12-17

**建议保留 Mole 作为只读对照，暂不加入应用运行依赖。** 预演能发现候选。按本轮安全边界，原有规则仍要独立判断对象，接入后新增可执行项为零。仅取交集还会漏掉一份可回收的 TypeScript 缓存。未改产品、未打包 Mole、未执行 Mole 删除命令。

[完整脱敏结果](mole-probe.json) · [预演和独立观察](../../../experiments/scan-review/mole_probe.py) · [原生执行探针](../../../crates/platform/examples/mole_probe.rs) · [解析测试](../../../experiments/scan-review/mole_probe_test.py)

## 同一批样本的结果

| 检查 | 观察 | 对接影响 |
| --- | --- | --- |
| 项目目录 | 两轮 `purge --dry-run` 都列出 14 个目录。包含混入笔记和 .env 的 target，也包含有手写笔记的 dist | 预演列出不等于同意移动。不能直接用整目录替代单文件 |
| 工具级缓存 | 两轮 `clean --dry-run` 都命中 4 个指定样本中的 3 个，分别为 Cursor Agent 日志、Chrome DevTools MCP 和 Playwright MCP 缓存。输出报告跳过 Codex | 三项都在项目清单之外。要支持其回收，需要针对这类用户目录单独定义范围、占用检查和恢复条件。没有验证空闲 Codex 的命中情况 |
| 现有引擎 | 4 个可操作对象，分别为 3 个有两次离线构建记录的 target 和 1 个 dist 内的 tsbuildinfo | 精确路径交集为前三项。Mole 不提供构建记录。拒绝把外部路径当成清单 ID。交集无法扩展本地授权 |
| 用户选择和变更 | 在交集中模拟选 2 项，保留 1 项。核对后向其中一个目录加笔记，执行结果为 1 项跳过、1 项移入系统废纸篓。重复提交返回同一组回执 ID | 原有预览及执行时的复核生效。新笔记、未选目录和其他对照未被移动 |
| 恢复 | 独立读取已关闭数据库的回执，检查原路径消失及废纸篓条目设备号、inode。重开引擎后放入同名目录，撤销被拒且占位文件未变。移开占位目录后恢复成功 | 最终逐项比对 227 个文件或目录的设备号和 inode，普通文件另比 SHA-256。计入预览后新增笔记，不含 Git 内部文件。没有清空废纸篓 |

本次使用 12 个既有合成项目、3 个新建的 Cargo 项目和 1 个含空格的 TypeScript 项目。旧样本名 held 在正式两轮中没有保持打开，不沿用此前实验标签或误选率。测试另放入 Codex 历史、Claude 记忆、浏览器 Cookie 和本地存储作保护对照。候选数只统计这些测试范围，不能据此推算真实用户可释放空间或节省的维护工时。

## 边界与可复验性

固定 [Mole V1.77.0](https://github.com/tw93/Mole/tree/93c4541fecc7d2e0f1e4c590498de37b84ad42aa)。[purge](https://github.com/tw93/Mole/blob/V1.77.0/bin/purge.sh#L320-L369) 解析非交互终端输出并核对汇总数。[clean](https://github.com/tw93/Mole/blob/V1.77.0/bin/clean.sh#L486-L545) 读取本轮生成的 clean-list.txt，只匹配已知样本。两者是文本输出。探针仅支持样本中的路径形状，未证明通用文件名或跨版本兼容。未把 shell 输出转成命令。测试通过 Custodian 本次扫描返回的 ID 调用 preview_project、execute_project 和 restore_project。

首轮调查发现，单改 HOME 仍可在预演中看到应用和系统临时目录。正式探针使用临时 HOME、Git 配置、会话和数据库，用 sandbox-exec 禁止 Mole 联网、调用 sudo、读取用户目录等位置的数据及向样本外写文件。允许读取检查占用所需的系统元数据。MOLE_TEST_NO_AUTH 禁用认证，未开启跳过扫描的 MOLE_TEST_MODE。无参数 mktemp 在子沙箱中忽略 TMPDIR，测试包装脚本只为该调用补入临时路径模板。未修改上游源码。

调试时，禁止卷元数据读取使 lsof 报警，另一次保持打开的样本使预演返回不完整，均未采纳这些候选。首次独立读取回执时 SQLite 只读打开 WAL 失败，该轮不计通过。现等待引擎关闭连接并确认无待写 WAL 后以不可变只读方式检查，失败也请求撤销。最终完整复跑通过。

## 复跑

在 macOS 项目根执行，需要已安装的项目依赖、Rust 工具链、Command Line Tools、可用的系统废纸篓和进程检查权限。仅需克隆时联网。脚本核对固定提交和干净工作树。启动中的工具可能影响预演结果。

```sh
export DEVELOPER_DIR=/Library/Developer/CommandLineTools
lab=$(mktemp -d /private/tmp/custodian-mole.XXXXXX)
git clone --depth 1 --branch V1.77.0 https://github.com/tw93/Mole.git "$lab/upstream"
cargo build --offline --locked --release --manifest-path crates/platform/Cargo.toml --example mole_probe
/usr/bin/python3 -B experiments/scan-review/mole_probe_test.py
/usr/bin/python3 -B experiments/scan-review/mole_probe.py "$lab/upstream"
```

基线为 Custodian 100db131965d294e6655a38b478fdabe819bd6de，macOS 27.2.1 arm64，Cargo 1.92.0，Node 26.13.1，Python 3.9.6。原生探针为 release 构建。两轮交替只检查集合一致性，未做性能对比。

- PASS · 解析测试 3 组，覆盖不完整输出、计数异常、路径越界、链接及重复行。
- PASS · npm run build、node --test acceptance/model.test.cjs（24 项）。五个 Cargo 清单分别运行 cargo test --offline --locked。engine 72、platform 25、baseline 1 项通过，另有 6 项忽略。scan 和 src-tauri 本次各 0 项。首次受宿主沙箱限制的 engine 和 platform 检查失败，解除该限制后重跑通过。
- PASS · /usr/bin/python3 -B acceptance/macos/project_cleanup.py --simple --build-only，原生窗口的移动、重启恢复和变更跳过均通过。此项单独验证现有 UI，Mole 对接仅在实验探针中运行。
- 未验证 · Windows、真实用户数据、Mole 实际删除、全量发布验收、跨版本兼容和长期维护成本。
