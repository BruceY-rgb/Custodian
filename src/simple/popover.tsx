// Menu-bar popover: the glance view. It answers three questions in order:
// is anything worth tidying, what are my agents using, and can I act right now.
import { useEffect, useMemo, useRef, useState, type CSSProperties, type MouseEvent } from 'react'
import { createRoot } from 'react-dom/client'
import { invoke } from '@tauri-apps/api/core'
import { api, demo, scopeOf, type Item, type ProjectReceipt, type ScanProgress, type Workspace } from './api'
import { bytes, diskUsage, memory, type SessionRow } from '../workspace-model'
import { setSound, sfx, useSound } from './sound'
import './simple.css'
import './design.css'
import './popover.css'

const AGENTS = ['Claude Code', 'Codex'] as const
const SEG = [
  { key: '构建产物', label: '构建产物', color: '#5cf2c4' },
  { key: '闲置工作树', label: '闲置工作树', color: '#4cc9f0' },
  { key: '旧', label: '旧安装包与缓存', color: '#ffcf6b' },
]
const seg = (i: Item) => (i.kind === '构建产物' ? 0 : i.kind === '闲置工作树' ? 1 : 2)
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

type Stage = 'idle' | 'scanning' | 'ready' | 'clean' | 'confirm' | 'working' | 'done'

