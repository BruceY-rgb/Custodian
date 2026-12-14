import { useState } from 'react'
import { command, type WatchStatus } from './bridge'
import { time } from './workspace-model'
import './project-watch.css'

export function ProjectWatch({
  watches,
  background,
  setBackground,
  refresh,
  open,
}: {
  watches: WatchStatus
  background: boolean
  setBackground: (value: boolean) => void
  refresh: (value: WatchStatus) => void
  open: (root: string) => void
}) {
  const [path, setPath] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  async function run(request: Parameters<typeof command>[0]) {
    if (busy) return
    setBusy(true)
    setError('')
    try {
      refresh(await command<WatchStatus>(request))
      if (request.action === 'watch_project') setPath('')
    } catch (e) {
      setError(String(e))
    } finally {
      setBusy(false)
    }
  }
  async function toggleBackground() {
    if (busy) return
    setError('')
    setBusy(true)
    try {
      const result = await command<{ background: boolean }>({
        action: 'set_background',
        enabled: !background,
      })
      setBackground(result.background)
    } catch (e) {
      setError(String(e))
    } finally {
      setBusy(false)
    }
  }
  return (
    <section className="watch-panel" aria-label="项目变化提醒">
      <h2>项目变化提醒</h2>
      <p>
        每分钟检查 Git 主目录和 release
        目录的第一层条目。只比较名称与文件信息，不读取内容或自动清理。深层变化可能遗漏。
        {watches.paused
          ? '恢复监控后才会继续检查。'
          : background
            ? '关窗后继续检查。'
            : '关闭窗口会停止检查。'}
      </p>
      <div className="watch-actions">
        <span>关窗后继续运行 Custodian 和已授权规则</span>
        <button
          aria-label="关窗后继续运行"
          className="softbtn"
          role="switch"
          aria-checked={background}
          disabled={busy}
          onClick={toggleBackground}
        >
          {background ? '已开启' : '已关闭'}
        </button>
        {background && (
          <button
            className="softbtn"
            disabled={busy}
            onClick={() => {
              void command({ action: 'close_window' }).catch((e) =>
                setError(String(e)),
              )
            }}
          >
            关闭窗口，保留后台
          </button>
        )}
      </div>
      <form
        onSubmit={(e) => {
          e.preventDefault()
          void run({ action: 'watch_project', root: path })
        }}
      >
        <input
          aria-label="监控项目绝对路径"
          value={path}
          onChange={(e) => setPath(e.currentTarget.value)}
          placeholder="输入 Git 项目绝对路径"
          disabled={busy}
        />
        <button className="blackbtn" disabled={!path || busy}>
          添加监控
        </button>
      </form>
      {error && <p role="alert">{error}</p>}
      {(watches.projects.length > 0 || watches.paused) && (
        <div className="watch-actions">
          <strong>
            {watches.paused
              ? '项目监控已暂停'
              : '已登记 ' + watches.projects.length + ' 个项目'}
          </strong>
          <button
            className="softbtn"
            disabled={busy}
            onClick={() =>
              run({ action: 'pause_watches', paused: !watches.paused })
            }
          >
            {watches.paused ? '恢复监控' : '暂停监控'}
          </button>
          <button
            className="softbtn"
            disabled={busy || watches.paused}
            onClick={() => run({ action: 'check_watches' })}
          >
            立即检查
          </button>
        </div>
      )}
      {watches.projects.map((w) => (
        <div className="watch-actions" key={w.id}>
          <div>
            <strong>
              {w.issue ? '无法核实' : w.changed ? '登记后有变化' : '未发现变化'}
            </strong>{' '}
            · {time(w.checked)}
            <code>{w.root}</code>
            {w.issue && <p>{w.issue}</p>}
          </div>
          <button
            className="softbtn"
            disabled={busy || !!w.issue}
            onClick={() => open(w.root)}
          >
            查看项目
          </button>
          <button
            className="softbtn"
            disabled={busy}
            onClick={() => run({ action: 'revoke_watch', watchId: w.id })}
          >
            撤销监控
          </button>
        </div>
      ))}
    </section>
  )
}
