// Menu-bar popover: the glance view. It answers three questions in order:
// is anything worth tidying, what are my agents using, and can I act right now.
import { useEffect, useRef, useState, type CSSProperties, type MouseEvent } from 'react'
import { createRoot } from 'react-dom/client'
import { invoke } from '@tauri-apps/api/core'
import { api, demo, type Workspace } from './api'
import { bytes, diskUsage, memory, type SessionRow } from '../workspace-model'
import { setSound, useSound } from './sound'
import './simple.css'
import './design.css'
import './popover.css'

const AGENTS = ['Claude Code', 'Codex'] as const
const ago = (at?: number | null) => {
  if (!at) return '从未'
  const m = Math.max(0, Math.round((Date.now() - at) / 60000))
  return m < 1 ? '刚刚' : m < 60 ? m + ' 分钟前' : m < 1440 ? Math.round(m / 60) + ' 小时前' : Math.round(m / 1440) + ' 天前'
}
function useCount(target: number, ms = 800) {
  const [v, setV] = useState(0)
  const from = useRef(0)
  useEffect(() => {
    if (matchMedia('(prefers-reduced-motion: reduce)').matches) { setV(target); from.current = target; return }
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
const AGENT_ART: Record<string, [string, string]> = {
  Codex: ['codex', '/agents/codex.png'],
  'Claude Code': ['claude', '/agents/claude.svg'],
  'Gemini CLI': ['gemini', '/agents/gemini.png'],
}
function Agent({ name, size }: { name: string; size: number }) {
  const [cls, src] = AGENT_ART[name] ?? AGENT_ART['Claude Code']
  return (
    <span className={'agent ' + cls} style={{ width: size, height: size }}>
      <img alt="" src={src} draggable={false} />
    </span>
  )
}
function tilt(e: MouseEvent<HTMLElement>) {
  const r = e.currentTarget.getBoundingClientRect(), s = e.currentTarget.style
  const x = (e.clientX - r.left) / r.width, y = (e.clientY - r.top) / r.height
  s.setProperty('--mx', x * 100 + '%'); s.setProperty('--my', y * 100 + '%')
  s.setProperty('--ry', (x - 0.5) * 6 + 'deg'); s.setProperty('--rx', (0.5 - y) * 6 + 'deg')
}
function flat(e: MouseEvent<HTMLElement>) {
  e.currentTarget.style.setProperty('--rx', '0deg'); e.currentTarget.style.setProperty('--ry', '0deg')
}

function Popover() {
  const [ws, setWs] = useState<Workspace>()
  const [error, setError] = useState('')
  const [toast, setToast] = useState('')
  const [background, setBackground] = useState(true)
  const sound = useSound()
  const scan = ws?.scans[0]

  useEffect(() => {
    api.load().then((w) => {
      setWs(w)
    }, (e) => setError(String(e)))
    api.snapshot().then((s) => s && setBackground(s.background), () => undefined)
  }, [])

  const flash = (t: string) => { setToast(t); window.setTimeout(() => setToast(''), 2600) }

  // The popover only glances. Anything bigger is a hand-off to the main window,
  // which reads the page from shared storage (same origin, so it also sees changes
  // made while it is already open).
  function openMain(label: string, page = 'smart') {
    if (demo) {
      flash('在 Custodian 主窗口打开：' + label)
      window.setTimeout(() => { location.hash = ''; location.reload() }, 700)
      return
    }
    localStorage.setItem('custodian.goto', page + ':' + Date.now())
    void invoke('open_main').catch((e) => setError(String(e)))
  }
  // Reload facts each time the popover is shown, so it never greets with stale numbers.
  useEffect(() => {
    if (demo) return
    const refresh = () => {
      api.load().then(setWs, () => undefined)
      api.snapshot().then((s) => s && setBackground(s.background), () => undefined)
    }
    const esc = (e: KeyboardEvent) => { if (e.key === 'Escape') void invoke('hide_popover') }
    window.addEventListener('focus', refresh)
    window.addEventListener('keydown', esc)
    return () => { window.removeEventListener('focus', refresh); window.removeEventListener('keydown', esc) }
  }, [])
  // The native window is as tall as the content, and follows it as states change.
  useEffect(() => {
    if (demo) return
    const stage = document.querySelector('.stage')
    if (!stage) return
    const fit = () => void invoke('fit_popover', { height: Math.ceil(stage.getBoundingClientRect().height) }).catch(() => undefined)
    const ro = new ResizeObserver(fit)
    ro.observe(stage)
    fit()
    return () => ro.disconnect()
  }, [])

  const rows = scan?.rows ?? []
  const per = AGENTS.map((name) => {
    const r = rows.filter((x: SessionRow) => x.source === name)
    const mem = r.reduce((n, x) => n + (memory(x).value ?? 0), 0)
    return { name, sessions: r.length, disk: r.reduce((n, x) => n + diskUsage(x), 0), mem, running: r.filter((x) => (memory(x).value ?? 0) > 0).length, last: r.reduce((m, x) => Math.max(m, x.at ?? 0), 0) }
  })
  const totalDisk = per.reduce((n, a) => n + a.disk, 0)
  const disk = useCount(totalDisk)

  return (
    <div className="win pop" data-phase="home">
      <div className="aurora" aria-hidden="true"><i /><i /><i /></div>
      <div className="grain" aria-hidden="true" />
      <div className="pop-in">
        <header className="ph">
          <img className="brand" alt="Custodian" src="/logo.png" width={46} height={46} draggable={false} />
          <div className="ph-t">
            <h1>AI 开发空间</h1>
            <p>在主窗口扫描、核对与恢复</p>
          </div>
        </header>

        {/* 1. The one thing worth acting on */}
        <section className="hero-card" data-stage="idle">
          <div className="hc-idle">
            <button className="orb-sm" data-sfx onClick={() => openMain('扫描')} aria-label="在主窗口查看扫描"><span /><b>扫描</b></button>
            <div><div className="cap2">上次扫描 {scan ? ago(scan.at) : '从未'}</div><div className="cap">在主窗口查看范围和候选</div></div>
          </div>
        </section>
        {error && <div className="err" role="alert">{error}</div>}

        {/* 2. Who is using what */}
        <section className="grid2">
          {per.map((a, i) => (
            <button key={a.name} className="tile" style={{ '--i': i } as CSSProperties} onMouseMove={tilt} onMouseLeave={flat} onClick={() => openMain('项目 · ' + a.name, 'projects')}>
              <div className="t-head"><Agent name={a.name} size={34} />{a.running > 0 && <span className="live" title="有会话在运行"><i />运行中</span>}</div>
              <div className="t-name">{a.name}</div>
              <div className="t-val">{a.sessions ? bytes(a.disk) : '—'}</div>
              <div className="t-sub">{a.sessions ? a.sessions + ' 个会话 · ' + ago(a.last) : '尚无数据'}</div>
              <div className="meter"><i style={{ width: (totalDisk ? (a.disk / totalDisk) * 100 : 0) + '%' }} /></div>
              {a.mem > 0 && <div className="t-sub mem">占用内存 {bytes(a.mem)}</div>}
            </button>
          ))}
        </section>

        {/* 3. What is on right now */}
        <section className="grid2 small">
          <button className="tile flat" onClick={() => openMain('项目', 'projects')}>
            <div className="t-label">AI 工具总占用</div>
            <div className="t-val sm">{scan ? bytes(disk) : '—'}</div>
            <div className="t-sub">{scan ? rows.length + ' 个会话 · ' + new Set(rows.map((r) => r.projectName || r.cwd)).size + ' 个项目' : '扫描后显示'}</div>
          </button>
          <div className="tile flat static">
            <div className="t-label">后台守护</div>
            <div className="guard">
              <button className={'tg' + (background ? ' on' : '')} role="switch" aria-checked={background} aria-label="后台守护" onClick={async () => { const r = await api.setBackground(!background); setBackground(r.background) }} />
              <span>{background ? '已开启，仅提醒' : '已关闭'}</span>
            </div>
            <div className="t-sub">在主窗口查看检查范围</div>
          </div>
        </section>

        <footer className="pf">
          <button className="ico-btn" aria-label={sound ? '关闭音效' : '开启音效'} aria-pressed={sound} data-sfx onClick={() => setSound(!sound)}>
            <svg width="18" height="18"><use href={sound ? '#i-sound' : '#i-mute'} /></svg>
          </button>
          <button className="open" onClick={() => openMain('主窗口')}>打开 Custodian</button>
          <button className="ico-btn" aria-label="设置" onClick={() => openMain('守护', 'guard')}><svg width="18" height="18"><use href="#i-shield" /></svg></button>
        </footer>
      </div>
      <div className={'toast' + (toast ? ' on' : '')} role="status">{toast}</div>
    </div>
  )
}

function Sprites() {
  return (
    <svg width="0" height="0" style={{ position: 'absolute' }} aria-hidden="true">
      <defs>
        {[
          ['i-box', <><path d="m21 8-9-5-9 5 9 5z" /><path d="M3 8v8l9 5 9-5V8" /><path d="M12 13v8" /></>],
          ['i-shield', <><path d="M12 3 5 6v6c0 4.5 3 7.5 7 9 4-1.5 7-4.5 7-9V6z" /><path d="m9 12 2 2 4-4" /></>],
          ['i-sound', <><path d="M4 9v6h4l5 4V5L8 9z" /><path d="M16.5 8.5a5 5 0 0 1 0 7M19 6a8.5 8.5 0 0 1 0 12" /></>],
          ['i-mute', <><path d="M4 9v6h4l5 4V5L8 9z" /><path d="m17 9 5 6M22 9l-5 6" /></>],
        ].map(([id, body]) => (
          <symbol key={id as string} id={id as string} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round">{body as React.ReactNode}</symbol>
        ))}
      </defs>
    </svg>
  )
}

export function mountPopover() {
  document.documentElement.classList.add('popover-mode')
  createRoot(document.getElementById('root')!).render(
    <div className={demo ? 'stage' : 'stage native'}>
      <Sprites />
      {demo && <div className="fake-bar"><span>Custodian</span><i /></div>}
      <Popover />
    </div>,
  )
}
mountPopover()
