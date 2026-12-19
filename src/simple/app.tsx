import { useEffect, useMemo, useRef, useState, type CSSProperties, type MouseEvent, type ReactNode } from 'react'
import { api, demo, scopeOf, type Item, type Plan, type ProjectReceipt, type ScanProgress, type Snapshot, type Workspace } from './api'
import { bytes, diskUsage, project, projectIdentity, type Observation } from '../workspace-model'
import { setSound, sfx, useSound } from './sound'
import { Preferences, exactPreview, fullPath, isTool, reconcile, restoreOne, scopeKey } from './review'
import { useDocker } from './use-docker'
import { DockerCard } from './docker-report'
import { Agent } from './agent'
import { CacheList, EditorNoticeBar, Paged } from './cache-list'
import { artifactLabel, distinctMarks, productItems, productOf, productScopes, scopeLabel, toggleProduct } from './products'
import './simple.css'
import './design.css'

type Page = 'smart' | 'clean' | 'projects' | 'guard'
type Phase = 'home' | 'scanning' | 'result' | 'done'

function Kept({ rows, expanded }: { rows: Observation[]; expanded?: boolean }) {
  if (!rows.length) return null
  return <details className="note" open={expanded}>
    <summary>已保留 {rows.length} 项 · 查看原因</summary>
    {rows.map((r,i) => <p key={i} style={{overflowWrap:'anywhere'}}>
      {productOf(r.kind)} · {r.location ?? (r.path ? fullPath({root:r.root,path:r.path}) : r.root)} {r.name} {r.ports?.join(', ')} · {r.reason}
    </p>)}
  </details>
}

const GROUPS = [
  { key: 'cache', name: '编译缓存', icon: 'i-box', tone: 'mint', kinds: ['编译缓存', '构建产物'], desc: '已核对缓存来源。下次编译或安装依赖可能稍慢。', short: '下次编译或安装依赖时重建' },
  { key: 'tools', name: '工具缓存与日志', icon: 'i-folder', tone: 'violet', kinds: ['工具缓存与日志'], desc: '整组选中会包含所有工具下该类型的可选项。', short: '按缓存类型选择，保留会话和设置' },
  { key: 'tree', name: '闲置工作树', icon: 'i-branch', tone: 'cyan', kinds: ['闲置工作树'], desc: 'Agent 创建、超过 7 天未用、没有改动且提交都已推送。由你勾选。', short: '超过 7 天未用、没有未提交改动的 Agent 副本' },
  { key: 'old', name: '旧安装包', icon: 'i-pkg', tone: 'amber', kinds: ['旧版发布包'], desc: '已找到当前版本。旧包可能是唯一副本，请确认不再需要后再勾选。', short: '可能是唯一副本，需要你确认' },
] as const
const scopeStorage = 'custodian.simple.sources'
const key = 'custodian.onboarded'
const reduced = () => matchMedia('(prefers-reduced-motion: reduce)').matches

const Icon = ({ id, size }: { id: string; size?: number }) => (
  <svg width={size} height={size}><use href={'#' + id} /></svg>
)
/** A glossy glass tile in the manner of a macOS app icon. */
const Gi = ({ id, tone, size }: { id: string; tone: string; size?: 'lg' | 'sm' }) => (
  <div className={'gi ' + tone + (size ? ' ' + size : '')}><Icon id={id} /></div>
)
function useCountUp(target: number, ms = 900) {
  const [v, setV] = useState(0)
  const from = useRef(0)
  useEffect(() => {
    if (reduced()) { setV(target); from.current = target; return }
    const s = performance.now(), f = from.current
    let raf = 0
    const step = (t: number) => {
      const p = Math.min(1, (t - s) / ms)
      from.current = f + (target - f) * (1 - Math.pow(1 - p, 3))
      setV(from.current)
      if (p < 1) raf = requestAnimationFrame(step)
    }
    raf = requestAnimationFrame(step)
    return () => cancelAnimationFrame(raf)
  }, [target, ms])
  return v
}

function track(e: MouseEvent<HTMLElement>) {
  const r = e.currentTarget.getBoundingClientRect()
  const x = (e.clientX - r.left) / r.width, y = (e.clientY - r.top) / r.height
  const s = e.currentTarget.style
  s.setProperty('--mx', x * 100 + '%'); s.setProperty('--my', y * 100 + '%')
  s.setProperty('--ry', (x - 0.5) * 9 + 'deg'); s.setProperty('--rx', (0.5 - y) * 9 + 'deg')
}
function untrack(e: MouseEvent<HTMLElement>) {
  e.currentTarget.style.setProperty('--rx', '0deg'); e.currentTarget.style.setProperty('--ry', '0deg')
}

