import {
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type ReactNode,
} from 'react'
import { createRoot } from 'react-dom/client'
import { chooseProject, command, native, type Snapshot } from './bridge'
import { Glyph, SourceMark } from './glyph'
import { Operations, type Section } from './operations'
import { SessionDetail } from './session-detail'
import { Brand, Overview, Reports, Sessions, Welcome } from './workspace-pages'
import {
  bytes,
  diskUsage,
  memory,
  project,
  time,
  type Workspace,
  type SessionRow,
} from './workspace-model'
import 'virtual:custodian-prototype.css'
import './workbench.css'
import './desktop.css'
import { ProjectWatch } from './project-watch'
import { CleanupSuggestions, emptyExclusions } from './recommendations'
import { ProjectCleanup } from './project-cleanup'

const pages = {
  overview: '工作台',
  projects: '项目清理',
  sessions: '会话清单',
  reports: '扫描报告',
  settings: '监控设置',
} as const
type Page = keyof typeof pages
const icons = {
  overview: 'overview',
  projects: 'folder',
  sessions: 'stack',
  reports: 'report',
  settings: 'settings',
} as const
const titles = {
  files: '文件与保留项',
  services: '运行服务',
  receipts: '逐项回执',
  rules: '后台规则',
  baseline: '资源开销',
} as const
type Panel = { section: Section; source?: string } | { row: SessionRow }

function ContextRow({
  row,
  anchor,
  close,
}: {
  row: SessionRow
  anchor: HTMLElement
  close: () => void
}) {
  const ref = useRef<HTMLButtonElement>(null)
  useLayoutEffect(() => {
    const el = ref.current!
    const panel = el.parentElement!.querySelector('.panel')!
    function position() {
      const bounds = anchor.getBoundingClientRect()
      const edge = panel.getBoundingClientRect().left
      const left = Math.max(12, Math.min(bounds.left, edge - 235))
      const width = edge - left - 14
      el.hidden = !anchor.isConnected || innerWidth <= 760 || width < 180
      el.style.left = left + 'px'
      el.style.width = width + 'px'
      el.style.top = Math.min(innerHeight - 82, Math.max(68, bounds.top)) + 'px'
    }
    const observer = new ResizeObserver(position)
    observer.observe(panel)
    window.addEventListener('resize', position)
    position()
    return () => {
      observer.disconnect()
      window.removeEventListener('resize', position)
    }
  }, [anchor])
  const mem = memory(row)
  return (
    <button
      ref={ref}
      className="context-row"
      aria-label="返回所选会话"
      tabIndex={-1}
      onClick={close}
    >
      <span className="rowname">
        <SourceMark name={row.source} small />
        <span className="rowtext">
          <strong>{row.name}</strong>
          <small>
            {row.source} · {project(row)}
          </small>
        </span>
      </span>
      <span className="ctxnumbers">
        <span className="numchip disk">
          <Glyph name="disk" />
          {bytes(diskUsage(row))}
        </span>
        {mem.value != null && (
          <span className="numchip mem">
            <Glyph name="chip" />
            {bytes(mem.value)}
          </span>
        )}
      </span>
      <span aria-hidden="true">›</span>
    </button>
  )
}

