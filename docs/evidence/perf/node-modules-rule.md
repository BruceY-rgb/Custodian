# node_modules 推荐规则（依赖目录）

只在能证明「重装得到同样内容」时才推荐，否则保留并写明原因。移动仍走废纸篓，预览/执行前由 `folder::verify` 用同一规则复检。

## 必须同时满足
1. 真实目录 `node_modules`，同盘同属主，路径无链接；同级 `package.json` 为普通文件。
2. 同目录有 `package-lock.json`/`npm-shrinkwrap.json`，且已提交 Git（pnpm/yarn/bun 暂只识别并保留，原因写明）。
3. 被 Git 忽略，内部无已跟踪文件、无内嵌 `.git`、无特殊文件、无 iCloud 未下载占位。
4. 安装内容 == 锁文件：`.package-lock.json` 每个包的 version/integrity 与已提交锁文件一致；顶层每个条目（含 `@scope/*`）都在记录里；点目录仅限白名单；`resolved` 只能是公共源（npmjs/npmmirror/yarnpkg），git/file/私有源保留；package.json 依赖与锁文件根一致；`packageManager` 非 npm 则保留。
5. 符号链接必须解析到项目内（`npm link` 指向外部即保留），且从不跟随。
6. 安装之后无人改过：任一包文件 ctime 晚于 `.package-lock.json` 即视为手改（ctime 无法用 touch 回拨）。
7. 无进程占用：lsof 打开文件、监听端口、Node 工具 cwd，以及命令行参数含项目路径的 Node/工具进程（IDE、pm2 从外部启动）。
8. 闲置 ≥ 7 天：取树内最大 mtime、ctime、目录 mtime、锁文件 mtime、项目会话活动的最大值。

来源：Opus 对抗审查（8 条规则、5 个问题）→ 采纳 R 项（锁文件一致、ctime、argv、公共源、手改检测、iCloud 占位），D 项（`.prisma` 白名单已加；Time Machine 本地快照与「清空废纸篓才释放」属提示）。未采纳/未做：pnpm 与嵌套 workspace 的锁文件核验（保守保留）、移动前再次 lsof（沿用现有执行前复检）。

## 测试（crates/engine，folder::tests，10 个）
应被推荐；`--no-save` 多余包 / 版本不同 / 私有源 / package.json 不同步 / 声明其他包管理器 / 手放文件 / 手放 scope 目录均保留；回拨日期的手改保留；`npm link` 与 `../..` 越界保留、项目内 workspace 链接放行；Git 忽略/锁文件未提交/yarn/缺安装记录/pnpm 保留；刚安装、近期会话、node 工具、监听服务、打开文件、外部启动的 argv 均保留；搜索只找 depth≤3 的非隐藏、非依赖内部、非外部仓库的目录；`verify` 走依赖规则。

## 真实项目干跑（13 个项目，只列出不删除）
推荐 5 项（共 2.0 GiB）：jovial-driscoll 1340 MiB、learn-claude-code/web 414 MiB、control-integration 294 MiB、al-folio-blog 25 MiB、affectionate-rubin 0 MiB。逐项旁证：Git 忽略✓、未跟踪✓、锁文件已提交✓、`npm ci --dry-run` 退出 0 ✓。
保留 24 项，原因：近期使用 4（<7 天）、安装后被改 4、含非安装文件 2、无安装记录 1、缺 package.json 2、无锁文件 1、非同目录锁文件 2、有开发服务/Node 工具 2、其余同类。
（nexiq3 的 `registry.npmmirror.com` 镜像按公共源放行，`npm ci` 会校验 integrity。）

## 代价（如实）
`recs_probe` 推荐扫描：基线 2.3 s → 加规则后 24–27 s → 提前退出（遇到近期 ctime/手改即停）后 7.7 s。多出的时间是对 node_modules（单个约 8 万个条目）逐项 lstat，属用户触发的扫描，不在 5 s 轮询、守护进程或进程采样路径上。
