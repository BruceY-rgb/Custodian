import { type CSSProperties, useState } from 'react'
import { Glyph, SourceMark } from './glyph'
import {
  bytes,
  time,
  fixtureName,
  sourceBytes,
  incomplete,
  sessionIdentity,
  diskUsage,
  observedMemory,
  workspaceRows,
  branchLegend,
  branchState,
  ageBand,
  ageBands,
  type Workspace,
  type Scan,
  type SessionRow,
} from './workspace-model'
import type { Snapshot } from './bridge'

export function Brand() {
  return (
    <div className="brand" data-tauri-drag-region>
      <span className="brand-mark">
        <Glyph name="stack" />
      </span>
      Custodian
    </div>
  )
}
export function Welcome({
  ws,
  platform,
  busy,
  scan,
  skip,
  cancelRecommendations,
  chooseFolder,
  suggested = true,
}: {
  ws: Workspace
  platform: string
  busy: boolean
  scan: (scope: string[], recommendations: boolean) => void
  chooseFolder?: () => void
  suggested?: boolean
  cancelRecommendations?: () => void
  skip: () => void
}) {
  const sources = ws.sources.map((s) => s.name)
  const available = sources.filter((name) => name !== fixtureName)
  const [scope, select] = useState(
    ws.scans[0]?.scope.filter((name) => sources.includes(name)) ??
      (available.length && platform === 'macOS' ? available : [fixtureName]),
  )
  const [recommend, setRecommend] = useState(suggested)
  const live =
    platform === 'macOS' && scope.some((name) => name !== fixtureName)
  return (
    <main className="welcome">
      <div className="welcome-wrap">
        <header className="welcome-bar" data-tauri-drag-region>
          <Brand />
          <span className="welcome-env">
            <span className="envlabel">本机工作空间</span>
            <label>{platform}</label>
          </span>
        </header>
        <div className="welcome-grid">
          <section className="welcome-cover">
            <p className="hero-kicker">
              <Glyph name="scan" /> 本机工作空间 · 监控范围
            </p>
            <h1>
              看看哪些文件
              <br />
              <em>可以清理</em>。
            </h1>
            <p className="welcome-lead">
              读取所选工具的会话标题、关联项目和最近活动。
              {live && recommend && '扫描后先看建议，确认前不移动文件。'}
            </p>
          </section>
          <section className="welcome-form">
            <h2>本机发现的工具</h2>
            <div className="source-list">
              {ws.sources.map((s) => (
                <label className="source-option" key={s.name}>
                  <SourceMark name={s.name} />
                  <span className="source-details">
                    <strong>{s.name}</strong>
                    <small>{s.path}</small>
                  </span>
                  <input
                    aria-label={'监控 ' + s.name}
                    type="checkbox"
                    disabled={busy}
                    checked={scope.includes(s.name)}
                    onChange={(e) =>
                      select(
                        e.target.checked
                          ? [...scope, s.name]
                          : scope.filter((n) => n !== s.name),
                      )
                    }
                  />
                </label>
              ))}
            </div>
            {live && (
              <label className="rec-option">
                <input
                  data-testid="scan-recommendations"
                  type="checkbox"
                  disabled={busy}
                  checked={recommend}
                  onChange={(e) => setRecommend(e.target.checked)}
                />
                <span>
                  自动查找旧安装包和可再生成的缓存
                  <small>
                    检查关联项目中的安装包、配置、缓存、目录名称和副本登记。核对缓存时会在本机计算源文件指纹，不保存源码。
                  </small>
                </span>
              </label>
            )}
            <p className="welcome-help">
              <Glyph name="lock" />{' '}
              {scope.includes(fixtureName)
                ? '隔离样例会创建测试文件，单独体验，不计入真实项目建议。'
                : '程序与端口只作本机观察。仅在本窗口内复用检查范围。'}
            </p>
            {platform === 'macOS' && (
              <button
                type="button"
                data-testid="welcome-folder"
                className="softbtn rec-folder"
                disabled={busy}
                onClick={chooseFolder}
              >
                <Glyph name="folder" />
                自己选一个项目文件夹
              </button>
            )}
            <div className="welcome-actions">
              {busy && live && recommend ? (
                <button className="bare-action" onClick={cancelRecommendations}>
                  跳过项目检查
                </button>
              ) : (
                <button className="bare-action" disabled={busy} onClick={skip}>
                  稍后配置
                </button>
              )}
              <button
                className="blackbtn"
                disabled={busy || !scope.length}
                onClick={() => scan(scope, live && recommend)}
              >
                {busy ? '正在只读扫描…' : '开始只读扫描'}
              </button>
            </div>
          </section>
          <aside className="dock-preview">
            <div className="dock-head">
              <h2>监控范围预览</h2>
              <span className="dock-count">
                {scope.length} / {ws.sources.length}
              </span>
            </div>
            {ws.sources.map((s) => (
              <div className="dock-channel" key={s.name}>
                <span className={scope.includes(s.name) ? '' : 'off'}>
                  <i />
                  {s.name}
                </span>
                <small>{scope.includes(s.name) ? '纳入扫描' : '已排除'}</small>
              </div>
            ))}
          </aside>
        </div>
      </div>
    </main>
  )
}
type Action =
  | 'idle'
  | 'sessions'
  | 'reports'
  | 'files'
  | 'services'
  | 'receipts'
  | 'rules'
  | 'baseline'
  | 'scope'
