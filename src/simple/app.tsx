import { useEffect, useMemo, useRef, useState, type CSSProperties, type MouseEvent, type ReactNode } from 'react'
import { api, demo, scopeOf, type Item, type Plan, type ProjectReceipt, type ScanProgress, type Snapshot, type Workspace } from './api'
import { bytes, diskUsage, project } from '../workspace-model'
import { setSound, sfx, useSound } from './sound'
import './simple.css'
import './design.css'

type Page = 'smart' | 'clean' | 'projects' | 'guard'
type Phase = 'home' | 'scanning' | 'result' | 'done'

const GROUPS = [
  { key: 'build', name: '构建产物', icon: 'i-box', tone: 'mint', kinds: ['构建产物'], desc: '由构建工具生成，代码不受影响。下次构建会自动重新生成。', short: 'Cargo target、.next 等可重新生成的文件' },
  { key: 'deps', name: '依赖目录', icon: 'i-pkg', tone: 'amber', kinds: ['依赖目录'], desc: 'npm 安装的 node_modules，锁文件已提交且与安装内容一致、超过 7 天未用。移入废纸篓，需要时 npm ci 重装（要联网）。', short: '可由锁文件重新安装的 node_modules' },
  { key: 'tree', name: '闲置工作树', icon: 'i-branch', tone: 'cyan', kinds: ['闲置工作树'], desc: 'Agent 创建、超过 7 天未用、没有改动且提交都已推送。由你勾选。', short: '超过 7 天未用、没有未提交改动的 Agent 副本' },
  { key: 'old', name: '旧安装包与缓存', icon: 'i-pkg', tone: 'amber', kinds: ['旧安装包', '编译缓存'], desc: '已被新版本取代的安装包和可重新创建的编译缓存。', short: '已被新版本取代的安装包、编译缓存' },
] as const
const groupOf = (i: Item) => GROUPS.find((g) => (g.kinds as readonly string[]).includes(i.kind)) ?? GROUPS.find((g) => g.key === 'old')!
const key = 'custodian.onboarded'
const reduced = () => matchMedia('(prefers-reduced-motion: reduce)').matches

const Icon = ({ id, size }: { id: string; size?: number }) => (
  <svg width={size} height={size}><use href={'#' + id} /></svg>
)
/** A glossy glass tile in the manner of a macOS app icon. */
const Gi = ({ id, tone, size }: { id: string; tone: string; size?: 'lg' | 'sm' }) => (
  <div className={'gi ' + tone + (size ? ' ' + size : '')}><Icon id={id} /></div>
)
/** The product's own mark for an agent, from the bundled icon files. */
function Agent({ name, size = 40, ring }: { name: string; size?: number; ring?: boolean }) {
  const codex = name === 'Codex'
  return (
    <span className={'agent' + (codex ? ' codex' : ' claude') + (ring ? ' ring' : '')} style={{ width: size, height: size }} title={name}>
      <img alt="" src={codex ? '/agents/codex.png' : '/agents/claude.svg'} draggable={false} />
    </span>
  )
}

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
      {children}
    </div>
  )
}