function Popover() {
  const [ws, setWs] = useState<Workspace>()
  const [stage, setStage] = useState<Stage>('idle')
  const [progress, setProgress] = useState<ScanProgress>()
  const [receipts, setReceipts] = useState<ProjectReceipt[]>([])
  const [error, setError] = useState('')
  const [toast, setToast] = useState('')
  const [background, setBackground] = useState(true)
  const sound = useSound()
  const scanId = useRef('')
  const busy = useRef(false)

  const scan = ws?.scans[0]
  const rec = ws?.recommendations
  const items = rec?.items ?? []
  const picked = useMemo(() => items.filter((i) => i.selectable && i.suggested !== false), [items])
  const pickedBytes = picked.reduce((n, i) => n + i.bytes, 0)

  useEffect(() => {
    api.load().then((w) => {
      setWs(w)
      if (w.recommendations) setStage(w.recommendations.items.some((i) => i.suggested !== false) ? 'ready' : 'clean')
      else if (w.scans.length) setStage('idle')
    }, (e) => setError(String(e)))
    api.snapshot().then((s) => s && setBackground(s.background), () => undefined)
  }, [])

  const flash = (t: string) => { setToast(t); window.setTimeout(() => setToast(''), 2600) }

  async function startScan() {
    if (busy.current) return
    busy.current = true
    setError(''); setProgress(undefined); setStage('scanning'); sfx.start()
    scanId.current = crypto.randomUUID()
    try {
      const w = await api.scan(scopeOf(ws), scanId.current, (p) => { setProgress((x) => ({ ...x, ...p })); sfx.tick(p.stage === 'projects' ? 0.7 : 0.2) })
      setWs(w)
      const ok = !w.recommendationError && w.recommendations?.items.some((i) => i.selectable && i.suggested !== false)
      setStage(ok ? 'ready' : 'clean')
      if (w.recommendationError) { setError(w.recommendationError); sfx.error() } else sfx.found()
    } catch (e) {
      setStage('idle'); setError(String(e)); sfx.error()
    } finally { busy.current = false }
  }
  async function stop() { try { await api.stop(scanId.current) } catch { /* keep scanning state until it ends */ } }
  async function clean() {
    if (busy.current || !rec || !picked.length) return
    busy.current = true
    setStage('working'); setError('')
    try {
      const plan = await api.preview(rec.id, picked.map((i) => i.id))
      // The preview has to be exactly what was shown, or nothing moves.
      const same = plan.id && plan.items.length === picked.length && plan.bytes === pickedBytes &&
        plan.items.every((p) => picked.some((s) => s.id === p.id && s.path === p.path && s.root === p.root && s.bytes === p.bytes))
      if (!same) throw new Error('核对结果与所选文件不一致，请重新扫描')
      sfx.clean()
      setReceipts(await api.execute(plan.id, picked))
      setWs((w) => w && { ...w, recommendations: undefined })
      setStage('done')
    } catch (e) {
      sfx.error(); setError(String(e) + '。没有确认到文件被移动。'); setStage('ready')
    } finally { busy.current = false }
  }
  async function undo() {
    const list = receipts.filter((r) => r.canRestore)
    sfx.undo()
    let failed = 0
    for (const r of list) { try { await api.restore(r.id) } catch { failed++ } }
    if (failed) { setError(failed + ' 项未能恢复，原路径可能已被占用。'); return }
    setReceipts([]); setStage('idle'); flash('已恢复 ' + list.length + ' 项')
  }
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
      if (busy.current) return
      api.load().then((w) => setWs((prev) => ({ ...w, recommendations: w.recommendations ?? prev?.recommendations })), () => undefined)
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
  const services = (rec?.observed ?? []).filter((o) => o.ports?.length).length
  const moved = receipts.filter((r) => r.canRestore)
  const movedBytes = moved.reduce((n, r) => n + r.bytes, 0)
  const top = [...picked].sort((a, b) => b.bytes - a.bytes)[0]
  const parts = SEG.map((_, k) => items.filter((i) => seg(i) === k).reduce((n, i) => n + i.bytes, 0))
  const partTotal = parts.reduce((a, b) => a + b, 0) || 1
  const big = useCount(stage === 'done' ? movedBytes : pickedBytes)
  const disk = useCount(totalDisk)

  const tone = stage === 'ready' || stage === 'confirm' ? 'warm' : stage === 'scanning' || stage === 'working' ? 'scan' : stage === 'done' ? 'done' : 'ok'
  const headline = { idle: ['尚未检查', '点击扫描，看看有多少空间可以找回'], scanning: ['正在扫描…', progress?.stage === 'projects' ? '正在查找构建产物和旧文件' : '正在读取会话'], ready: ['可以整理', rec?.protected ? '已保留 ' + rec.protected + ' 项仍在使用的内容' : '以下内容可安全移入废纸篓'], confirm: ['确认清理', '只会移入废纸篓，可随时恢复'], working: ['正在移动…', '请稍候'], clean: ['状态良好', '没有需要整理的文件'], done: ['已整理完成', '清空废纸篓后空间才会释放'] }[stage]

  return (
    <div className="win pop" data-phase={tone === 'warm' ? 'done' : tone === 'scan' ? 'scan' : tone === 'done' ? 'result' : 'home'}>
      <div className="aurora" aria-hidden="true"><i /><i /><i /></div>
      <div className="grain" aria-hidden="true" />
      <div className="pop-in">
        <header className="ph">
          <img className="brand" alt="Custodian" src="/logo.png" width={46} height={46} draggable={false} />
          <div className="ph-t">
            <h1>AI 开发空间：<span className={'st ' + tone}>{headline[0]}</span></h1>
            <p>{headline[1]}</p>
          </div>
        </header>

        {/* 1. The one thing worth acting on */}
        <section className="hero-card" data-stage={stage}>
          {(stage === 'ready' || stage === 'confirm' || stage === 'working') && (
            <>
              <div className="hc-top">
                <div>
                  <div className="num">{bytes(big)}</div>
                  <div className="cap">可整理 · 共 {picked.length} 项已为你勾选</div>
                </div>
                {stage === 'ready' && <button className="go" data-sfx onClick={() => { sfx.select(true); setStage('confirm') }}>清理</button>}
                {stage === 'working' && <div className="spinner" aria-label="处理中" />}
              </div>
              <div className="bar3" aria-hidden="true">{parts.map((p, k) => <i key={k} style={{ flex: p, background: SEG[k].color }} />)}</div>
              <ul className="legend">
                {SEG.map((s, k) => parts[k] > 0 && <li key={s.key}><i style={{ background: s.color }} />{s.label}<b>{bytes(parts[k])}</b></li>)}
              </ul>
              {stage === 'confirm' && (
                <div className="confirm">
                  <span>确认将 <b>{bytes(pickedBytes)}</b> 移入废纸篓？</span>
                  <button className="ghost sm" onClick={() => setStage('ready')}>取消</button>
                  <button className="cta sm" data-sfx onClick={clean}>移入废纸篓</button>
                </div>
              )}
            </>
          )}
          {stage === 'idle' && (
            <div className="hc-idle">
              <button className="orb-sm" data-sfx onClick={startScan} aria-label="开始扫描"><span /><b>扫描</b></button>
              <div><div className="cap2">上次扫描 {scan ? ago(scan.at) : '从未'}</div><div className="cap">只读取，不会移动任何文件</div></div>
            </div>
          )}
          {stage === 'scanning' && (
            <div className="hc-scan">
              <div className="scanbar"><i style={{ width: (progress?.stage === 'projects' ? 62 : progress?.stage === 'processes' ? 38 : 14) + '%' }} /></div>
              <div className="row2"><span>{progress?.bytes ? '已发现 ' + bytes(progress.bytes) : '准备中…'}</span><button className="link" onClick={stop}>停止</button></div>
            </div>
          )}
          {stage === 'clean' && (
            <div className="hc-idle">
              <div className="okmark"><svg viewBox="0 0 24 24" fill="none" strokeWidth="2.4" strokeLinecap="round" strokeLinejoin="round"><path className="draw" d="m5 12 5 5 9-10" /></svg></div>
              <div><div className="cap2">很干净</div><div className="cap">{rec?.protected ? '已保留 ' + rec.protected + ' 项仍在使用的内容' : '没有发现可以安全清理的文件'}</div></div>
              <button className="link" onClick={startScan}>重新扫描</button>
            </div>
          )}
          {stage === 'done' && (
            <div className="hc-done">
              <div><div className="num">{bytes(big)}</div><div className="cap">已移入废纸篓 · {moved.length} 项</div></div>
              <div className="btns"><button className="ghost sm" data-sfx onClick={undo}>撤销</button><button className="cta sm" onClick={() => { setReceipts([]); setStage('idle') }}>完成</button></div>
            </div>
          )}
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
            <div className="t-sub">{services ? services + ' 个服务在监听端口' : '无运行中的服务'}</div>
          </div>
        </section>

        {/* 4. Where to look next */}
        {top && stage !== 'done' && (
          <section className="reco">
            <h3>今日建议</h3>
            <button className="reco-card" onClick={() => openMain('空间清理', 'smart')}>
              <div className="gi mint lg"><svg><use href="#i-box" /></svg></div>
              <div className="rc-m">
                <b>{top.project ? top.project + ' · ' : ''}{top.path}</b>
                <span>{top.kind}可安全移除，约 {bytes(top.bytes)}</span>
              </div>
              <em>查看 ›</em>
            </button>
          </section>
        )}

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