export function Overview({
  scan: fullScan,
  snapshot,
  drill,
  go,
}: {
  scan?: Scan
  snapshot: Snapshot | null
  drill: (criterion: string, source?: string) => void
  go: (a: Action) => void
}) {
  const [scope, setScope] = useState('')
  const [measure, setMeasure] = useState<'disk' | 'mem'>('disk')
  const scan =
    scope && fullScan
      ? {
          ...fullScan,
          scope: fullScan.scope.filter((s) => s === scope),
          errors: fullScan.errors.filter((e) => e.source === scope),
          unverified: fullScan.unverified?.filter((e) => e.source === scope),
          rows: fullScan.rows.filter((r) => r.source === scope),
          fixture: scope === fixtureName ? fullScan.fixture : null,
        }
      : fullScan
  const complete = scan?.scope.filter((s) => !incomplete(scan, s)).length ?? 0
  const pending = scan?.unverified ?? []
  const candidates =
    scan?.fixture?.resources.filter(
      (r) => r.kind === 'cache' && r.selectable && r.present,
    ) ?? []
  const rows = workspaceRows(scan)
  const ranked = (scan?.scope ?? [])
    .map((source) => {
      const n =
        measure === 'mem'
          ? observedMemory(scan, [source])
          : sourceBytes(scan, source) == null
            ? null
            : rows
                .filter((r) => r.source === source)
                .reduce((sum, r) => sum + diskUsage(r), 0)
      return { source, n }
    })
    .sort((a, b) => (b.n ?? -1) - (a.n ?? -1))
  const idleDays = 30
  const idle = scan?.rows.filter(
    (r) => r.at !== null && (scan.at - r.at) / 86400000 >= idleDays,
  ).length
  let end = 0
  const branchGroups = Object.entries(branchLegend).map(
    ([key, [label, color]]) => {
      const count = rows.filter((r) => branchState(r) === key).length
      const start = end
      end += (count * 100) / Math.max(1, rows.length)
      return {
        label,
        color,
        count,
        segment: color + ' ' + start + '% ' + end + '%',
      }
    },
  )
  const ageRows = ageBands.map((label) => ({
    label,
    count: rows.filter((r) => ageBand(r, scan?.at ?? 0) === label).length,
  }))
  const total = candidates.reduce(
    (n, r) => n + Number(r.evidence.bytes ?? 0),
    0,
  )
  const memoryTotal = observedMemory(scan, scan?.scope ?? [])
  const metric = (
    cls: string,
    label: string,
    value: string,
    caption: string,
    action: Action,
  ) => (
    <button
      className={'card metric ' + cls}
      onClick={() =>
        action === 'files'
          ? drill('磁盘候选 · 缓存', scope)
          : action === 'services'
            ? drill('关联进程', scope)
            : action === 'idle'
              ? drill('已闲置', scope)
              : action === 'sessions'
                ? drill('', scope)
                : go(action)
      }
    >
      <span className="card-head">
        {label}
        <span className="go">
          <Glyph name="upRight" />
        </span>
      </span>
      <span className="metric-base">
        <span className="figure">{value}</span>
        <span className="caption">{caption}</span>
      </span>
    </button>
  )
  return (
    <>
      <div className="bento">
        <section className="card scan-hero">
          <p className="hero-kicker">
            <Glyph name="scan" /> 只读扫描结果 <time>{time(scan?.at)}</time>
          </p>
          <h1>
            {scan ? (
              <>
                {scan.historical ? '上次扫描，' : '本次扫描，'}
                <br />
                发现 <em>{scan.rows.length}</em> 个会话。
              </>
            ) : (
              '本地工作空间'
            )}
          </h1>
          <div className="scope-pills">
            <button aria-pressed={!scope} onClick={() => setScope('')}>
              全部
            </button>
            {fullScan?.scope.map((s) => (
              <button
                key={s}
                aria-pressed={s === scope}
                onClick={() => setScope(s)}
              >
                {s}
              </button>
            ))}
          </div>
          <button className="cover-series" onClick={() => go('reports')}>
            <span className="coverage-scale">
              <span>已完成扫描的来源</span>
              <b>{scan ? complete + ' / ' + scan.scope.length : '暂无样本'}</b>
            </span>
            <span className="progress">
              <i
                style={{
                  width: scan?.scope.length
                    ? (100 * complete) / scan.scope.length + '%'
                    : '0%',
                }}
              />
            </span>
          </button>
        </section>
        <section className="card stats">
          <div className="card-head">
            <h2>按 Agent 比较</h2>
            <button
              className="go"
              aria-label="查看扫描报告"
              onClick={() => go('reports')}
            >
              <Glyph name="upRight" />
            </button>
          </div>
          <div className="chart-switch">
            <button
              aria-pressed={measure === 'disk'}
              onClick={() => setMeasure('disk')}
            >
              磁盘占用
            </button>
            <button
              aria-pressed={measure === 'mem'}
              onClick={() => setMeasure('mem')}
            >
              进程内存
            </button>
          </div>
          <div className="agent-bars">
            {ranked.map(({ source, n }) => (
              <button
                className="chart-row"
                key={source}
                onClick={() =>
                  drill(measure === 'disk' ? '' : '关联进程', source)
                }
                disabled={n == null || !n}
              >
                <span>{source}</span>
                <span className="bar-track">
                  <i
                    className="bar-disk"
                    style={{
                      width:
                        (100 * (n ?? 0)) / Math.max(1, ranked[0]?.n ?? 0) + '%',
                    }}
                  />
                </span>
                <b>{n === null ? '未知' : bytes(n)}</b>
              </button>
            ))}
          </div>
          <p className="caption">
            {measure === 'disk'
              ? '各来源扫描到的文件占用'
              : '每个来源内按 PID 去重，共享进程可跨来源'}
          </p>
        </section>
        {metric(
          'disk card--lime',
          scan?.fixture ? '隔离样例缓存' : '关联项目',
          scan?.fixture
            ? bytes(total)
            : scan
              ? new Set(scan.rows.map((r) => r.projectKey).filter(Boolean))
                  .size + ' 个'
              : '待扫描',
          scan?.fixture
            ? '已核实可单独处理的缓存文件。'
            : '按目录身份去重，查看项目与会话。',
          scan?.fixture ? 'files' : 'sessions',
        )}
        <section className="card scan-coverage">
          <div className="card-head">
            <h2>会话扫描覆盖</h2>
          </div>
          <span className="scope-flag">
            {scan
              ? complete !== scan.scope.length
                ? '部分可读'
                : '扫描完成'
              : '尚未配置'}
          </span>
          <p>{scan ? scan.scope.join(' · ') : '选择要读取的本地来源。'}</p>
          <button className="softbtn" onClick={() => go('scope')}>
            调整监控范围
          </button>
          {pending.length > 0 && (
            <>
              <p>
                {pending[0].source} · {pending[0].reason}
              </p>
              <button className="softbtn" onClick={() => drill('', scope)}>
                查看 {pending.length} 项待核实记录
              </button>
            </>
          )}
          {scan?.errors.map((e, i) => (
            <p key={i} style={{ overflowWrap: 'anywhere' }}>
              {e.source} · {e.reason}
            </p>
          ))}
        </section>
        {metric(
          'idle',
          '已闲置的会话',
          idle === undefined ? '—' : String(idle),
          '30 天以上无活动。',
          'idle',
        )}
        {metric(
          'review',
          '逐项回执',
          String(snapshot?.receipts.length ?? 0),
          '查看执行结果。',
          'receipts',
        )}
        {metric(
          'memory card--black',
          '关联进程驻留内存',
          memoryTotal == null ? '暂无读数' : bytes(memoryTotal),
          scan?.processSample?.error || '按 PID 去重 · 查看关联会话',
          'services',
        )}
      </div>
      <div className="insight-grid">
        <section className="card plot">
          <h2>距上次活动</h2>
          <div className="age-plot">
            {ageRows.map((r) => (
              <button
                className="age-column"
                key={r.label}
                disabled={!r.count}
                aria-label={r.label + '，' + r.count + ' 个会话'}
                onClick={() => drill(r.label, scope)}
              >
                <span className="age-well">
                  <i
                    style={
                      {
                        '--height':
                          (84 * r.count) /
                            Math.max(1, ...ageRows.map((x) => x.count)) +
                          '%',
                      } as CSSProperties
                    }
                  >
                    <strong>{r.count}</strong>
                  </i>
                </span>
                <small>{r.label}</small>
              </button>
            ))}
          </div>
          <p className="plot-foot">按最近活动分组 · 单位为会话</p>
        </section>
        <section className="card plot">
          <h2>会话的分支状态</h2>
          <div className="branch-plot">
            <div
              className="branch-ring"
              style={
                {
                  '--sectors':
                    'conic-gradient(' +
                    (branchGroups
                      .filter((g) => g.count)
                      .map((g) => g.segment)
                      .join(',') || '#d2cfd7 0% 100%') +
                    ')',
                } as CSSProperties
              }
            >
              <span>
                <b>{rows.length}</b>项
              </span>
            </div>
            <div className="branch-keys">
              {branchGroups
                .filter((g) => g.count || g.label !== '基准分支')
                .map(({ label, count, color }) => (
                  <button
                    className="branch-key"
                    key={label}
                    disabled={!count}
                    onClick={() => drill(String(label), scope)}
                  >
                    <i style={{ background: color }} />
                    <span>{label}</span>
                    <b>{count}</b>
                  </button>
                ))}
            </div>
          </div>
          <p className="plot-foot">按会话计数 · 点击查看本地分支核验依据。</p>
        </section>
        <section className="card plot">
          <h2>{scan?.fixture ? '隔离样例缓存' : '记录存储格式'}</h2>
          {!scan?.fixture ? (
            <div className="file-keys">
              {['jsonl', 'jsonl.zst'].map((ext) => (
                <button key={ext} onClick={() => drill('', scope)}>
                  {ext === 'jsonl' ? '普通记录' : '压缩记录'}{' '}
                  <b>
                    {scan?.rows.filter((r) => r.storage === ext).length ?? 0} 条
                  </b>
                </button>
              ))}
              <p className="plot-foot">
                按会话主记录统计。只有索引时可单独检查项目。
              </p>
            </div>
          ) : total > 0 ? (
            <>
              <div className="files-total">
                <b>{bytes(total)}</b>
              </div>
              <div className="file-segments">
                <button
                  aria-label="查看缓存候选"
                  className="kind-cache"
                  style={{ flex: 1 }}
                  onClick={() => drill('磁盘候选 · 缓存', scope)}
                />
              </div>
              <div className="file-keys">
                <button onClick={() => drill('磁盘候选 · 缓存', scope)}>
                  <i className="kind-cache" />
                  缓存<b>{bytes(total)}</b>
                </button>
              </div>
              <p className="plot-foot">仅统计已核实的独占候选文件</p>
            </>
          ) : (
            <p className="plot-empty">暂无可单独处理的样例缓存。</p>
          )}
        </section>
      </div>
    </>
  )
}
export { Sessions } from './session-list'
export function Reports({
  scans,
  receipts,
  inspect,
}: {
  scans: Scan[]
  inspect: (row: SessionRow) => void
  receipts: React.ReactNode
}) {
  const [current, previous] = scans
  const currentMem = observedMemory(current, current?.scope ?? [])
  const sameRoots =
    previous &&
    current &&
    current.version === previous.version &&
    current.scope.length === previous.scope.length &&
    current.scope.every(
      (source) =>
        current.roots?.[source] &&
        current.roots[source] === previous.roots?.[source],
    )
  const priorMem = sameRoots ? observedMemory(previous, previous.scope) : null
  const ranked = (current?.scope ?? [])
    .map((source) => {
      const a = sourceBytes(previous, source),
        b = sourceBytes(current, source)
      return {
        source,
        reason:
          incomplete(current, source) || incomplete(previous, source)
            ? '扫描不完整，无法比较'
            : previous && current.version !== previous.version
              ? '扫描口径已更改'
              : '缺少同范围快照',
        a,
        b,
        delta:
          a !== null &&
          b !== null &&
          current.version === previous?.version &&
          current.roots?.[source] &&
          current.roots[source] === previous?.roots?.[source]
            ? b - a
            : null,
      }
    })
    .sort((a, b) => Math.abs(b.delta ?? 0) - Math.abs(a.delta ?? 0))
  const paired = ranked.filter((r) => r.delta !== null),
    leader = paired[0]
  const [choice, choose] = useState('')
  const active = ranked.find((r) => r.source === choice) || leader || ranked[0]
  const before = new Map(
    workspaceRows(previous)
      .filter((r) => r.source === active?.source)
      .map((r) => [sessionIdentity(r), r]),
  )
  const after = new Map(
    workspaceRows(current)
      .filter((r) => r.source === active?.source)
      .map((r) => [sessionIdentity(r), r]),
  )
  const contributions = Array.from(new Set([...before.keys(), ...after.keys()]))
    .map((key) => {
      const old = before.get(key),
        row = after.get(key)
      return {
        key,
        name: (row ?? old)!.name,
        row,
        delta: (row?.bytes ?? 0) - (old?.bytes ?? 0),
      }
    })
    .sort((a, b) => Math.abs(b.delta) - Math.abs(a.delta))
  return (
    <div className="diff-layout">
      <section className="card diff-hero">
        <div className="hero-kicker">
          <Glyph name="report" /> 扫描报告
        </div>
        <h1>占用变化。</h1>
        <div className="snapshot-pair">
          <span>
            <small>上次扫描</small>
            {time(previous?.at)}
          </span>
          <i />
          <span>
            <small>本次扫描</small>
            {time(current?.at)}
          </span>
        </div>
      </section>
      <button
        className="card lead-card lead-disk"
        disabled={!leader}
        onClick={() => leader && choose(leader.source)}
      >
        <span className="card-head">文件大小变化最大</span>
        <span className="lead-agent">{leader?.source ?? '等待配对快照'}</span>
        <strong>{leader ? bytes(leader.delta!) : '暂无可比值'}</strong>
      </button>
      <section className="card lead-card lead-mem">
        <span className="card-head">进程内存变化</span>
        <strong>
          {currentMem == null
            ? '暂无读数'
            : priorMem == null
              ? bytes(currentMem)
              : bytes(currentMem - priorMem)}
        </strong>
        <span className="lead-foot">
          {currentMem == null
            ? current?.processSample?.error || '暂无进程快照'
            : priorMem == null
              ? '本次驻留内存 · 等待同范围快照'
              : bytes(priorMem) + ' → ' + bytes(currentMem) + ' · 按 PID 去重'}
        </span>
      </section>
      <section className="card rank-pane">
        <div className="diff-head">
          <h2>来源变化排行</h2>
        </div>
        <div className="rank-list">
          {ranked.map((r) => (
            <button
              className="rank-row"
              key={r.source}
              onClick={() => choose(r.source)}
              aria-pressed={active?.source === r.source}
            >
              <span>{r.source}</span>
              <span>
                {r.delta === null
                  ? r.reason
                  : bytes(r.a!) + ' → ' + bytes(r.b!)}
              </span>
              <b>{r.delta === null ? '—' : bytes(r.delta)}</b>
            </button>
          ))}
        </div>
      </section>
      <section className="card drivers">
        <h2>会话贡献 · {active?.source || '待扫描'}</h2>
        {active?.delta == null ? (
          <p className="empty">
            {active?.reason ?? '等待同一目录的配对快照'}
            。请在同一范围内重新扫描。
          </p>
        ) : (
          contributions.map((r) => (
            <button
              key={r.key}
              className="settingline"
              disabled={!r.row}
              onClick={() => r.row && inspect(r.row)}
            >
              <span>{r.name}</span>
              <b>{bytes(r.delta)}</b>
            </button>
          ))
        )}
      </section>
      <section className="card compare-note receipt-journal">
        <h2>逐项回执</h2>
        {receipts}
      </section>
      <details className="card compare-note">
        <summary>比较范围与采样口径</summary>
        <p>
          每个来源独立比较最近两次均成功读取的文件总字节数。隔离目录包含固定保留文件。真实会话仅统计历史文件大小。
        </p>
        {current?.errors.map((e, i) => (
          <p key={i}>
            {e.source} · {e.reason}
          </p>
        ))}
      </details>
    </div>
  )
}