function Onboarding({ sources, scope, setScope, done }: { sources: { name: string; path: string }[]; scope: string[]; setScope: (s: string[]) => void; done: () => void }) {
  const [step, setStep] = useState(0)
  const toggle = (n: string) => { sfx.select(!scope.includes(n)); setScope(scope.includes(n) ? scope.filter((x) => x !== n) : [...scope, n]) }
  return (
    <div className="ob" data-testid="onboarding">
      {step === 0 && (
        <div className="slide on">
          <div className="hero">
            <Agent name="Claude Code" size={64} ring />
            <div className="logo"><svg viewBox="0 0 24 24" fill="none" strokeWidth="1.8" strokeLinecap="round"><use href="#i-broom" /></svg></div>
            <Agent name="Codex" size={64} ring />
          </div>
          <h1>让 AI 开发不再吃掉你的磁盘</h1>
          <p className="sub">Codex、Claude Code 会留下大量构建产物、旧工作树和缓存。Custodian 帮你找出来，一键清理。</p>
          <div className="safe">
            <div><b>只移入废纸篓</b>随时可恢复</div>
            <div><b>先看再清</b>每一项都能核对</div>
            <div><b>不碰源码</b>会话历史默认保留</div>
          </div>
          <div className="acts"><button className="cta" onClick={() => setStep(1)}>继续</button></div>
        </div>
      )}
      {step === 1 && (
        <div className="slide on">
          <h1>我们要看哪里？</h1>
          <p className="sub">只读取本机的项目目录与会话索引，不上传任何内容。之后可在「守护」中修改。</p>
          <div className="src">
            {sources.map((s) => (
              <button key={s.name} data-sfx className="row glass" onClick={() => toggle(s.name)} aria-pressed={scope.includes(s.name)}>
                <Agent name={s.name} size={40} />
                <div className="m"><b>{s.name}</b><span>{s.path}</span></div>
                <div className={'ck' + (scope.includes(s.name) ? ' on' : '')} />
              </button>
            ))}
          </div>
          <div className="acts">
            <button className="ghost" onClick={() => setStep(0)}>返回</button>
            <button className="cta" disabled={!scope.length} onClick={() => setStep(2)}>授权并继续</button>
          </div>
        </div>
      )}
      {step === 2 && (
        <div className="slide on">
          <div className="logo big"><svg className="draw" viewBox="0 0 24 24" fill="none" strokeWidth="2.2" strokeLinecap="round" strokeLinejoin="round"><path d="m5 12 5 5 9-10" /></svg></div>
          <h1>准备就绪</h1>
          <p className="sub">点一下「扫描」，你会看到可以释放多少空间。在你确认之前，不会移动任何文件。</p>
          <p className="hint" style={{ maxWidth: 420, lineHeight: 1.6 }}>首次读取项目文件夹时，macOS 可能请求访问「桌面」「文稿」等位置。选择「允许」即可，只需这一次。</p>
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

function Scanning({ progress, stop, stopping }: { progress?: ScanProgress; stop: () => void; stopping: boolean }) {
  const base = { sessions: 8, processes: 35, projects: 50 }[progress?.stage ?? 'sessions']
  const pct = Math.min(96, base + (progress?.stage === 'projects' ? Math.min(45, (progress.checked ?? 0) * 3) : 0))
  const found = useCountUp(progress?.bytes ?? 0, 600)
  const log = stopping ? '正在停止…' : progress?.stage === 'projects' ? '正在查找构建产物和旧文件…' : progress?.stage === 'processes' ? '正在确认没有程序占用…' : '正在读取 ' + (progress?.source ?? 'Agent') + ' 会话…'
  return (
    <section className="view center on" data-testid="scanning">
      <h2>正在扫描…</h2>
      <div className="ring">
        <div className="bits" aria-hidden="true">{BITS.map((s, i) => <i key={i} style={s} />)}</div>
        <div className="orbit" aria-hidden="true">
          <span style={{ '--r': '0deg' } as CSSProperties}><Agent name="Claude Code" size={34} ring /></span>
          <span style={{ '--r': '180deg' } as CSSProperties}><Agent name="Codex" size={34} ring /></span>
        </div>
        <svg viewBox="0 0 100 100"><circle className="t" cx="50" cy="50" r="44" /><circle className="p" cx="50" cy="50" r="44" strokeDasharray="276.46" strokeDashoffset={276.46 * (1 - pct / 100)} /></svg>
        <div className="in"><b>{progress?.bytes ? bytes(found) : '—'}</b><span>已发现可清理</span></div>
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
  const [cat, setCat] = useState<string>('build')
  const [scope, setScope] = useState<string[]>([])
  const [progress, setProgress] = useState<ScanProgress>()
  const [stopping, setStopping] = useState(false)
  const [error, setError] = useState('')
  const [chosen, setChosen] = useState<Set<string>>(new Set())
  const [receipts, setReceipts] = useState<ProjectReceipt[]>([])
  const [busy, setBusy] = useState(false)
  const [toast, setToast] = useState('')
  const sound = useSound()
  const scanId = useRef('')
  const lock = useRef(false)
  const stopped = useRef(false)

  const rec = ws?.recommendations
  const items = rec?.items ?? []
  const scan0 = ws?.scans[0]

  function flash(t: string) {
    setToast(t)
    window.setTimeout(() => setToast(''), 2600)
  }
  function adopt(w: Workspace) {
    setWs(w)
    // Only items marked suggested start selected. Opt-in items stay the user's call.
    setChosen(new Set((w.recommendations?.items ?? []).filter((i) => i.selectable && i.suggested !== false).map((i) => i.id)))
  }
  // The tray popover hands off here through shared storage.
  useEffect(() => {
    const take = () => {
      const v = localStorage.getItem('custodian.goto')
      if (!v) return
      localStorage.removeItem('custodian.goto')
      const p = v.split(':')[0] as Page
      if (p === 'projects' || p === 'guard' || p === 'smart') { setPage(p); if (p === 'smart') setPhase((x) => (x === 'scanning' || x === 'result' || x === 'done' ? x : 'home')) }
    }
    take()
    window.addEventListener('storage', take)
    window.addEventListener('focus', take)
    return () => { window.removeEventListener('storage', take); window.removeEventListener('focus', take) }
  }, [])
  useEffect(() => {
    api.load().then((w) => {
      setWs(w)
      const names = scopeOf(w)
      setScope(w.scans[0]?.scope.filter((n) => names.includes(n)) ?? names)
      if (w.scans.length) setOnboarded(true)
    }, (e) => setError(String(e)))
    api.snapshot().then(setSnap, () => undefined)
  }, [])

  async function startScan() {
    if (lock.current) return
    lock.current = true
    stopped.current = false
    setError('')
    setStopping(false)
    setProgress(undefined)
    setPhase('scanning')
    setPage('smart')
    sfx.start()
    scanId.current = crypto.randomUUID()
    try {
      const w = await api.scan(scope.length ? scope : scopeOf(ws), scanId.current, (p) => {
        setProgress((prev) => ({ ...prev, ...p }))
        sfx.tick(p.stage === 'sessions' ? 0.1 : p.stage === 'processes' ? 0.4 : Math.min(1, 0.5 + (p.checked ?? 0) / 20))
      })
      if (stopped.current) {
        setPhase('home')
        flash('已停止扫描，没有移动任何文件。')
      } else if (w.recommendationError) {
        adopt(w)
        setPhase('home')
        setError(w.recommendationError)
        sfx.error()
      } else {
        adopt(w)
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
  async function stopScan() {
    stopped.current = true
    setStopping(true)
    try { await api.stop(scanId.current) } catch (e) { setError(String(e)); stopped.current = false; setStopping(false) }
  }

  const sel = useMemo(() => items.filter((i) => chosen.has(i.id)), [items, chosen])
  const selBytes = sel.reduce((n, i) => n + i.bytes, 0)
  const groups = GROUPS.map((g) => {
    const rows = items.filter((i) => groupOf(i).key === g.key)
    const picked = rows.filter((r) => chosen.has(r.id))
    return { ...g, rows, picked, total: rows.reduce((n, r) => n + r.bytes, 0), pickedBytes: picked.reduce((n, r) => n + r.bytes, 0) }
  }).filter((g) => g.rows.length)

  function flip(id: string) {
    sfx.select(!chosen.has(id))
    setChosen((s) => { const n = new Set(s); n.has(id) ? n.delete(id) : n.add(id); return n })
  }
  async function run() {
    if (busy || !rec || !sel.length) return
    setBusy(true)
    setError('')
    try {
      const plan: Plan = await api.preview(rec.id, sel.map((i) => i.id))
      // The preview must describe exactly what the person picked.
      const same = plan.id && plan.items.length === sel.length && plan.bytes === selBytes &&
        plan.items.every((p) => sel.some((s) => s.id === p.id && s.path === p.path && s.root === p.root && s.bytes === p.bytes))
      if (!same) throw new Error('核对结果与所选文件不一致，请重新扫描')
      sfx.clean()
      const r = await api.execute(plan.id, sel)
      setReceipts(r)
      setPhase('done')
      setPage('smart')
      if (r.length !== sel.length) setError('部分结果未知，请在「项目」中查看清理记录。')
    } catch (e) {
      sfx.error()
      setError(String(e) + '。没有确认到文件被移动，请重新扫描。')
    } finally {
      setBusy(false)
    }
  }
  const movable = receipts.filter((r) => r.canRestore)
  const movedBytes = movable.reduce((n, r) => n + r.bytes, 0)
  async function undo() {
    setBusy(true)
    sfx.undo()
    let failed = 0
    for (const r of movable) {
      try { await api.restore(r.id) } catch { failed++ }
    }
    setBusy(false)
    if (failed) { setError(failed + ' 项未能恢复，原路径可能已被占用。'); sfx.error(); return }
    flash('已恢复全部 ' + movable.length + ' 项')
    finish()
  }
  function finish() {
    // The inventory is stale once files moved, so start from a fresh scan.
    setWs((w) => w && { ...w, recommendations: undefined })
    setReceipts([])
    setPhase('home')
    setError('')
  }

  const projects = useMemo(() => {
    const map = new Map<string, { name: string; sources: Set<string>; size: number }>()
    for (const r of scan0?.rows ?? []) {
      const n = project(r)
      const e = map.get(n) ?? { name: n, sources: new Set<string>(), size: 0 }
      e.sources.add(r.source)
      e.size += diskUsage(r)
      map.set(n, e)
    }
    return [...map.values()].sort((a, b) => b.size - a.size)
  }, [scan0])

  // An empty inventory has nothing to review, so the review page stays closed.
  const canClean = !!rec && items.length > 0 && phase === 'result'
  const total = useCountUp(rec?.bytes ?? 0, 1100)
  const freed = useCountUp(phase === 'done' ? movedBytes : 0, 1300)
  const agents = ws?.sources.filter((s) => scopeOf(ws).includes(s.name)) ?? []
  const tint = !onboarded ? 'intro' : page !== 'smart' ? 'home' : phase === 'home' ? 'home' : phase === 'scanning' ? 'scan' : phase

  if (!onboarded)
    return (
      <Shell phase="intro">
        <Onboarding sources={agents} scope={scope} setScope={setScope} done={() => { localStorage.setItem(key, '1'); setOnboarded(true) }} />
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
          <button key={p} className={'nav' + (page === p ? ' on' : '')} data-tip={label} aria-label={label} aria-current={page === p} disabled={!enabled}
            onClick={() => setPage(p)}>
            <Gi id={icon} tone={tone} />
            {p === 'clean' && canClean && selBytes > 0 && <span className="n" aria-label={'可清理 ' + bytes(selBytes)} />}
          </button>
        ))}
        <div className="sp" />
        <div className="agents" aria-label="已授权的 Agent">
          {agents.map((s) => (
            <button key={s.name} className={'ag' + (scope.includes(s.name) ? ' live' : '')} data-tip={s.name + (scope.includes(s.name) ? ' · 已检查' : ' · 未启用')} onClick={() => setPage('guard')}>
              <Agent name={s.name} size={34} />
            </button>
          ))}
        </div>
        <button className="nav snd" data-sfx data-tip={sound ? '关闭音效' : '开启音效'} aria-label={sound ? '关闭音效' : '开启音效'} aria-pressed={sound} onClick={() => setSound(!sound)}>
          <Icon id={sound ? 'i-sound' : 'i-mute'} size={20} />
        </button>
      </aside>
      <main>
        {page === 'smart' && phase === 'home' && (
          <section className="view center on" data-testid="home">
            <h1>{scan0 ? '再扫描一次？' : '欢迎使用'}</h1>
            <p className="sub">{scan0 ? '上次扫描：' + new Date(scan0.at).toLocaleString('zh-CN', { hour12: false }) : '让我们看看有多少空间可以找回。'}</p>
            <div className="orb"><span className="spin" /><button data-sfx onClick={startScan}>扫描</button></div>
            <div className="chips">
              {agents.map((s) => (
                <span key={s.name} className={'chip' + (scope.includes(s.name) ? '' : ' off')}><Agent name={s.name} size={20} />{s.name}</span>
              ))}
            </div>
            <p className="hint">只检查已勾选来源留下的文件</p>
            {error && <div className="err" role="alert">{error}</div>}
          </section>
        )}
        {page === 'smart' && phase === 'scanning' && <Scanning progress={progress} stop={stopScan} stopping={stopping} />}
        {page === 'smart' && phase === 'result' && (
          <section className="view on" data-testid="result">
            {items.length ? (
              <>
                <h1>发现 <span className="grad">{bytes(total)}</span> 可以整理</h1>
                <p className="sub">已为你勾选安全的项目。点开卡片可以逐项查看。</p>
                <div className={'cards n' + groups.length}>
                  {groups.map((g, i) => (
                    <button key={g.key} className="card" style={{ '--i': i } as CSSProperties} onMouseMove={track} onMouseLeave={untrack} onClick={() => { setCat(g.key); setPage('clean') }}>
                      <Gi id={g.icon} tone={g.tone} size="lg" />
                      <h2>{g.name}</h2><p>{g.short}</p>
                      <div className="big">{bytes(g.pickedBytes)}</div>
                      <span className="link">已选 {g.picked.length}/{g.rows.length} 项 ›</span>
                    </button>
                  ))}
                </div>
                {error && <div className="err" role="alert">{error}</div>}
                <div className="runbar">
                  <button className="ghost" onClick={() => { setCat(groups[0].key); setPage('clean') }}>全部查看</button>
                  <button className="runbtn" data-sfx disabled={!sel.length || busy} onClick={run}>{busy ? '处理中' : '清理'}<small>{bytes(selBytes)}</small></button>
                  <span style={{ width: 84 }} />
                </div>
              </>
            ) : (
              <div className="center" style={{ flex: 1, display: 'flex', flexDirection: 'column', alignItems: 'center', justifyContent: 'center' }}>
                <div className="logo big"><svg className="draw" viewBox="0 0 24 24" fill="none" strokeWidth="2.2" strokeLinecap="round" strokeLinejoin="round"><path d="m5 12 5 5 9-10" /></svg></div>
                <h1>很干净</h1>
                <p className="sub">没有发现可以安全清理的文件。{rec?.protected ? '已保留 ' + rec.protected + ' 项仍在使用的内容。' : ''}</p>
                <button className="cta" style={{ marginTop: 20 }} onClick={() => setPhase('home')}>完成</button>
              </div>
            )}
          </section>
        )}
        {page === 'smart' && phase === 'done' && (
          <section className="view center on" data-testid="done">
            <div className="check">
              <div className="sparks" aria-hidden="true">{SPARKS.map((s, i) => <i key={i} style={s} />)}</div>
              <svg className="draw" viewBox="0 0 24 24" fill="none" strokeWidth="2.6" strokeLinecap="round" strokeLinejoin="round"><path d="m5 12 5 5 9-10" /></svg>
            </div>
            <h1>{movable.length ? <>已移入废纸篓 <span className="grad">{bytes(freed)}</span></> : '没有移动文件'}</h1>
            <p className="sub">{movable.length ? '清空废纸篓后，磁盘空间才会真正回到你手里。在那之前可以随时恢复。' : '没有确认到已移动的文件。'}</p>
            <div className="stats"><div><b>{movable.length}</b><span>已整理项目</span></div><div><b>0</b><span>源码被改动</span></div><div><b>可恢复</b><span>在废纸篓中</span></div></div>
            <div style={{ display: 'flex', gap: 10 }}>
              <button className="cta" onClick={finish}>完成</button>
              {movable.length > 0 && <button className="ghost" data-sfx disabled={busy} onClick={undo}>撤销</button>}
            </div>
            {error && <div className="err" role="alert">{error}</div>}
          </section>
        )}
        {page === 'clean' && rec && (
          <section className="view on" data-testid="review">
            <button className="back" onClick={() => setPage('smart')}><Icon id="i-chev" size={16} />返回概览</button>
            <h1>空间清理</h1>
            <div className="pane">
              <div className="list">
                {groups.map((g) => (
                  <button key={g.key} className={'row' + (g.key === cat ? ' on' : '')} onClick={() => setCat(g.key)}>
                    <Gi id={g.icon} tone={g.tone} size="sm" />
                    <div className="m"><b>{g.name}</b><span>{g.picked.length}/{g.rows.length} 项</span></div>
                    <em>{bytes(g.pickedBytes)}</em>
                  </button>
                ))}
              </div>
              <div className="panel">
                {groups.filter((g) => g.key === (groups.some((x) => x.key === cat) ? cat : groups[0].key)).map((g) => (
                  <div key={g.key}>
                    <header><h2>{g.name}</h2><p>{g.desc}</p></header>
                    {g.rows.map((i) => (
                      <button key={i.id} data-sfx className="item" disabled={!i.selectable} onClick={() => flip(i.id)} aria-pressed={chosen.has(i.id)}>
                        <div className={'ck' + (chosen.has(i.id) ? ' on' : '')} />
                        <div className="m">
                          <b>{i.project ? i.project + ' · ' : ''}{i.path}{i.suggested === false && <span className="tag">需你确认</span>}</b>
                          <span>{i.root}{i.branch ? ' · ' + i.branch : ''}</span>
                        </div>
                        <em>{bytes(i.bytes)}</em>
                      </button>
                    ))}
                  </div>
                ))}
              </div>
            </div>
            {error && <div className="err" role="alert">{error}</div>}
            <div className="foot">
              <div className="sum">已选 <b>{bytes(selBytes)}</b> · 将移入废纸篓，可随时恢复</div>
              <button className="cta" data-sfx disabled={!sel.length || busy} onClick={run}>{busy ? '处理中…' : '移入废纸篓'}</button>
            </div>
          </section>
        )}
        {page === 'projects' && (
          <section className="view on" data-testid="projects">
            <h1>项目</h1><p className="sub">按项目查看 AI 工具的会话占用了多少磁盘空间。</p>
            <div className="panel" style={{ marginTop: 18 }}>
              {projects.length ? projects.map((p, i) => (
                <div className="item" key={p.name} style={{ '--i': i } as CSSProperties}>
                  <Gi id="i-folder" tone="cyan" size="sm" />
                  <div className="m"><b>{p.name}</b><span>{[...p.sources].join(' · ')}</span></div>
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
              <div className="switch-row">
                <div className="m"><b>检查范围</b><span>{scope.length ? '' : '尚未选择'}</span>
                  <span className="chips left">{scope.map((n) => <span key={n} className="chip"><Agent name={n} size={20} />{n}</span>)}</span></div>
                <button className="ghost" style={{ padding: '6px 14px', color: 'var(--mint)' }} onClick={() => { localStorage.removeItem(key); setOnboarded(false) }}>修改</button>
              </div>
            </div>
            {error && <div className="err" role="alert">{error}</div>}
          </section>
        )}
      </main>
      <div className={'toast' + (toast ? ' on' : '')} role="status">{toast}</div>
    </Shell>
  )
}