function Sheet({
  title,
  context,
  close,
  children,
}: {
  context?: ReactNode
  title?: string
  close: () => void
  children: ReactNode
}) {
  const ref = useRef<HTMLDialogElement>(null)
  useEffect(() => {
    const el = ref.current!
    el.showModal()
    return () => el.close()
  }, [])
  return (
    <dialog
      ref={ref}
      id="inspector"
      aria-labelledby="sheet-title"
      onCancel={close}
      onClick={(e) => {
        if (e.target === e.currentTarget) close()
      }}
    >
      {context}
      <section className="panel">
        {title ? (
          <>
            <header className="sheethead">
              <div className="card-head">
                <h2 id="sheet-title">{title}</h2>
                <button
                  className="iconbtn"
                  aria-label="关闭详情"
                  onClick={close}
                >
                  ×
                </button>
              </div>
            </header>
            <div className="sheetbody">{children}</div>
          </>
        ) : (
          children
        )}
      </section>
    </dialog>
  )
}
function App() {
  const [ws, setWs] = useState<Workspace | null>(null),
    [snapshot, setSnapshot] = useState<Snapshot | null>(null)
  const [welcome, setWelcome] = useState(true),
    [page, setPage] = useState<Page>('overview'),
    [panel, setPanel] = useState<Panel | null>(null)
  const [filter, setFilter] = useState(''),
    [busy, setBusy] = useState(false),
    [error, setError] = useState('')
  const [expanded, setExpanded] = useState(true)
  const [drill, setDrill] = useState('')
  const [navigation, setNavigation] = useState(0)
  const [projectRoot, setProjectRoot] = useState('')
  const anchor = useRef<HTMLElement | null>(null)
  const lock = useRef(false)
  const scanId = useRef('')
  const [exclusions, setExclusions] = useState(emptyExclusions)
  const [automatic, setAutomatic] = useState<boolean>()
  function invalidate() {
    setWs((prev) =>
      prev
        ? {
            ...prev,
            recommendations: undefined,
            recommendationError: undefined,
          }
        : prev,
    )
  }
  async function cancelRecommendations() {
    try {
      await command({ action: 'cancel_inventory', scanId: scanId.current })
    } catch (e) {
      setError(String(e))
    }
  }
  async function load() {
    if (!native) {
      setError('请在 Custodian 桌面应用中打开工作台。')
      return
    }
    try {
      const [w, s] = await Promise.all([
        command<Workspace>({ action: 'workspace' }),
        command<Snapshot>({ action: 'snapshot' }),
      ])
      setWs({
        ...w,
        scans: w.scans.map((scan) => ({ ...scan, historical: true })),
      })
      setSnapshot(s)
      setWelcome(!w.scans.length)
      setError('')
    } catch (e) {
      setError(String(e))
    }
  }
  useEffect(() => {
    void load()
  }, [])
  async function scan(scope: string[], recommendations = automatic ?? false) {
    if (lock.current) return
    lock.current = true
    setBusy(true)
    setError('')
    try {
      invalidate()
      scanId.current = crypto.randomUUID()
      const w = await command<Workspace>({
        action: 'scan_workspace',
        scope,
        scanId: scanId.current,
        recommendations,
      })
      const scopeKey = (s: Workspace['scans'][number] | undefined) =>
        JSON.stringify(s?.scope.map((name) => [name, s.roots?.[name]]))
      if (scopeKey(ws?.scans[0]) !== scopeKey(w.scans[0]))
        setExclusions(emptyExclusions())
      setAutomatic(recommendations)
      setWs(w)
      setSnapshot(await command<Snapshot>({ action: 'snapshot' }))
      setWelcome(false)
    } catch (e) {
      setError(String(e))
    } finally {
      lock.current = false
      setBusy(false)
    }
  }
  useEffect(() => {
    if (!native || welcome) return
    let active = true
    const timer = window.setInterval(() => {
      if (!document.hidden && !lock.current)
        void command<Snapshot>({ action: 'snapshot' })
          .then((s) => {
            if (active) setSnapshot(s)
          })
          .catch((e) => {
            if (active) setError(String(e))
          })
    }, 5000)
    return () => {
      active = false
      clearInterval(timer)
    }
  }, [welcome])
  const current = ws?.scans[0]
  const platform =
    snapshot?.platform === 'macos' ? 'macOS' : (snapshot?.platform ?? '')
  function navigate(p: Page, source = '', criterion = '') {
    setNavigation((n) => n + 1)
    if (p === 'projects') setProjectRoot('')
    setPage(p)
    setPanel(null)
    setFilter(source)
    setDrill(criterion)
  }
  function go(a: Section | 'sessions' | 'reports' | 'scope' | 'idle') {
    if (a === 'idle') navigate('sessions', '', '已闲置')
    else if (a === 'scope') setWelcome(true)
    else if (a === 'sessions' || a === 'reports') navigate(a)
    else if (a === 'receipts') navigate('reports')
    else setPanel({ section: a })
  }
  function afterAction() {
    navigate('reports')
    if (current) void scan(current.scope)
  }
  const rail = (p: Page) => (
    <button
      key={p}
      className="rail-button"
      aria-label={pages[p]}
      data-tip={pages[p]}
      aria-current={
        page === p && !(p === 'sessions' && filter) ? 'page' : undefined
      }
      onClick={() => navigate(p)}
    >
      <Glyph name={icons[p]} />
    </button>
  )
  function inspect(row: SessionRow, element?: HTMLElement) {
    anchor.current = element ?? null
    setPanel({ row })
  }
  return (
    <>
      {error && (
        <div className="workspace-error" role="alert">
          {error}{' '}
          <button
            className="softbtn"
            onClick={() => (ws ? setError('') : void load())}
          >
            {ws ? '关闭' : '重试连接'}
          </button>
        </div>
      )}
      {!ws ? (
        <main className="welcome">
          <div className="welcome-bar">
            <Brand />
          </div>
          <p>{error ? '工作台尚未连接' : '正在读取本机工作空间…'}</p>
        </main>
      ) : welcome ? (
        <Welcome
          ws={ws}
          busy={busy}
          platform={platform}
          chooseFolder={async () => {
            try {
              const folder = await chooseProject()
              if (folder) {
                navigate('projects')
                setProjectRoot(folder)
                setWelcome(false)
              }
            } catch (e) {
              setError(String(e))
            }
          }}
          suggested={automatic}
          cancelRecommendations={cancelRecommendations}
          scan={(scope, auto) => {
            navigate('overview')
            void scan(scope, auto)
          }}
          skip={() => setWelcome(false)}
        />
      ) : (
        <div className="shell">
          <aside className="rail">
            <nav>
              {rail('overview')}
              {rail('projects')}
              {rail('sessions')}
              {rail('reports')}
              <div className="navgroup">
                <button
                  className="rail-button"
                  aria-label="Agent 管理"
                  data-tip="Agent 管理"
                  aria-expanded={expanded}
                  aria-controls="agent-list"
                  onClick={() => setExpanded(!expanded)}
                >
                  <Glyph name="agent" />
                </button>
                <div id="agent-list" className="agents" hidden={!expanded}>
                  {current?.scope.map((s) => (
                    <button
                      key={s}
                      className="rail-button"
                      aria-current={
                        page === 'sessions' && filter === s ? 'page' : undefined
                      }
                      aria-label={'筛选 ' + s}
                      data-tip={s}
                      onClick={() => navigate('sessions', s)}
                    >
                      <SourceMark name={s} small />
                    </button>
                  ))}
                </div>
              </div>
            </nav>
            <div className="railfoot">{rail('settings')}</div>
          </aside>
          <main className="content">
            <header className="topbar" data-tauri-drag-region>
              <Brand />
              <nav className="top-tabs">
                {(['overview', 'projects', 'sessions', 'reports'] as const).map(
                  (p) => (
                    <button
                      key={p}
                      aria-current={page === p ? 'page' : undefined}
                      onClick={() => navigate(p)}
                    >
                      {pages[p]}
                    </button>
                  ),
                )}
              </nav>
              <div className="topacts">
                {snapshot?.watches && snapshot.watches.projects.length > 0 && (
                  <button
                    className="softbtn"
                    onClick={() => navigate('settings')}
                  >
                    {snapshot.watches.paused
                      ? '项目监控已暂停'
                      : snapshot.watches.projects.some(
                            (w) => w.changed || w.issue,
                          )
                        ? '有项目待核查'
                        : '监控中'}
                  </button>
                )}
                <span className="envlabel">{platform}</span>
                <button
                  className="softbtn"
                  disabled={busy}
                  onClick={() => setWelcome(true)}
                >
                  监控范围
                </button>
                <button
                  className="top-tool"
                  aria-label="监控设置"
                  onClick={() => navigate('settings')}
                >
                  <Glyph name="settings" />
                </button>
              </div>
            </header>
            {page === 'overview' &&
              current &&
              snapshot?.platform === 'macos' &&
              current.scope.some((s) => s !== '隔离样例') &&
              (busy ? (
                <div className="pc-actions" role="status">
                  正在扫描所选来源…
                  {automatic && (
                    <button className="softbtn" onClick={cancelRecommendations}>
                      跳过项目检查
                    </button>
                  )}
                </div>
              ) : automatic ? (
                <CleanupSuggestions
                  key={current.at}
                  scans={ws.scans}
                  exclusions={exclusions}
                  onExclusions={setExclusions}
                  data={ws.recommendations}
                  issue={ws.recommendationError}
                  invalidate={invalidate}
                  refresh={() => void scan(current.scope)}
                  manual={() => navigate('projects')}
                />
              ) : (
                <div className="pc-page rec-summary">
                  <div className="rec-line">
                    <div>
                      <h2>查找旧安装包和可再生成的缓存</h2>
                      <p>
                        本窗口内扫描 {current.scope.join('、')}{' '}
                        的会话、项目配置、安装包、缓存、目录与端口。仅在本机计算源文件指纹，不保存源码。
                      </p>
                    </div>
                    <button
                      className="blackbtn"
                      onClick={() => void scan(current.scope, true)}
                    >
                      扫描并查看建议
                    </button>
                  </div>
                </div>
              ))}
            {page === 'overview' && (
              <Overview
                scan={current}
                snapshot={snapshot}
                drill={(f, s) => navigate('sessions', s, f)}
                go={go}
              />
            )}
            {page === 'projects' && (
              <ProjectCleanup
                invalidate={invalidate}
                chooseFolder={platform === 'macOS' ? chooseProject : undefined}
                scan={current}
                initialRoot={projectRoot}
              />
            )}
            {page === 'sessions' && (
              <Sessions
                onProject={(root) => {
                  navigate('projects')
                  setProjectRoot(root)
                }}
                key={navigation}
                criterion={drill}
                setCriterion={setDrill}
                setSource={setFilter}
                sourceFilter={filter}
                scan={current}
                inspect={inspect}
              />
            )}
            {page === 'reports' && (
              <Reports
                inspect={inspect}
                scans={ws.scans}
                receipts={
                  <Operations initial="receipts" onExecuted={afterAction} />
                }
              />
            )}
            {page === 'settings' && (
              <section className="workspace">
                <div className="sectiontitle">
                  <h1>监控设置</h1>
                </div>
                <div className="settingline">
                  <span>
                    监控范围 · {current?.scope.join('、') || '尚未选择'}
                  </span>
                  <button className="softbtn" onClick={() => setWelcome(true)}>
                    调整范围
                  </button>
                </div>
                {snapshot?.platform === 'macos' && snapshot.watches && (
                  <ProjectWatch
                    watches={snapshot.watches}
                    background={snapshot.background}
                    setBackground={(background) =>
                      setSnapshot((s) => (s ? { ...s, background } : s))
                    }
                    refresh={(watches) =>
                      setSnapshot((s) => (s ? { ...s, watches } : s))
                    }
                    open={(root) => {
                      navigate('projects')
                      setProjectRoot(root)
                    }}
                  />
                )}
                {(['services', 'rules', 'baseline'] as const)
                  .filter(
                    (s) =>
                      s !== 'services' ||
                      snapshot?.platform === 'windows' ||
                      snapshot?.platform === 'macos',
                  )
                  .map((s) => (
                    <div key={s} className="settingline">
                      <span>{titles[s]}</span>
                      <button
                        className="softbtn"
                        onClick={() => setPanel({ section: s })}
                      >
                        打开{titles[s]}
                      </button>
                    </div>
                  ))}
              </section>
            )}
            {current && page !== 'settings' && page !== 'projects' && (
              <div className="listfoot">
                <span>
                  {current.historical ? '上次快照 · 当前状态未知' : '本次扫描'}{' '}
                  · {time(current.at)}
                </span>
                <button
                  className={
                    page === 'overview' && ws.recommendations?.items.length
                      ? 'softbtn'
                      : 'blackbtn'
                  }
                  disabled={busy}
                  onClick={() => void scan(current.scope)}
                >
                  {busy ? '正在扫描…' : '重新只读扫描'}
                </button>
              </div>
            )}
          </main>
        </div>
      )}
      {panel && (
        <Sheet
          context={
            'row' in panel &&
            anchor.current && (
              <ContextRow
                anchor={anchor.current}
                row={panel.row}
                close={() => setPanel(null)}
              />
            )
          }
          title={
            'row' in panel
              ? undefined
              : titles[panel.section] +
                (panel.source ? ' · 来源 ' + panel.source : '')
          }
          close={() => setPanel(null)}
        >
          {'row' in panel ? (
            <SessionDetail
              row={panel.row}
              resources={(snapshot?.resources ?? []).map((r) =>
                snapshot?.sources.find((source) => source.id === r.source)
                  ?.enabled === false
                  ? { ...r, selectable: false }
                  : r,
              )}
              close={() => setPanel(null)}
              platform={snapshot?.platform ?? ''}
              executed={afterAction}
            />
          ) : (
            <Operations
              initial={panel.section}
              source={panel.source}
              onExecuted={afterAction}
            />
          )}
        </Sheet>
      )}
    </>
  )
}
createRoot(document.getElementById('root')!).render(<App />)
