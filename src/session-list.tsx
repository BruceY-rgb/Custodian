import { useRef, useState } from 'react'
import { Glyph, SourceMark } from './glyph'
import {
  workspaceRows,
  diskUsage,
  memory,
  branchState,
  branchLegend,
  matchesDrill,
  bytes,
  days,
  project,
  projectIdentity,
  sessionIdentity,
  type ProcessReading,
  type Scan,
  type SessionRow,
  memoryOf,
} from './workspace-model'

const orderings = {
  disk: '磁盘占用 ↓',
  mem: '进程占用 ↓',
  age: '闲置最久 ↓',
} as const
type Order = keyof typeof orderings
function SortMenu({
  value,
  change,
}: {
  value: Order
  change: (v: Order) => void
}) {
  const [open, setOpen] = useState(false)
  const trigger = useRef<HTMLButtonElement>(null)
  return (
    <div
      className="sort-menu"
      onBlur={(e) => {
        if (!e.currentTarget.contains(e.relatedTarget)) setOpen(false)
      }}
      onKeyDown={(e) => {
        if (e.key === 'Escape') {
          setOpen(false)
          trigger.current?.focus()
        }
      }}
    >
      <button
        ref={trigger}
        className="sort"
        aria-label={'排序方式 · ' + orderings[value]}
        aria-expanded={open}
        onClick={() => setOpen(!open)}
      >
        {orderings[value]} ▾
      </button>
      {open && (
        <div className="sort-options">
          {(Object.keys(orderings) as Order[]).map((k) => (
            <button
              key={k}
              aria-pressed={k === value}
              onClick={() => {
                change(k)
                setOpen(false)
                trigger.current?.focus()
              }}
            >
              {orderings[k]}
            </button>
          ))}
        </div>
      )}
    </div>
  )
}
export function Sessions({
  onProject,
  scan,
  inspect,
  sourceFilter,
  setSource,
  criterion,
  setCriterion,
}: {
  onProject?: (root: string) => void
  scan?: Scan
  inspect: (r: SessionRow, anchor: HTMLElement) => void
  sourceFilter: string
  setSource: (v: string) => void
  criterion: string
  setCriterion: (v: string) => void
}) {
  const [query, search] = useState(''),
    [order, sort] = useState<Order>('disk'),
    [grouped, group] = useState(true)
  const at = scan?.at ?? 0
  const [limit, setLimit] = useState(20)
  const pending = (scan?.unverified ?? []).filter(
    (r) => !sourceFilter || r.source === sourceFilter,
  )
  const rows = workspaceRows(scan)
  const found = rows.filter(
    (r) =>
      (!sourceFilter || r.source === sourceFilter) &&
      matchesDrill(r, criterion, at) &&
      [r.name, r.source, r.cwd, project(r), r.branch]
        .join(' ')
        .toLowerCase()
        .includes(query.trim().toLowerCase()),
  )
  const metric = (r: SessionRow) =>
    order === 'age'
      ? days(r, at)
      : order === 'disk'
        ? diskUsage(r)
        : memory(r).value
  found.sort(
    (a, b) =>
      (metric(b) ?? -1) - (metric(a) ?? -1) ||
      (b.at ?? 0) - (a.at ?? 0) ||
      a.name.localeCompare(b.name),
  )
  const groups = new Map<string, SessionRow[]>()
  for (const r of found) {
    const key = projectIdentity(r)
    const list = groups.get(key)
    if (list) list.push(r)
    else groups.set(key, [r])
  }
  const groupSummary = (list: SessionRow[]) => {
    const processes = new Map<number, ProcessReading>()
    for (const row of list) {
      const groups = row.processes?.groups
      if (!groups) continue
      for (const p of [...groups['打开记录'], ...groups['项目目录']])
        processes.set(p.pid, p)
    }
    const rss = Array.from(processes.values()).reduce(
      (n, p) => n + memoryOf(p),
      0,
    )
    return (
      <span className="project-size">
        记录 {bytes(list.reduce((sum, r) => sum + diskUsage(r), 0))}
        {processes.size > 0 && (
          <>
            {' '}
            · {processes.size} 个关联进程 · {bytes(rss)}
          </>
        )}
      </span>
    )
  }
  const row = (r: SessionRow) => {
    const age = days(r, at)
    const mem = memory(r)
    return (
      <button
        className="session gridrow"
        key={sessionIdentity(r)}
        onClick={(e) => inspect(r, e.currentTarget)}
      >
        <span className="rowname">
          <SourceMark name={r.source} small />
          <span className="rowtext">
            <strong>{r.name}</strong>
            <small>
              {r.source}
              {r.archived ? ' · 已归档' : ''}
              {r.storage === 'jsonl.zst' ? ' · 压缩记录' : ''}
              {r.duplicateCount
                ? ' · ' + r.duplicateCount + ' 份副本'
                : ''} · {project(r)}
            </small>
          </span>
        </span>
        <span
          className="numchip disk"
          title={
            r.allocatedBytes != null
              ? `已分配磁盘空间 · 文件大小 ${bytes(r.bytes)}`
              : `文件大小 ${bytes(r.bytes)}`
          }
        >
          <Glyph name="disk" />
          {bytes(diskUsage(r))}
        </span>
        <span className="numchip mem" title={mem.label}>
          <Glyph name="chip" />
          {mem.value == null ? (
            mem.label
          ) : (
            <>
              {bytes(mem.value)} <small>{mem.label}</small>
            </>
          )}
        </span>
        <span className="age">
          {age === null ? '未知' : age === 0 ? '今天' : age + ' 天前'}
        </span>
        <span className="state statuscell">
          <i className="status-dot" />
          {r.fixtureSource
            ? '隔离样例'
            : age === null
              ? '待核对'
              : age >= 30
                ? '已闲置'
                : '近期活跃'}
        </span>
        <span
          className={'git-indicator git-' + branchState(r)}
          title={
            [r.branch, r.git?.target].filter(Boolean).join(' → ') ||
            '无分支核验记录'
          }
        >
          {r.branch && <Glyph name="branch" />}
          <span className="git-label">
            {r.fixtureSource
              ? '—'
              : branchState(r) === 'unknown'
                ? r.branch || '未记录'
                : branchLegend[branchState(r)][0]}
          </span>
        </span>
        <span className="chev">›</span>
      </button>
    )
  }
  return (
    <section className="workspace" id="sessions">
      <div className="sectiontitle">
        <h1>
          会话清单 <small>{found.length}</small>
        </h1>
        <button
          className={'groupbtn ' + (grouped ? 'on' : '')}
          aria-pressed={grouped}
          onClick={() => group(!grouped)}
        >
          <Glyph name="folder" /> 按项目
        </button>
      </div>
      {criterion && (
        <div className="scope-caption">
          {criterion} <button onClick={() => setCriterion('')}>清除条件</button>
        </div>
      )}
      {pending.length > 0 && (
        <details style={{ overflowWrap: 'anywhere', marginBottom: '0.75rem' }}>
          <summary>当前来源有 {pending.length} 项待核实 · 查看原因</summary>
          {pending.slice(0, limit).map((item, index) => (
            <p className="caption" key={index}>
              {item.source} · {item.reason}
              <br />
              {item.path}
            </p>
          ))}
          {pending.length > limit && (
            <button className="softbtn" onClick={() => setLimit(limit + 20)}>
              查看更多
            </button>
          )}
        </details>
      )}
      <div className="controls">
        <div className="seg">
          {['', ...(scan?.scope ?? [])].map((s) => (
            <button
              key={s}
              aria-pressed={s === sourceFilter}
              className={s === sourceFilter ? 'on' : ''}
              onClick={() => setSource(s)}
            >
              {s || '全部'}
            </button>
          ))}
        </div>
        <div className="hstack">
          <label className="searchbox">
            <Glyph name="search" />
            <input
              aria-label="搜索会话或项目"
              placeholder="搜索会话或项目"
              value={query}
              onChange={(e) => search(e.target.value)}
            />
          </label>
          <SortMenu value={order} change={sort} />
        </div>
      </div>
      <div className="gridrow colhead">
        <span>会话 / 项目</span>
        <span>磁盘占用</span>
        <span>关联进程内存</span>
        <span className="age">最近活动</span>
        <span className="statuscell">记录活跃度</span>
        <span className="git-heading">分支</span>
        <span className="chev" />
      </div>
      {grouped
        ? Array.from(groups, ([key, list]) => (
            <details key={key} open>
              <summary className="grouphead">
                <Glyph name="folder" /> {project(list[0])} · {list.length}
                {groupSummary(list)}
                {onProject && list[0].projectPath && (
                  <button
                    type="button"
                    className="softbtn"
                    onClick={(e) => {
                      e.preventDefault()
                      onProject(list[0].projectPath!)
                    }}
                  >
                    检查产物
                  </button>
                )}
                <small className="project-path">
                  {list[0].projectPath || list[0].cwd}
                </small>
              </summary>
              {list.map(row)}
            </details>
          ))
        : found.map(row)}
      {!found.length && <p className="empty">当前范围没有匹配的会话。</p>}
      <div className="listfoot">
        <span>磁盘按扫描文件统计 · 共享进程可见于多个会话</span>
        <span>记录闲置阈值 30 天</span>
      </div>
    </section>
  )
}
