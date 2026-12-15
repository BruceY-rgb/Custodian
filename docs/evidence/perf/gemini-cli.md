# Gemini CLI 适配器（第 1 个新增 Agent）

版本：Gemini CLI 0.37.0（Homebrew，本机；CLI。Antigravity/Gemini Desktop 未验证，不共享结论）。
布局（本机实测，只看键名与头部字段，未读对话）：`~/.gemini/tmp/<slug>/chats/session-<时间>-<id前8位>.json`；`<slug>/.project_root` 存项目绝对路径；记录头 `sessionId, projectHash(=sha256(项目路径) 已核对), startTime, lastUpdated` 先于 `messages`。

## 覆盖矩阵

| 能力 | 状态 | 信号来源 | 降级行为 |
|---|---|---|---|
| 发现 | 支持 | 记录头 + 文件名 + .project_root | 头部不可读/非缩进 JSON（如后续版本的 JSONL）→ 列入“未验证”，不猜 |
| 会话身份 | 支持 | sessionId（与文件名后缀、projectHash 交叉核对） | 哈希与 .project_root 不符 → 不归属项目 |
| 项目归属 | 支持 | .project_root + projectHash | 缺 .project_root → 保留会话，无项目 |
| 状态/活跃度 | 部分 | 文件修改时间 | 无“运行中”判定 |
| 资源（进程/内存） | **不支持** | — | Gemini 运行在 `node` 内；进程字段只读可执行名，不读参数，不能以 `node` 名当会话身份 |
| 归档/删除 | 不提供 | — | 明确拒绝 |
| UI | 工作台来源列表自动出现；菜单栏/简易界面范围写死，未接入；图标回退为文件夹 |

## 验证

- 回放（脱敏合成，`gemini::tests` 9 项）：启动（空消息）、运行（含秘密文本，断言输出不泄露）、并发同项目两会话、记录移除后消失、哈希冲突、损坏/JSONL、缺 .project_root、目录范围。
- 真机 smoke（本机 0.37.0）：发现 4 条真实会话。额外开销：扫描 1148 ms → 1167 ms（+≈20 ms，4 轮，在波动内），无新增全系统扫描。
- 真机“运行中会话”未测：本机无正在运行的 Gemini 会话。**标记：回放已验证，真机运行态待验。**
