# Docker 本地空间回收调研 · 2026-12-19

建议 Custodian 先提供本机 Docker 占用分析。Docker 管理的对象没有通用的废纸篓撤销接口。要求所有动作可撤销时，Docker 对象只展示，不进入现有执行清单。本文仅记录调研和建议，未实现 Docker 清理。

## Mole CLI 已经覆盖什么

核对了 [Mole V1.77.0](https://github.com/tw93/Mole/tree/93c4541fecc7d2e0f1e4c590498de37b84ad42aa) 与调研时的 main。[早期讨论](https://github.com/tw93/Mole/issues/783)描述的是旧版本。现有实现如下。

| 步骤 | 行为与局限 |
| --- | --- |
| 范围 | [本地端点检查](https://github.com/tw93/Mole/blob/93c4541fecc7d2e0f1e4c590498de37b84ad42aa/lib/core/common.sh#L82-L104)要求 Unix socket。引擎不响应时跳过，不主动启动 Docker Desktop。预演显示策略，无法据此确定所有对象和字节数 |
| 统计 | [大文件报告](https://github.com/tw93/Mole/blob/93c4541fecc7d2e0f1e4c590498de37b84ad42aa/lib/clean/user.sh#L4375-L4427)读取 `docker system df`，无法取得有效数据时退回 Docker Desktop 目录占用。[统计修正](https://github.com/tw93/Mole/blob/93c4541fecc7d2e0f1e4c590498de37b84ad42aa/lib/clean/user.sh#L3815-L3848)会在估值与活跃数明显矛盾时展示数量 |
| 构建缓存 | [清理实现](https://github.com/tw93/Mole/blob/93c4541fecc7d2e0f1e4c590498de37b84ad42aa/lib/clean/dev.sh#L1972-L2054)将构建器固定到本地上下文同名实例，向 Docker 请求回收超过 168 小时未使用的构建缓存。无法确认上下文名称时跳过此步 |
| 镜像 | 同一函数单独调用默认的镜像清理，只覆盖 Docker 判定的悬空镜像。镜像没有七天门槛。不会批量处置已停止容器、卷、网络或全部闲置镜像 |
| 其他 | [单独处理](https://github.com/tw93/Mole/blob/93c4541fecc7d2e0f1e4c590498de37b84ad42aa/lib/clean/dev.sh#L2089-L2110)宿主机 `~/.docker/buildx/cache/*`。OrbStack 数据目录只提示占用。引擎构建缓存和宿主机目录不能互相替代 |

本次在本机使用已运行的 Docker Desktop 做只读交叉核对。默认构建器的 BuildKit 记录和引擎报告均为空，悬空镜像也为空，但存在没有容器引用的镜像。Mole 的动作范围比 Docker 汇总里的可回收范围窄。未执行 Mole 或 Docker 清理。

## 可借鉴的开源实现

- **[BuildKit](https://github.com/moby/buildkit/blob/master/cache/manager.go)** 先排除使用中的记录并应用筛选条件。需要按空间限额决定淘汰顺序时，会考虑最近使用时间和使用次数。[官方分级回收策略](https://docs.docker.com/build/cache/garbage-collection/)优先处理易重新生成的内容，再根据空间压力扩展范围。Custodian 可以借用优先级，实际引用判断交给构建器。
- **[Docker Sweep](https://github.com/marcel-breuer/docker-sweep)** 是原生 macOS 菜单栏工具。[手动路径](https://github.com/marcel-breuer/docker-sweep/blob/d78ed467333281d6ddc2091dd20b5c38b8aaf12b/Sources/DockerSweepCore/Infrastructure/DockerClient.swift#L42-L130)会重新获取候选并按对象操作。[批量路径](https://github.com/marcel-breuer/docker-sweep/blob/d78ed467333281d6ddc2091dd20b5c38b8aaf12b/Sources/DockerSweepCore/Domain/Policies.swift#L90-L118)使用类别级清理。适合参考预览、排除标签和过期复核。两条路径的选择语义不同，不能用类别级操作兑现逐项排除。
- **[Ahab](https://github.com/lance0/ahab)** 提供按类型浏览、逐项选择、预演及高风险提示。其卷默认受保护的交互适合参考。没有挂载的卷也可能包含唯一一份数据库。

## 建议的只读判定

1. **确认本机边界。** 首版仅支持可核实的本地 Docker Desktop。核对当前上下文、端点、引擎身份和构建器节点。Unix socket 也可能是转发代理，不能单独证明本地归属。遇到远程、混合节点、身份未知或引擎离线就停止对象查询，不切换上下文、不启动服务。
2. **把三种数字分开。** 宿主机显示虚拟磁盘实际分配块。引擎按类别展示占用和可回收估算。Custodian 另列满足筛选条件的候选及独占空间估计。虚拟磁盘包含引擎数据，两个层级不可相加，也不能直接删除或截断 `Docker.raw`。[Mac 磁盘说明](https://docs.docker.com/desktop/troubleshoot-and-support/faqs/macfaqs/) · [镜像共享层与独占层](https://docs.docker.com/reference/cli/docker/system/df/)
3. **建立引用关系。** 按引擎身份和完整对象 ID 去重。所有容器均参与镜像和卷引用判断，包括已退出容器。用 Compose 标签补充项目归属。缺少标签时标记归属未知。对只读汇总可用 `docker system df -v --format json`，精确字节优先采用兼容版本的 [Engine API](https://docs.docker.com/reference/api/engine/version/v1.51/)。不持久化完整命令、环境变量、标签或缓存描述。
4. **按类型定级。**
   - 构建缓存按已确认的本机构建器查询 [Buildx du](https://docs.docker.com/reference/cli/docker/buildx/du/)。优先展示可回收、非共享、最近使用时间可信且超过七天的记录。保留在用记录、缓存挂载和未知状态。共享记录单列，回收后可能仅减少元数据。
   - 镜像使用引擎的 [dangling 筛选](https://docs.docker.com/reference/cli/docker/image/prune/)再核对容器引用。没有标签也可能有摘要引用。无容器引用且带标签的镜像单独列出，提示可能是未推送的本地构建。项目归属、仓库存在或创建日期都不能证明可重新取得。
   - 已停止容器显示可写层、最后退出时间、挂载和所属项目。按照最后退出时间排序。[容器 prune 的 until](https://docs.docker.com/reference/cli/docker/container/prune/)依据创建时间，会误纳入刚退出的老容器。
   - [持久卷](https://docs.docker.com/engine/storage/volumes/)只展示大小、引用及归属。命名卷、匿名卷、绑定挂载和宿主机项目文件全部保留。网络不计入磁盘收益。
5. **保持现有撤销承诺。** 不把 Docker 对象伪装为文件路径。若以后允许不可撤销操作，需独立确认，执行前重新核对引擎、构建器、完整 ID、引用和排除项。对象变化就跳过。无法保证只处理所选集合时禁用执行。[Buildx prune 多筛选条件按 AND 组合](https://docs.docker.com/reference/cli/docker/buildx/prune/)，不能用多个 ID 条件表达全选集合。执行后重新查询对象和宿主机分配块，分别报告，禁止把预估值当成实际释放量。

建议用隔离引擎验证共享层、仅摘要引用、刚停止的旧容器、本地未推送镜像、仍含数据的无引用卷、远程构建器、预览后新增引用、用户排除后复扫等情形。真实开发环境只做只读对照。