function Sprites() {
  return (
    <svg width="0" height="0" style={{ position: 'absolute' }} aria-hidden="true">
      <defs>
        <linearGradient id="g" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stopColor="#5cf2c4" /><stop offset="1" stopColor="#4cc9f0" /></linearGradient>
        {[
          ['i-scan', <><circle cx="12" cy="12" r="9" /><path d="M12 7v5l3 2" /></>],
          ['i-broom', <><path d="M19 3 11 11" /><path d="M11 11c-4 0-7 3-7 8 5 0 8-3 8-7" /><path d="M8 15l1 1" /></>],
          ['i-folder', <path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z" />],
          ['i-shield', <><path d="M12 3 5 6v6c0 4.5 3 7.5 7 9 4-1.5 7-4.5 7-9V6z" /><path d="m9 12 2 2 4-4" /></>],
          ['i-box', <><path d="m21 8-9-5-9 5 9 5z" /><path d="M3 8v8l9 5 9-5V8" /><path d="M12 13v8" /></>],
          ['i-branch', <><circle cx="6" cy="5" r="2" /><circle cx="6" cy="19" r="2" /><circle cx="18" cy="9" r="2" /><path d="M6 7v10M18 11c0 4-12 2-12 6" /></>],
          ['i-pkg', <><rect x="4" y="3" width="16" height="18" rx="2" /><path d="M9 3v6l3-2 3 2V3" /></>],
          ['i-bolt', <path d="M13 2 4 14h7l-1 8 9-12h-7z" />],
          ['i-chev', <path d="m15 6-6 6 6 6" />],
          ['i-sound', <><path d="M4 9v6h4l5 4V5L8 9z" /><path d="M16.5 8.5a5 5 0 0 1 0 7M19 6a8.500 8.500 0 0 1 0 12" /></>],
          ['i-mute', <><path d="M4 9v6h4l5 4V5L8 9z" /><path d="m17 9 5 6M22 9l-5 6" /></>],
        ].map(([id, body]) => (
          <symbol key={id as string} id={id as string} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round">{body as ReactNode}</symbol>
        ))}
      </defs>
    </svg>
  )
}

/** Window chrome: drifting colour behind frosted glass, tinted by what is happening. */
function Shell({ phase, children }: { phase: string; children: ReactNode }) {
  const ref = useRef<HTMLDivElement>(null)
  const raf = useRef(0)
  function move(e: MouseEvent) {
    if (reduced() || raf.current) return
    const { clientX: x, clientY: y } = e
    raf.current = requestAnimationFrame(() => {
      raf.current = 0
      const el = ref.current
      if (!el) return
      el.style.setProperty('--px', (x / el.clientWidth - 0.5).toFixed(3))
      el.style.setProperty('--py', (y / el.clientHeight - 0.5).toFixed(3))
    })
  }
  // One quiet tap for any plain button. Buttons with their own sound opt out.
  function down(e: React.PointerEvent) {
    const b = (e.target as HTMLElement).closest('button')
    if (b && !b.hasAttribute('data-sfx') && !b.disabled) sfx.tap()
  }
  return (
    <div className="win" ref={ref} data-phase={phase} onMouseMove={move} onPointerDown={down}>
      <Sprites />
      <div className="aurora" aria-hidden="true"><i /><i /><i /></div>
      <div className="grain" aria-hidden="true" />
      <div className="drag" data-tauri-drag-region />
      {demo && <div className="toast on" style={{top:8,bottom:"auto",padding:"3px 10px"}} role="status">演示模式 · 合成数据</div>}
      {children}
    </div>
  )
}

type ScopeProps = { sources: Workspace['sources']; scope: string[]; setScope: (next: string[]) => void }

function ScopePicker({ sources, scope, setScope }: ScopeProps) {
  const products = productScopes(sources.map(s => s.name), scope)
  return (
    <div className={'src products' + (products.length > 2 ? ' multi' : '')}>
      {products.map(g => (
        <div className="product-row" key={g.name}>
          <button className="row glass" aria-pressed={g.state} onClick={() => {
            sfx.select(g.state !== true)
            setScope(toggleProduct(scope, g))
          }}>
            <Agent name={g.name} size={36} />
            <div className="m"><b>{g.name}</b><span>{g.state === 'mixed' ? '仅选 ' + g.enabled.map(scopeLabel).join(' · ') : g.summary}</span></div>
            <div className={'ck' + (g.state === true ? ' on' : g.state === 'mixed' ? ' partial' : '')} />
          </button>
          {g.keys.length > 1 && <details>
            <summary aria-label={g.name + ' 分项设置'}>分项设置</summary>
            {g.keys.map(k => (
              <label key={k} title={sources.find(s => s.name === k)?.path}>
                <input type="checkbox" checked={scope.includes(k)} onChange={e => setScope(e.target.checked ? [...scope, k] : scope.filter(x => x !== k))} />
                {scopeLabel(k)}
              </label>
            ))}
          </details>}
        </div>
      ))}
    </div>
  )
}

function Onboarding({ sources, scope, setScope, dockerAvailable, done }: ScopeProps & { dockerAvailable?: boolean; done: () => void }) {
  const [step, setStep] = useState(0)
  return (
    <div className="ob" data-testid="onboarding">
      {step === 0 && (
        <div className="slide on">
          <div className="hero">
            <Agent name="Claude Code" size={64} ring />
            <img className="logo-img" alt="Custodian" src="/logo.png" width={92} height={92} draggable={false} />
            <Agent name="Codex" size={64} ring />
          </div>
          <h1>给开发工具腾出空间</h1>
          <p className="sub">一起检查编程助手和编辑器留下的项目产物、缓存与旧日志。</p>
          <div className="safe">
            <div><b>只移入废纸篓</b>清空前可尝试恢复</div>
            <div><b>先看再清</b>每一项都能核对</div>
            <div><b>不碰源码</b>会话历史默认保留</div>
          </div>
          <div className="acts"><button className="cta" onClick={() => setStep(1)}>继续</button></div>
        </div>
      )}
      {step === 1 && (
        <div className="slide on">
          <h1>要检查哪些工具？</h1>
          <p className="sub">每个工具只需选一次。可展开分项设置，数据只在本机处理。</p>
          <ScopePicker sources={sources} scope={scope} setScope={setScope} />
          <div className="acts">
            <button className="ghost" onClick={() => setStep(0)}>返回</button>
            <button className="cta" disabled={!scope.length && !dockerAvailable} onClick={() => setStep(2)}>{scope.length ? '授权并继续' : '跳过，稍后选择'}</button>
          </div>
        </div>
      )}
      {step === 2 && (
        <div className="slide on">
          <div className="logo big"><svg className="draw" viewBox="0 0 24 24" fill="none" strokeWidth="2.2" strokeLinecap="round" strokeLinejoin="round"><path d="m5 12 5 5 9-10" /></svg></div>
          <h1>准备就绪</h1>
          <p className="sub">点一下「扫描」，查看整理建议和占用。在你确认之前，不会移动任何文件。</p>
          <p className="hint" style={{ maxWidth: 420, lineHeight: 1.6 }}>系统可能请求访问部分文件夹。拒绝后，未检查的内容会保留。</p>
          <div className="acts"><button className="cta" data-sfx onClick={() => { sfx.found(); done() }}>开始使用</button></div>
        </div>
      )}
      <div className="dots">{[0, 1, 2].map((i) => <i key={i} className={i === step ? 'on' : ''} />)}</div>
    </div>
  )
}

const BITS = Array.from({ length: 22 }, (_, i) => ({
  '--a': (i / 22) * 360 + 'deg', '--d': (i % 7) * 0.28 + 's', '--r': 90 + (i % 5) * 18 + 'px',
}) as CSSProperties)

function Scanning({ scope, progress, stop, stopping }: { scope: string[]; progress?: ScanProgress; stop: () => void; stopping: boolean }) {
  const marks = distinctMarks(scope)
  const base = { sessions: 8, processes: 35, projects: 50 }[progress?.stage ?? 'sessions']
  const pct = Math.min(96, base + (progress?.stage === 'projects' ? Math.min(45, (progress.checked ?? 0) * 3) : 0))
  const found = useCountUp(progress?.bytes ?? 0, 600)
  const log = stopping ? '正在停止…'
    : scope.length === 1 && scope[0] === 'Docker' ? '正在只读核对 Docker 本地占用…'
    : progress?.totalPaths ? `正在复核占用 · ${progress.checkingPaths} / ${progress.totalPaths} 项`
    : progress?.tool ? `正在检查 ${productOf(progress.tool)} · 已发现 ${progress.toolFiles} 项候选`
    : scope.every(isTool) ? '正在检查缓存和旧日志…' : progress?.stage === 'projects' ? '正在查找构建产物和旧文件…' : progress?.stage === 'processes' ? '正在确认没有程序占用…' : '正在读取 ' + (progress?.source ?? 'Agent') + ' 会话…'
  return (
    <section className="view center on" data-testid="scanning">
      <h2>{scope.length > 1 && scope.includes('Docker') ? '正在扫描开发工具和 Docker…' : '正在扫描…'}</h2>
      <div className="ring">
        <div className="bits" aria-hidden="true">{BITS.map((s, i) => <i key={i} style={s} />)}</div>
        <div className="orbit" aria-hidden="true">
          {marks.map((name, i) => (
            <span key={name} style={{ '--r': (360 * i / marks.length) + 'deg' } as CSSProperties}>
              <Agent name={name} size={34} ring />
            </span>
          ))}
        </div>
        <svg viewBox="0 0 100 100"><circle className="t" cx="50" cy="50" r="44" /><circle className="p" cx="50" cy="50" r="44" strokeDasharray="276.46" strokeDashoffset={276.46 * (1 - pct / 100)} /></svg>
        <div className="in"><b>{progress?.bytes ? bytes(found) : '—'}</b><span>已检查</span></div>
      </div>
      <div className="log" role="status">{log}</div>
      <button className="ghost" style={{ marginTop: 20 }} onClick={stop} disabled={stopping}>停止</button>
    </section>
  )
}

const SPARKS = Array.from({ length: 26 }, (_, i) => {
  const a = (i / 26) * Math.PI * 2 + (i % 3) * 0.2, d = 110 + (i % 6) * 26
  return { '--tx': Math.cos(a) * d + 'px', '--ty': Math.sin(a) * d + 'px', '--d': (i % 5) * 0.05 + 's', '--c': ['#5cf2c4', '#4cc9f0', '#ffcf6b', '#ff9aa8', '#fff'][i % 5] } as CSSProperties
})

export function App() {
  const [onboarded, setOnboarded] = useState(() => localStorage.getItem(key) === '1')
  const [ws, setWs] = useState<Workspace>()
  const [snap, setSnap] = useState<Snapshot>()
  const [page, setPage] = useState<Page>('smart')
  const [phase, setPhase] = useState<Phase>('home')
  const [byProduct, setByProduct] = useState(false)
  const [cat, setCat] = useState<string>('cache')
  const [scope, setScope] = useState<string[]>([])
  const [progress, setProgress] = useState<ScanProgress>()
  const [dockerOnly, setDockerOnly] = useState(false)
  const [stopping, setStopping] = useState(false)
  const [error, setError] = useState('')
  const [chosen, setChosen] = useState<Set<string>>(new Set())
  const [receipts, setReceipts] = useState<ProjectReceipt[]>([])
  const preferences = useRef(new Preferences())
  const [plan, setPlan] = useState<Plan>()
  const [history, setHistory] = useState<ProjectReceipt[]>([])
  const [historyError, setHistoryError] = useState('')
  const [busy, setBusy] = useState(false)
  const [toast, setToast] = useState('')
  const sound = useSound()
  const scanId = useRef('')
  const lock = useRef(false)
  const stopped = useRef(false)

  const docker = useDocker(value => {
    if (value && (lock.current || plan)) return false
    lock.current = value
    setBusy(value)
    return true
  })
  async function toggleDocker() {
    if (lock.current || plan) return
    lock.current = true
    setBusy(true)
    setError('')
    try {
      await docker.toggle()
      if (phase === 'result') finish()
    } catch (e) { setError(String(e)) }
    finally { lock.current = false; setBusy(false) }
  }

  const rec = ws?.recommendations
  const items = rec?.items ?? []
  const scan0 = ws?.scans[0]

  function flash(t: string) {
    setToast(t)
    window.setTimeout(() => setToast(''), 2600)
  }
  function navigate(next: Page) {
    if (lock.current || plan) return
    setPage(next)
  }

  useEffect(() => {
    if (page !== 'projects') return
    let active = true
    setHistoryError('')
    setHistory([])
    api.history().then(rows => { if (active) setHistory(rows) },
      e => { if (active) setHistoryError(String(e)) })
    return () => { active = false }
  }, [page])

  // The tray popover hands off here through shared storage.
  useEffect(() => {
    const take = () => {
      const v = localStorage.getItem('custodian.goto')
      if (!v) return
      localStorage.removeItem('custodian.goto')
      const p = v.split(':')[0] as Page
      if (p === 'projects' || p === 'guard' || p === 'smart') navigate(p)
    }
    take()
    window.addEventListener('storage', take)
    window.addEventListener('focus', take)
    return () => { window.removeEventListener('storage', take); window.removeEventListener('focus', take) }
  }, [plan])
  useEffect(() => {
    api.load().then((w) => {
      setWs(w)
      const names = scopeOf(w)
      const stored = localStorage.getItem(scopeStorage)
      let saved: unknown
      try { saved = stored === null ? w.scans[0]?.scope ?? names : JSON.parse(stored) } catch { saved = [] }
      setScope(Array.isArray(saved) ? names.filter(n => saved.includes(n)) : [])
      if (w.scans.length) setOnboarded(true)
    }, (e) => setError(String(e)))
    api.snapshot().then(setSnap, () => undefined)
  }, [])

  async function startScan() {
    if (lock.current || plan || (!scope.length && !docker.enabled)) return
    docker.clear()
    lock.current = true
    stopped.current = false
    setError('')
    setStopping(false)
    setProgress(undefined)
    setDockerOnly(!scope.length)
    setPhase('scanning')
    setPage('smart')
    sfx.start()
    scanId.current = crypto.randomUUID()
    try {
      const progress = (p: ScanProgress) => {
        setProgress(prev => ({ ...prev, ...p }))
        sfx.tick(p.stage === 'sessions' ? 0.1 : p.stage === 'processes' ? 0.4 : Math.min(1, 0.5 + (p.checked ?? 0) / 20))
      }
      const w = docker.enabled
        ? await docker.scan(scanId.current, () => stopped.current, scope.length ? {
          scope, progress, failed: message => setError('文件扫描未完成　' + message),
        } : undefined)
        : await api.scan(scope, scanId.current, progress)
      if (stopped.current) {
        setPhase('home')
        flash('已停止扫描，没有移动任何文件。')
      } else if (!w || (docker.enabled && (w.recommendationError || !w.recommendations ||
        !w.scans[0] || scopeKey(w.scans[0].scope) !== scopeKey(scope)))) {
        if (w) setError('文件扫描未完成　' + (w.recommendationError || '请重新扫描。'))
        setWs(prev => prev && { ...prev, recommendations: undefined })
        setChosen(new Set())
        setPhase('result')
      } else {
        setWs(w)
        if (w.recommendationError) throw new Error(w.recommendationError)
        if (!w.scans[0] || scopeKey(w.scans[0].scope) !== scopeKey(scope)) throw new Error('扫描范围不一致，请重新扫描。')
        if (!w.recommendations && snap?.platform === 'windows') {
          setPhase('home')
          setPage('projects')
          flash('Windows 预览版仅查看项目占用，尚未开放清理。')
          return
        }
        if (!w.recommendations) throw new Error('扫描已完成。此平台目前只支持查看项目，尚未开放清理。')
        setChosen(preferences.current.adopt(scope, w.recommendations))
        setByProduct(true)
        setCat('')
        setPhase('result')
        sfx.found()
      }
    } catch (e) {
      setPhase('home')
      if (stopped.current) flash('已停止扫描，没有移动任何文件。')
      else { setError(String(e)); sfx.error() }
    } finally {
      lock.current = false
    }
  }
  async function retryDocker() {
    if (lock.current || plan || !docker.enabled) return
    lock.current = true
    docker.clear()
    stopped.current = false
    setStopping(false)
    setProgress(undefined)
    setDockerOnly(true)
    setPhase('scanning')
    scanId.current = crypto.randomUUID()
    try {
      await docker.scan(scanId.current, () => stopped.current)
      if (stopped.current) flash('Docker 扫描已停止。')
    } finally {
      lock.current = false
      setPhase('result')
    }
  }

  async function stopScan() {
    stopped.current = true
    setStopping(true)
    try { await api.stop(scanId.current) } catch (e) { setError(String(e)); setStopping(false) }
  }

  const sel = useMemo(() => items.filter((i) => chosen.has(i.id)), [items, chosen])
  const selBytes = sel.reduce((n, i) => n + i.bytes, 0)
  const toolHeld = (rec?.retained ?? []).filter(r => isTool(r.kind))
  const byType = GROUPS.map(g => ({ ...g, held: g.key === 'tools' ? toolHeld : [], rows: items.filter(i => (g.kinds as readonly string[]).includes(i.kind)) }))
  const byTool = useMemo(() => productItems(items, scan0?.rows ?? [], rec?.retained), [items, scan0, rec])
  const shared = byTool.reduce((n,g) => n + g.rows.length,0) > items.length
  const groups = (byProduct ? byTool : byType).map(g => {
    const rows = g.rows
    const picked = rows.filter((r) => chosen.has(r.id))
    const total = rows.reduce((n,r) => n+r.bytes,0)
    const occupied = g.held.reduce((n,r) => n+(r.bytes ?? 0),total)
    return { ...g, rows, picked, total, occupied, pickedBytes: picked.reduce((n, r) => n + r.bytes, 0) }
  }).filter((g) => g.rows.length || g.held.length)

  const active = groups.find(g => g.key === cat) ?? groups[0]
  const displayMode = (
    <div className="mode" aria-label="查看方式">
      {[true, false].map(product => (
        <button key={String(product)} aria-pressed={product === byProduct} onClick={() => { setByProduct(product); setCat('') }}>
          {product ? '按工具' : '按类型'}
        </button>
      ))}
    </div>
  )

  const retained = [...(rec?.retained ?? []).filter(r => !isTool(r.kind)), ...(rec?.observed ?? [])]
  const warnings = rec?.warnings ?? []
  const editorNotices = rec?.editorNotices ?? []
  const noticeBar = <EditorNoticeBar notices={editorNotices} busy={busy} rescan={startScan} />

  function pick(rows: Item[], on: boolean) {
    if (lock.current || plan) return
    const ids = new Set(chosen)
    for (const row of rows) on ? ids.add(row.id) : ids.delete(row.id)
    sfx.select(on)
    setChosen(preferences.current.remember(ids))
    setError('')
  }

  const fileRow = (i: Item) => (
    <button key={i.id} data-sfx className="item" disabled={busy || !i.selectable} onClick={() => pick([i], !chosen.has(i.id))} aria-pressed={chosen.has(i.id)}>
      <div className={'ck' + (chosen.has(i.id) ? ' on' : '')} />
      {!byProduct && i.tool && <Agent name={i.tool} size={28} />}
      <div className="m">
        <b>{i.tool ? (byProduct ? '' : productOf(i.tool) + ' · ') + artifactLabel(i) + ' · ' + i.path.split('/').pop() : (byProduct ? i.kind + ' · ' : '') + (i.project ? i.project + ' · ' : '') + i.path}{i.suggested === false && <span className="tag">需你确认</span>}</b>
        <span style={{whiteSpace:'normal',overflowWrap:'anywhere'}}>{i.tool ? fullPath(i) : i.root}{i.branch ? ' · ' + i.branch : ''}</span>
        <span style={{whiteSpace:'normal'}}>{i.reason}</span>
      </div>
      <em>{bytes(i.bytes)}</em>
    </button>
  )

  async function preview() {
    if (lock.current || plan || !rec || !sel.length) return
    lock.current = true
    setBusy(true)
    setError('')
    try {
      const next = await api.preview(rec.id, sel.map(i => i.id))
      if (!exactPreview(next, sel)) {
        await api.cancelPreview(next.id)
        throw new Error('核对结果与所选文件不一致，请重新扫描。')
      }
      setPlan(next)
    } catch (e) {
      sfx.error()
      setError(String(e))
    } finally {
      lock.current = false
      setBusy(false)
    }
  }

  async function back() {
    if (lock.current || !plan) return
    lock.current = true
    setBusy(true)
    try {
      await api.cancelPreview(plan.id)
    } catch (e) {
      setError('取消核对失败，请重新扫描。' + String(e))
    } finally {
      setPlan(undefined)
      lock.current = false
      setBusy(false)
    }
  }

  useEffect(() => {
    if (!plan) return
    const escape = (event: KeyboardEvent) => { if (event.key === 'Escape') void back() }
    window.addEventListener('keydown', escape)
    return () => window.removeEventListener('keydown', escape)
  }, [plan])

  async function execute() {
    if (lock.current || !plan || !exactPreview(plan, sel)) return
    lock.current = true
    setBusy(true)
    setError('')
    sfx.clean()
    try {
      const rows = await api.execute(plan.id, sel)
      setReceipts(reconcile(sel, rows))
      if (rows.length !== sel.length) setError('回执数量与选择不符，请核对清理记录。')
    } catch (e) {
      sfx.error()
      setReceipts(reconcile(sel, []))
      setError(String(e) + '。请先核对项目中的清理记录，不要重复执行。')
    } finally {
      setPlan(undefined)
      docker.clear()
      setPhase('done')
      setPage('smart')
      lock.current = false
      setBusy(false)
    }
  }

  const movable = receipts.filter(r => r.canRestore && r.status === '已移入废纸篓')
  const movedBytes = movable.reduce((n, r) => n + r.bytes, 0)
  const skipped = receipts.filter(r => r.status === '已跳过').length
  const restored = receipts.filter(r => r.status === '已恢复').length
  const unknown = receipts.length - movable.length - skipped - restored

  async function undo(rows: ProjectReceipt[], fromHistory = false) {
    if (lock.current || plan || !rows.length) return
    lock.current = true
    setBusy(true)
    setError('')
    sfx.undo()
    let failed = 0
    const update = fromHistory ? setHistory : setReceipts
    const changes = new Map<string,ProjectReceipt>()
    const flush = () => {
      const batch = new Map(changes)
      changes.clear()
      update(all => all.map(r => batch.get(r.id) ?? r))
    }
    try {
      for (const row of rows) {
        try {
          const next = await restoreOne(row, api.restore)
          changes.set(row.id,next)
          if (next.status !== '已恢复') failed++
        } catch (e) {
          failed++
          changes.set(row.id,{...row, reason:String(e)})
        }
        if (changes.size === 50) flush()
      }
      if (changes.size) flush()
      if (fromHistory) {
        // Invalidate any open review after changing the filesystem.
        if (phase === 'result') finish()
        try {
          const latest = await api.history()
          setReceipts(batch => batch.map(r => latest.find(x => x.id === r.id) ?? r))
        } catch (e) { setHistoryError(String(e)) }
      }
      if (failed) {
        setError(failed + ' 项未能恢复，请查看逐项结果。')
        sfx.error()
      } else {
        flash('已恢复 ' + rows.length + ' 项')
        if (!fromHistory && rows.length === movable.length && !skipped && !unknown) finish()
      }
    } finally {
      lock.current = false
      setBusy(false)
    }
  }

  function finish() {
    docker.clear()
    setWs(w => w && { ...w, recommendations: undefined })
    setReceipts([])
    setPhase('home')
    setError('')
  }

  function receiptList(rows: ProjectReceipt[], past = false) {
    return <Paged rows={rows} render={r => (
      <div className="item" key={r.id}>
        <div className="m">
          <b style={{whiteSpace:'normal',overflowWrap:'anywhere'}}>{r.status} · {r.path}</b>
          <span style={{whiteSpace:'normal'}}>{new Date(r.at).toLocaleString()} · {bytes(r.bytes)} · {r.reason}</span>
        </div>
        {r.canRestore && r.status === '已移入废纸篓' &&
          <button className="ghost" disabled={busy} onClick={() => undo([r], past)}>恢复</button>}
      </div>
    )} />
  }

  const projects = useMemo(() => {
    const map = new Map<string, { id: string; name: string; root?: string; sources: Set<string>; size: number }>()
    for (const r of scan0?.rows ?? []) {
      const n = projectIdentity(r)
      const e = map.get(n) ?? { id:n, name:project(r), root:r.projectPath || r.cwd, sources: new Set<string>(), size: 0 }
      e.sources.add(r.source)
      e.size += diskUsage(r)
      map.set(n, e)
    }
    return [...map.values()].sort((a, b) => b.size - a.size)
  }, [scan0])

  // An empty inventory has nothing to review, so the review page stays closed.
  const canClean = !!rec && groups.length > 0 && phase === 'result'
  const total = useCountUp(selBytes, 1100)
  const freed = useCountUp(phase === 'done' ? movedBytes : 0, 1300)
  const agents = ws?.sources.filter((s) => scopeOf(ws).includes(s.name)) ?? []
  // Keep a selected source visible and switchable if it disappears during a scan.
  for (const name of scope) {
    if (!agents.some(s => s.name === name)) agents.push({ name, path: '本次未检测到此来源，可点按取消' })
  }
  const products = productScopes(agents.map(s => s.name), scope)
  function updateScope(next: string[]) {
    if (lock.current || plan) return
    if (phase === 'result') finish()
    setScope(next)
    localStorage.setItem(scopeStorage, JSON.stringify(next))
  }
  const tint = !onboarded ? 'intro' : page !== 'smart' ? 'home' : phase === 'home' ? 'home' : phase === 'scanning' ? 'scan' : phase

  if (!onboarded)
    return (
      <Shell phase="intro">
        <Onboarding dockerAvailable={!!ws && snap?.dockerAvailable} sources={agents} scope={scope} setScope={setScope} done={() => { localStorage.setItem(key, '1'); localStorage.setItem(scopeStorage, JSON.stringify(scope)); setOnboarded(true) }} />
      </Shell>
    )

  const navs: [Page, string, string, string, boolean][] = [
    ['smart', '智能扫描', 'i-scan', 'mint', true],
    ['clean', '空间清理', 'i-broom', 'amber', canClean],
    ['projects', '项目', 'i-folder', 'cyan', true],
    ['guard', '守护', 'i-shield', 'violet', true],
  ]
  return (
    <Shell phase={tint}>
      <aside>
        {navs.map(([p, label, icon, tone, enabled]) => (
          <button key={p} className={'nav' + (page === p ? ' on' : '')} data-tip={label} aria-label={label} aria-current={page === p} disabled={!enabled || busy || !!plan || phase === 'scanning'}
            onClick={() => navigate(p)}>
            <Gi id={icon} tone={tone} />
            {p === 'clean' && canClean && selBytes > 0 && <span className="n" aria-label={'可清理 ' + bytes(selBytes)} />}
          </button>
        ))}
        <div className="sp" />
        <button className="nav snd" data-sfx data-tip={sound ? '关闭音效' : '开启音效'} aria-label={sound ? '关闭音效' : '开启音效'} aria-pressed={sound} onClick={() => setSound(!sound)}>
          <Icon id={sound ? 'i-sound' : 'i-mute'} size={20} />
        </button>
      </aside>
      <main>
        {page === 'smart' && phase === 'home' && (
          <section className="view center on" data-testid="home">
            <h1>{scan0 ? '再扫描一次？' : '欢迎使用'}</h1>
            <p className="sub">{scan0 ? '上次扫描：' + new Date(scan0.at).toLocaleString('zh-CN', { hour12: false }) : '让我们看看有多少空间可以找回。'}</p>
            <div className="orb"><span className="spin" /><button data-sfx disabled={busy || (!scope.length && !docker.enabled)} onClick={startScan}>扫描</button></div>
            <div className="chips product-chips" aria-label="扫描范围">
              {products.map(g => (
                <button key={g.name} className={'chip' + (!g.state ? ' off' : '')} aria-pressed={g.state}
                  title={g.state === 'mixed' ? '仅选 ' + g.enabled.map(scopeLabel).join(' · ') + '，点按选择全部' : g.summary}
                  onClick={() => updateScope(toggleProduct(scope, g))}>
                  <Agent name={g.name} size={22} />{g.name}
                  {g.state === 'mixed' && <small>部分</small>}
                </button>
              ))}
              {snap?.dockerAvailable && <button data-testid="docker-scope" className={'chip' + (docker.enabled ? '' : ' off')}
                aria-pressed={docker.enabled} disabled={busy} onClick={toggleDocker} title="扫描本机 Docker Desktop，仅本窗口有效">
                <Agent name="Docker" size={22} />Docker<small>手动</small>
              </button>}
            </div>
            <div className="scope-help">
              <span>{docker.enabled ? 'Docker 与所选工具一起扫描，删除需逐项确认且无法撤销' : scope.length ? '点按图标选择整个工具，清理前可逐项核对' : '请选择要扫描的工具'}</span>
              <button onClick={() => navigate('guard')}>管理范围</button>
            </div>
            {error && <div className="err" role="alert">{error}</div>}
          </section>
        )}
        {page === 'smart' && phase === 'scanning' && <Scanning scope={dockerOnly ? ['Docker'] : docker.enabled ? [...scope, 'Docker'] : scope} progress={progress} stop={stopScan} stopping={stopping} />}
        {plan && (
          <section className="view on" data-testid="confirm">
            <button className="back" onClick={back} disabled={busy}>返回修改</button>
            <h1>确认清理</h1>
            <p className="sub">仅移动下列文件。正在使用或已经变化的项目会跳过。</p>
            <div className="panel" style={{marginTop:18}}>
              <header>本次移动 {plan.items.length} 项 · {bytes(plan.bytes)}</header>
              <Paged rows={plan.items} render={i => (
                    <div key={i.id} className="item">
                      {i.tool && <Agent name={i.tool} size={28} />}
                      <div className="m">
                        <b style={{whiteSpace:'normal', overflowWrap:'anywhere'}}>{fullPath(i)}</b>
                        <span style={{whiteSpace:'normal'}}>{i.reason}</span>
                      </div>
                      <em>{bytes(i.bytes)}</em>
                    </div>
              )} />
            </div>
            <div className="foot">
              <div className="sum">{sel.length} 项 · <b>{bytes(plan.bytes)}</b> · 移动后仍占用磁盘空间</div>
              <button className="cta" data-sfx disabled={busy} onClick={execute}>{busy ? '正在移动…' : '移入废纸篓'}</button>
            </div>
          </section>
        )}
        {!plan && page === 'smart' && phase === 'result' && (
          <section className="view on" data-testid="result">
            {docker.enabled && !groups.length && <>
              <h1>{scope.length ? '扫描结果' : '本地空间使用情况'}</h1>
              {scope.length > 0 && !error && (editorNotices.length ? noticeBar : <p className="sub">其他已检查的工具没有可选文件。</p>)}
            </>}
            {docker.report && <DockerCard report={docker.report} kept={docker.kept} onKeep={docker.onKeep} busy={busy} actions={docker.actions} />}
            {docker.failure && <div className="err" role="alert"><b>Docker 未完成扫描　</b>{docker.failure}</div>}
            {docker.enabled && scope.length > 0 && <button className="ghost" data-testid="docker-retry"
              disabled={busy} onClick={retryDocker}>仅重新扫描 Docker</button>}
            {groups.length ? (
              <>
                <h1 style={docker.enabled ? { marginTop: 24 } : undefined}>{sel.length ? <>已选 <span className="grad">{bytes(total)}</span></> : items.length ? '请选择要整理的文件' : '没有可移项，查看保留原因'}</h1>
                <div className="review-head"><p className="sub">已选 {sel.length} 项，共 {items.length} 项候选。{byProduct && shared ? '多个工具共用的项目只计一次。' : '点开卡片查看依据。'}</p>{displayMode}</div>
                {noticeBar}
                <div className={'cards n' + groups.length}>
                  {groups.map((g, i) => (
                    <button key={g.key} className="card" style={{ '--i': i } as CSSProperties} onMouseMove={track} onMouseLeave={untrack} onClick={() => { setCat(g.key); setPage('clean') }}>
                      {byProduct ? <Agent name={g.name} size={40} /> : <Gi id={g.icon} tone={g.tone} size="lg" />}
                      <h2>{g.name}</h2><p>{g.short}</p>
                      <div className="big">{bytes(g.occupied)} <small>已统计占用</small></div>
                      <p>可选 {bytes(g.total)} · 已选 {bytes(g.pickedBytes)}</p>
                      <span className="link">{g.rows.length ? `已选 ${g.picked.length}/${g.rows.length} 项` : '查看原因'}{g.held.length ? ` · 保留 ${g.held.length} 项` : ''} ›</span>
                    </button>
                  ))}
                </div>
                <div className="runbar">
                  <button className="ghost" onClick={() => { setCat(groups[0].key); setPage('clean') }}>全部查看</button>
                  {items.length
                    ? <button className="runbtn" data-sfx disabled={!sel.length || busy} onClick={preview}>{busy ? '核对中' : '核对清单'}<small>{bytes(selBytes)}</small></button>
                    : <button className="cta" disabled={busy} onClick={finish}>完成</button>}
                  {!editorNotices.length && <button className="ghost" disabled={busy} onClick={startScan}>重新扫描</button>}
                </div>
              </>
            ) : docker.enabled ? (
              <div className="runbar">
                <button className="ghost" disabled={busy} onClick={startScan}>重新扫描</button>
                <button className="cta" disabled={busy} onClick={finish}>完成</button>
              </div>
            ) : (
              <div className="center" style={{ flex: 1, display: 'flex', flexDirection: 'column', alignItems: 'center', justifyContent: 'center' }}>
                <div className="logo big"><svg className="draw" viewBox="0 0 24 24" fill="none" strokeWidth="2.2" strokeLinecap="round" strokeLinejoin="round"><path d="m5 12 5 5 9-10" /></svg></div>
                <h1>{warnings.length || editorNotices.length ? '部分内容未检查' : '没有可选项'}</h1>
                {editorNotices.length ? noticeBar : <p className="sub">本次核实的范围内没有需要处理的文件。</p>}
                <button className="cta" style={{ marginTop: 20 }} onClick={() => setPhase('home')}>完成</button>
              </div>
            )}
            {warnings.map(w => <p className="hint" key={w}>{w}</p>)}
            <Kept rows={retained} />
            {error && <div className="err" role="alert">{error}</div>}
          </section>
        )}
        {page === 'smart' && phase === 'done' && (
          <section className="view center on" data-testid="done">
            <div className="check">
              <div className="sparks" aria-hidden="true">{SPARKS.map((s, i) => <i key={i} style={s} />)}</div>
              <svg className="draw" viewBox="0 0 24 24" fill="none" strokeWidth="2.6" strokeLinecap="round" strokeLinejoin="round"><path d="m5 12 5 5 9-10" /></svg>
            </div>
            <h1>{movable.length ? <>已移入废纸篓 <span className="grad">{bytes(freed)}</span></> : unknown ? '部分结果待核实' : restored ? '已恢复' : '没有移动文件'}</h1>
            <p className="sub">移动量不等于释放空间。清空前可在「项目」查看记录和恢复。</p>
            <div className="stats"><div><b>{movable.length}</b><span>可恢复</span></div><div><b>{skipped}</b><span>已跳过</span></div><div><b>{unknown}</b><span>待核实</span></div></div>
            <div style={{ display: 'flex', gap: 10 }}>
              <button className="cta" disabled={busy} onClick={finish}>完成</button>
              {movable.length > 0 && <button className="ghost" data-sfx disabled={busy} onClick={() => undo(movable)}>撤销</button>}
            </div>
            <details className="note" open={!!(skipped || unknown || error)}>
              <summary>查看明细 · {receipts.length} 项</summary>
              {receiptList(receipts)}
            </details>
            {error && <div className="err" role="alert">{error}</div>}
          </section>
        )}
        {!plan && page === 'clean' && rec && (
          <section className="view on" data-testid="review">
            <button className="back" disabled={busy} onClick={() => setPage('smart')}><Icon id="i-chev" size={16} />返回概览</button>
            <div className="review-head"><h1>空间清理</h1>{displayMode}</div>
            <div className="pane">
              <div className="list">
                {groups.map((g) => (
                  <button key={g.key} className={'row' + (g.key === active?.key ? ' on' : '')} onClick={() => setCat(g.key)}>
                    {byProduct ? <Agent name={g.name} size={30} /> : <Gi id={g.icon} tone={g.tone} size="sm" />}
                    <div className="m"><b>{g.name}</b><span>{g.rows.length ? `${g.picked.length}/${g.rows.length} 项` : '全部保留'}</span></div>
                    <em>{bytes(g.occupied)}</em>
                  </button>
                ))}
              </div>
              <div className="panel">
                {groups.filter(g => g === active).map((g) => (
                  <div key={g.key}>
                    <header className="group-title"><h2>{g.name}</h2>
                      {(g.held.length > 0 || g.rows.some(i => i.tool)) &&
                        <p>已统计占用 {bytes(g.occupied)} · 可选 {bytes(g.total)} · 已选 {bytes(g.pickedBytes)}</p>}
                      <p>{g.rows.length ? g.desc : '没有可移动的文件，展开查看保留原因。'}</p>
                      {g.picked.length > 0 && <button className="ghost clear-group" disabled={busy} onClick={() => pick(g.rows, false)}>{byProduct ? '清空本工具选择' : '排除此类'}</button>}
                    </header>
                    <EditorNoticeBar notices={editorNotices.filter(n => byProduct ? n.editor === g.name : g.key === 'tools')} busy={busy} rescan={startScan} />
                    <CacheList rows={g.rows} held={g.held} chosen={chosen} busy={busy} pick={pick} render={fileRow} />
                    <Paged rows={g.rows.filter(i => !i.tool)} render={fileRow} />
                  </div>
                ))}
              </div>
            </div>
            {error && <div className="err" role="alert">{error}</div>}
            <div className="foot">
              <div className="sum">已选 <b>{bytes(selBytes)}</b> · 核对后再确认移动</div>
              <button className="cta" data-sfx disabled={!sel.length || busy} onClick={preview}>{busy ? '核对中…' : '核对清单'}</button>
            </div>
          </section>
        )}
        {page === 'projects' && (
          <section className="view on" data-testid="projects">
            <h1>项目</h1>
            <details className="note">
              <summary>清理记录 · {history.length} 项</summary>
              {historyError && <div className="err" role="alert">{historyError}</div>}
              {receiptList(history, true)}
            </details>
            {error && <div className="err" role="alert">{error}</div>}
            <p className="sub">按项目查看 AI 工具的会话占用了多少磁盘空间。</p>
            <div className="panel" style={{ marginTop: 18 }}>
              {projects.length ? projects.map((p, i) => (
                <div className="item" key={p.id} style={{ '--i': i } as CSSProperties}>
                  <Gi id="i-folder" tone="cyan" size="sm" />
                  <div className="m"><b>{p.name}</b><span title={p.root}>{p.root}</span><span>{[...p.sources].join(' · ')}</span></div>
                  <span className="stack">{[...p.sources].map((s) => <Agent key={s} name={s} size={22} />)}</span>
                  <em>{bytes(p.size)}</em>
                </div>
              )) : <div className="empty">扫描后会在这里列出项目。</div>}
            </div>
          </section>
        )}
        {page === 'guard' && (
          <section className="view on" data-testid="guard">
            <h1>守护</h1><p className="sub">在后台提醒你，不会擅自删除任何文件。</p>
            <div className="panel" style={{ marginTop: 18 }}>
              <div className="switch-row">
                <div className="m"><b>关闭窗口后继续在菜单栏运行</b><span>仅检查和提醒，所有清理仍需你确认</span></div>
                <button className={'tg' + (snap?.background ? ' on' : '')} role="switch" aria-checked={!!snap?.background} aria-label="后台运行"
                  onClick={async () => { try { const r = await api.setBackground(!snap?.background); setSnap((s) => (s ? { ...s, background: r.background } : ({ background: r.background } as Snapshot))) } catch (e) { setError(String(e)) } }} />
              </div>
              <div className="switch-row">
                <div className="m"><b>界面音效</b><span>扫描、完成和清理时的轻柔提示音</span></div>
                <button className={'tg' + (sound ? ' on' : '')} data-sfx role="switch" aria-checked={sound} aria-label="界面音效" onClick={() => setSound(!sound)} />
              </div>
              <h2 className="scope-title">检查范围</h2>
              <p className="sub">点击工具可整组切换，也可以单独选择项目、缓存或日志。{phase === 'result' && '更改范围后需要重新扫描。'}</p>
              {snap?.dockerAvailable && <div className="switch-row">
                <Agent name="Docker" size={36} />
                <div className="m"><b>Docker 本地占用</b><span>只在本窗口扫描。删除需逐项确认且不可撤销，卷只读</span></div>
                <button className={'tg' + (docker.enabled ? ' on' : '')} role="switch" aria-checked={docker.enabled}
                  aria-label="Docker 本地占用" disabled={busy} onClick={toggleDocker} />
              </div>}
              <ScopePicker sources={agents} scope={scope} setScope={updateScope} />
            </div>
            {error && <div className="err" role="alert">{error}</div>}
          </section>
        )}
      </main>
      <div className={'toast' + (toast ? ' on' : '')} role="status">{toast}</div>
    </Shell>
  )
}
