---
name: verify-custodian
description: Run and audit Custodian macOS native resource-cleanup acceptance, including scope, preservation, Trash, restart, monitoring, performance and evidence gates. Use for Custodian milestone and release checks.
---

# Custodian 原生验收

在项目根运行。阅读 docs/product-spec.md、docs/features/project-storage-cleanup/spec.md 和 docs/m1-verification.md，核对本次范围与工作树。历史证据不得沿用为本次通过。

1. 记录系统、架构、构建模式、工具版本、输入集和源码指纹。运行 npm run build，以及 crates 下 engine、platform、scan、baseline 和 src-tauri 各 Cargo.toml 的 cargo test --locked。先读测试入口，需外部权限、真实账户或变更真实资源的用例单列。运行 node --test acceptance/model.test.cjs。
2. 先审阅 acceptance/macos/project_cleanup.py，再以 DEVELOPER_DIR=/Library/Developer/CommandLineTools /usr/bin/python3 -B acceptance/macos/project_cleanup.py 启动独立 Tauri 窗口。仅允许临时项目、新配置根、新 UUID 和本轮创建的文件。要求实际观察原路径、保留项哈希、恢复内容、回执和覆盖冲突。禁止清空废纸篓、使用私人会话、默认目录或全局 hooks。未验证身份的残留只报告，不补删。既有 session_detail.py 的原生历史处置仅在隔离边界复核后独立运行。
3. 复测同仓多会话、压缩、重复与损坏记录、共享引用、预览后替换与链接、重启、撤权和部分失败。进程检查以 UID、启动时间、PID、端点和对照进程验证，退出后复查 10 秒及 30 秒。无关同名进程和共同 cwd 不是独占证据。分别记录 CLI、Desktop、Claude 版本和宿主。监控未生效不得把没有通知解释为无风险。
4. 性能使用同机同发布模式、相同规模和指纹、交替至少五轮，记录中位数、范围、错误和测量边界。分别量冷启动、复扫、预览、取消、前后台 CPU、RSS、I/O、唤醒与长时增长。文件逻辑长度、已分配空间、卷净变化分别报告。不同卷、共享块或同期写入无法归因就标未知。
5. 对照任务书 E2E-01 至 18 和质量门逐项报告 PASS、FAIL、BLOCKED、NOT RUN、N/A，附命令、预期、实际、证据路径和复验条件。区分原生窗口、CLI、固定模型响应、模拟 IPC、单测和人类试用。只记录脱敏结果，不保存原始对话、凭据或私人路径。误删、误停、越权和证据不足均不得通过相关门。失败返回实施、影响分析、独立复核和原生重验，未经授权不发布。

6. 监测算法与新增 Agent（每轮复用）：运行 acceptance/macos/run_monitor_bench.sh LABEL BASE_REF 7，A/B 交替、含固定 Agent（0/1/4 个）与退出场景，原始结果写入 docs/evidence/perf/LABEL.json。验收门槛：中位墙钟改善超过前侧波动；分支证据 git_hash 与基线逐位相同；固定 Agent 命中数等于预期且无重复；退出 PID 不再出现；错误为 0。基线、口径与下一轮假设见 docs/evidence/perf/README.md；Agent 覆盖矩阵见同目录 gemini-cli.md。新增 Agent 用 crates/engine 的脱敏回放测试（`cargo test gemini`）加真机 smoke，只跑回放标“回放已验证，真机待验”。
