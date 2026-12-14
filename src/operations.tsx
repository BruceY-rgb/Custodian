import { useCallback, useEffect, useRef, useState } from 'react'

import {
  command,
  native,
  type Evidence,
  type Preview,
  type Resource,
  type Snapshot,
} from './bridge'
import { BaselineReadings, ReceiptReadings } from './evidence'

const sections = [
  { id: 'files', title: '文件', heading: '文件清单', icon: 'folder' },
  { id: 'services', title: '服务', heading: '运行服务', icon: 'pulse' },
  { id: 'rules', title: '规则', heading: '后台规则', icon: 'layers' },
  { id: 'baseline', title: '性能', heading: '资源开销', icon: 'gauge' },
  { id: 'receipts', title: '回执', heading: '执行记录', icon: 'receipt' },
] as const
export type Section = (typeof sections)[number]['id']
type IconName =
  | (typeof sections)[number]['icon']
  | 'shield'
  | 'arrow'
  | 'refresh'
  | 'lock'
  | 'close'
const paths: Record<IconName, string> = {
  folder:
    'M3 6a1 1 0 0 1 1-1h6l2 3h8a1 1 0 0 1 1 1v9a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1Z',
  pulse: 'M2 12h5l3-8 4 16 3-8h5',
  layers: 'm3 8 9-5 9 5-9 5Zm0 5 9 5 9-5m-18 5 9 5 9-5',
  gauge: 'M4 18a9 9 0 1 1 16 0ZM12 14l5-6',
  receipt: 'M6 3h12v18l-3-2-3 2-3-2-3 2Zm3 5h6m-6 4h5',
  shield: 'M12 2 4 5v6c0 5 4 9 8 11 4-2 8-6 8-11V5Zm-4 9 3 3 5-6',
  arrow: 'M6 18 18 6M6 6h12v12',
  refresh: 'M20 9a8 8 0 1 0 0 6m0-12v6h-6',
  lock: 'M7 11V8a5 5 0 0 1 10 0v3m-12 0h14v10H5Z',
  close: 'm5 5 14 14M19 5 5 19',
}
export function Icon({ name, size = 20 }: { name: IconName; size?: number }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.65"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      <path d={paths[name]} />
    </svg>
  )
}
const names: Record<string, string> = {
  recycle: '移入回收站',
  purge: '永久删除文件',
  purged: '文件已永久删除',
  archive: '归档会话',
  archived: '已归档',
  unarchive: '取消归档',
  unarchived: '已取消归档',
  delete: '永久删除本地会话历史',
  deleted: '已删除本地会话历史',
  restore: '恢复原文件',
  stop: '正常停止',
  recycled: '已移入回收站',
  restored: '已恢复',
  stopped: '原进程已退出',
  skipped: '已跳过',
  failed: '执行失败',
  unknown: '无法核验',
  restarted: '服务已重启',
  still_running: '仍在运行',
  port_taken: '端口被接管',
  unverifiable: '无法核验',
  preparing: '正在准备文件',
  ready: '文件已就绪',
  scanning: '扫描中',
  idle: '尚未开始',
  awaiting_close: '等待关窗采样',
  complete: '采样已完成',
  error: '采样中断',
}
function formatTime(value: number) {
  const date = new Date(value)
  return Number.isNaN(date.valueOf())
    ? String(value)
    : date.toLocaleString('zh-CN', { hour12: false })
}
function size(value: unknown) {
  if (typeof value !== 'number' || !Number.isFinite(value)) return '大小未知'
  if (value < 1024) return value + ' B'
  if (value < 1024 * 1024) return (value / 1024).toFixed(1) + ' KiB'
  return (value / (1024 * 1024)).toFixed(1) + ' MiB'
}
function Details({
  data,
  title = '查看原始证据',
}: {
  data: Evidence
  title?: string
}) {
  return (
    <details className="details">
      <summary>{title}</summary>
      <pre>{JSON.stringify(data, null, 2)}</pre>
    </details>
  )
}
export function Operations({
  initial,
  source,
  onExecuted,
}: {
  initial: Section
  source?: string
  onExecuted: () => void
}) {
  const [section, setSection] = useState<Section>(initial)
  const [snapshot, setSnapshot] = useState<Snapshot | null>(null)
  const [selected, select] = useState<string[]>([])
  const [preview, setPreview] = useState<Preview | null>(null)
  const [busy, setBusy] = useState('')
  const [error, setError] = useState('')
  const [notice, setNotice] = useState('')
  const [delay, setDelay] = useState('120')

  const inFlight = useRef(false)
  const refreshVersion = useRef(0)
  const refresh = useCallback(async () => {
    const version = ++refreshVersion.current
    const next = await command<Snapshot>({ action: 'snapshot' })
    if (version === refreshVersion.current) setSnapshot(next)
  }, [])
  useEffect(() => {
    if (!native) return
    let active = true
    let timer: ReturnType<typeof setTimeout>
    async function poll(initial = false) {
      if (!active) return
      if ((initial || !document.hidden) && !inFlight.current) {
        try {
          await refresh()
        } catch (cause) {
          if (active && !inFlight.current) setError(String(cause))
        }
      }
      if (active) timer = setTimeout(poll, 5000)
    }
    void poll(true)
    return () => {
      active = false
      clearTimeout(timer)
    }
  }, [refresh])
  async function perform(
    label: string,
    work: () => Promise<unknown>,
    message?: string,
  ) {
    if (inFlight.current || !native) return
    inFlight.current = true
    ++refreshVersion.current
    setBusy(label)
    setError('')
    setNotice('')
    try {
      await work()
      if (message) setNotice(message)
      await refresh()
    } catch (cause) {
      setError(String(cause))
    } finally {
      setBusy('')
      inFlight.current = false
    }
  }
  function mutate(
    label: string,
    request: Parameters<typeof command>[0],
    message?: string,
  ) {
    setPreview(null)
    select([])
    return perform(label, () => command(request), message)
  }
  const items = snapshot?.resources ?? []
  const enabled = (item: Resource) =>
    (item.kind !== 'service' ||
      (item.id === 'target' && item.evidence.verified === true)) &&
    item.selectable &&
    item.present &&
    snapshot?.sources.find((source) => source.id === item.source)?.enabled !==
      false
  const scoped = items.filter(
    (item) =>
      (item.kind === 'service') === (section === 'services') &&
      (!source || item.source === source),
  )
  const ids = scoped
    .filter((item) => selected.includes(item.id) && enabled(item))
    .map((item) => item.id)
  const windows = snapshot?.platform.toLowerCase() === 'windows'
  const localFiles = windows || snapshot?.platform === 'macos'
  const hasFixture = !!snapshot?.root
  const disabled = !snapshot || !!busy
  const queue = snapshot?.queue ?? []
  const delayValid =
    /^\d+$/.test(delay) && Number(delay) >= 1 && Number(delay) <= 86400
  const status = snapshot?.baseline.status ?? 'idle'
  const heading = ['files', 'services'].includes(section)
  async function openPreview() {
    await perform('读取所选项预览', async () => {
      const result = await command<Preview>({ action: 'preview', ids })
      setPreview(result)
    })
  }
  function closeWindow() {
    void mutate('关闭工作台窗口', { action: 'close_window' })
  }
  function backgroundSetting() {
    return (
      <div className="setting">
        <div>
          <strong>关窗后继续运行</strong>
          <p>从系统托盘的 Custodian 菜单可重开窗口。</p>
        </div>
        <button
          type="button"
          className="switch"
          role="switch"
          aria-label="关窗后继续运行"
          aria-checked={!!snapshot?.background}
          disabled={disabled}
          onClick={() =>
            void mutate('更新后台设置', {
              action: 'set_background',
              enabled: !snapshot?.background,
            })
          }
        >
          <i />
        </button>
      </div>
    )
  }
  return (
    <div className="native-ops">
      {!native && (
        <div className="banner">
          此页面需要桌面连接。请在项目目录运行 <code>npm run tauri dev</code>。
        </div>
      )}
      {snapshot?.schedulerError && (
        <div className="alert" role="alert">
          后台规则执行遇到问题 · {snapshot.schedulerError}
        </div>
      )}
      {error && (
        <div className="alert" role="alert">
          <strong>操作未完成</strong>
          <span>{error}</span>
        </div>
      )}
      <div className="live" aria-live="polite">
        {busy || notice}
      </div>
      {heading && !preview && (
        <div className="diff-layout">
          {section === 'services' && (
            <button
              className="blackbtn"
              disabled={
                disabled ||
                !localFiles ||
                !hasFixture ||
                items.some((i) => i.kind === 'service')
              }
              onClick={() =>
                void mutate('启动测试服务', { action: 'start_services' })
              }
            >
              启动隔离目标与对照服务
            </button>
          )}
          <section className="card">
            <div className="cardHead">
              <h2>
                {section === 'files' ? '缓存与保留文件' : '目标与对照服务'}
              </h2>
              <span className="count">{scoped.length} 项</span>
            </div>
            {!scoped.length && (
              <p className="empty">
                {!native
                  ? '等待桌面连接。'
                  : !hasFixture
                    ? '请先在监控范围选择隔离样例并扫描。'
                    : section === 'services'
                      ? '启动本轮服务后可核对进程身份和监听端口。'
                      : '尚无文件，请先运行只读扫描。'}
              </p>
            )}
            {scoped.map((item) => {
              const available = enabled(item)
              return (
                <article key={item.id} className="resource">
                  <label className="resourceRow">
                    <input
                      type="checkbox"
                      disabled={disabled || !available}
                      checked={available && selected.includes(item.id)}
                      onChange={(e) => {
                        setPreview(null)
                        select(
                          e.target.checked
                            ? [...selected, item.id]
                            : selected.filter((id) => id !== item.id),
                        )
                      }}
                    />
                    <span className={'resIcon ' + item.kind}>
                      <Icon
                        name={
                          item.kind === 'pinned'
                            ? 'lock'
                            : item.kind === 'service'
                              ? 'pulse'
                              : 'folder'
                        }
                      />
                    </span>
                    <span className="resName">
                      <strong>{item.name}</strong>
                      <span>{item.path || item.id}</span>
                    </span>
                    <span className="badge">
                      {item.kind === 'pinned'
                        ? '固定保留'
                        : !item.present ||
                            (item.kind === 'service' &&
                              item.evidence.verified !== true)
                          ? item.kind === 'service'
                            ? '身份待核验'
                            : '未发现'
                          : item.id === 'control'
                            ? '保留对照'
                            : !item.selectable
                              ? '待复核 · 保留'
                              : '来源 ' + item.source}
                    </span>
                  </label>
                  <div className="rowInfo">
                    {item.kind === 'service' ? (
                      <>
                        <span>PID {String(item.evidence.pid ?? '未知')}</span>
                        <span>
                          启动标识 {String(item.evidence.started ?? '未知')}
                        </span>
                        <span>
                          监听端口 {String(item.evidence.port ?? '未知')}
                        </span>
                        <span>工作集 {size(item.evidence.memoryBytes)}</span>
                      </>
                    ) : (
                      <>
                        <span>{size(item.evidence.bytes)}</span>
                        <span>
                          {item.present ? '原路径存在' : '原路径缺失'}
                        </span>
                      </>
                    )}
                  </div>
                  <Details
                    data={item.evidence}
                    title={
                      item.kind === 'service'
                        ? '进程身份与归属'
                        : '文件身份与内容哈希'
                    }
                  />
                </article>
              )
            })}
            <div className="selection">
              <span>
                已选 <b>{ids.length}</b> 项
              </span>
              <button
                className="primary"
                disabled={disabled || !ids.length}
                onClick={() => void openPreview()}
              >
                预览{section === 'services' ? '停止' : '回收'}
              </button>
            </div>
          </section>
        </div>
      )}
      {section === 'rules' && (
        <div className="grid">
          <section className="card">
            <h2>隔离样例 · 缓存到期规则</h2>
            <p>
              对 A、B
              两份已授权缓存试算，到期时重新核对来源和文件身份，并逐项写入回执。
            </p>
            <div className="ruleList">
              {(snapshot?.sources ?? []).map((source) => {
                const item = items.find(
                  (r) => r.kind === 'cache' && r.source === source.id,
                )
                return (
                  <div key={source.id}>
                    <strong>来源 {source.id}</strong>
                    <span>{item?.name ?? '未扫描'}</span>
                    <span className="badge">
                      {!source.enabled
                        ? '已停用'
                        : source.reviewRequired
                          ? '需要复核'
                          : item && enabled(item)
                            ? '将移入回收站'
                            : '无可执行项'}
                    </span>
                  </div>
                )
              })}
            </div>
            <label className="field">
              延迟执行（秒）
              <input
                type="number"
                min="1"
                max="86400"
                step="1"
                value={delay}
                onChange={(e) => setDelay(e.target.value)}
              />
            </label>
            <button
              className="primary"
              disabled={
                disabled ||
                !hasFixture ||
                !localFiles ||
                !snapshot?.background ||
                !delayValid ||
                queue.some((q) => q.pending > 0)
              }
              onClick={() =>
                void mutate(
                  '规则入队',
                  { action: 'queue_rule', delaySeconds: Number(delay) },
                  '已保存规则，请核对到期时间',
                )
              }
            >
              授权并排队
            </button>
            {!snapshot?.background && <p>请先启用关窗后台运行。</p>}
            {queue.map((q) => (
              <div className="queue" key={q.previewId}>
                <b>{q.pending} 项待执行</b>
                <span>{formatTime(q.dueMs)}</span>
                <code>{q.ruleId}</code>
              </div>
            ))}
          </section>
          <section className="card">
            <h2>来源与后台</h2>
            {backgroundSetting()}
            {(snapshot?.sources ?? []).map((source) => (
              <div className="setting" key={source.id}>
                <div>
                  <strong>来源 {source.id}</strong>
                  <p>
                    {!source.enabled
                      ? '到期的排队项将跳过'
                      : source.reviewRequired
                        ? '已启用，规则授权待复核'
                        : '已启用监控'}
                  </p>
                  {source.enabled && source.reviewRequired && (
                    <button
                      disabled={disabled}
                      onClick={() =>
                        void mutate('复核规则授权', {
                          action: 'review_rule',
                          source: source.id,
                        })
                      }
                    >
                      复核规则授权
                    </button>
                  )}
                </div>
                <button
                  className="switch"
                  role="switch"
                  aria-label={'来源 ' + source.id}
                  aria-checked={source.enabled}
                  disabled={disabled}
                  onClick={() =>
                    void mutate('更新来源授权', {
                      action: 'set_source',
                      source: source.id,
                      enabled: !source.enabled,
                    })
                  }
                >
                  <i />
                </button>
              </div>
            ))}
            <button
              disabled={disabled || !snapshot?.background}
              onClick={closeWindow}
            >
              关闭窗口，保留后台
            </button>
          </section>
        </div>
      )}
      {section === 'baseline' && (
        <div className="grid">
          <section className="card">
            <div className="cardHead">
              <h2>十万文件扫描</h2>
              <span className="badge">{names[status] ?? status}</span>
            </div>
            <p>
              在同一批文件上执行首次扫描和无改动复扫。样例准备时间独立于扫描耗时。
            </p>
            <div className="toolbar">
              <button
                disabled={
                  disabled ||
                  !['idle', 'error', 'complete', 'empty'].includes(status)
                }
                onClick={() =>
                  void mutate('准备性能样例', {
                    action: 'prepare_baseline',
                  })
                }
              >
                准备 100,000 个文件
              </button>
              <button
                className="primary"
                disabled={
                  disabled ||
                  (windows && !snapshot?.background) ||
                  status !== 'ready'
                }
                onClick={() =>
                  void mutate('启动性能采样', { action: 'run_baseline' })
                }
              >
                开始测量
              </button>
            </div>
            {windows && !snapshot?.background && (
              <p>开始前请启用关窗后台运行，以便采集空闲内存。</p>
            )}
            {snapshot?.baseline.evidence && (
              <BaselineReadings evidence={snapshot.baseline.evidence} />
            )}
            {snapshot?.baseline.evidence && (
              <Details
                title="测试环境与实际读数"
                data={snapshot.baseline.evidence}
              />
            )}
          </section>
          <section className="card">
            <h2>关窗空闲采样</h2>
            <p>
              扫描结束后，关闭窗口以测量后台空闲时本应用进程树的专用工作集。完成后从托盘重开。
            </p>
            {backgroundSetting()}
            <button
              className="primary"
              disabled={
                disabled || status !== 'awaiting_close' || !snapshot?.background
              }
              onClick={closeWindow}
            >
              关窗并采样
            </button>
          </section>
        </div>
      )}
      {section === 'receipts' && (
        <div className="diff-layout">
          <section className="card">
            <div className="cardHead">
              <h2>回执明细</h2>
              <span className="count">{snapshot?.receipts.length ?? 0} 条</span>
            </div>
            {!snapshot?.receipts.length && (
              <p className="empty">
                执行操作后，可在这里核对文件去向、保留对象与进程复查结果。
              </p>
            )}
            {snapshot?.receipts.map((r) => (
              <article className="receipt" key={r.id}>
                <div className="cardHead">
                  <strong>
                    {names[r.action] ?? r.action} ·{' '}
                    {r.name ||
                      items.find((item) => item.id === r.resourceId)?.name ||
                      r.threadId ||
                      r.resourceId}
                  </strong>
                  <span className="badge">{names[r.status] ?? r.status}</span>
                </div>
                <p>{r.reason}</p>
                {r.path && (
                  <p>
                    <code>{r.path}</code>
                  </p>
                )}
                <div className="meta">
                  <span>{formatTime(r.at)}</span>
                  <span>{r.ruleId ? '规则 ' + r.ruleId : '手动操作'}</span>
                  <span>回执 {r.id}</span>
                </div>
                <ReceiptReadings receipt={r} />
                <Details data={r.evidence} title="核验明细与系统读数" />
                {r.canRestore && r.action === 'archive' && (
                  <button
                    disabled={disabled}
                    onClick={() =>
                      void perform('取消归档', async () => {
                        await command({
                          action: 'restore_history',
                          receiptId: r.id,
                        })
                        onExecuted()
                      })
                    }
                  >
                    取消归档并复核
                  </button>
                )}
                {r.canRestore && r.action === 'recycle' && (
                  <div className="toolbar">
                    <button
                      disabled={disabled || !localFiles}
                      onClick={() =>
                        void perform('定位回收站条目', () =>
                          command({ action: 'locate', receiptId: r.id }),
                        )
                      }
                    >
                      在回收站定位
                    </button>
                    <button
                      disabled={disabled || !localFiles}
                      onClick={() =>
                        void perform('恢复到原路径', async () => {
                          await command({ action: 'restore', receiptId: r.id })
                          onExecuted()
                        })
                      }
                    >
                      恢复到原路径
                    </button>
                  </div>
                )}
              </article>
            ))}
          </section>
        </div>
      )}
      {preview && (
        <>
          <div className="cardHead">
            <h2 id="preview-title">操作预览</h2>
            <button
              className="round"
              autoFocus
              disabled={!!busy}
              aria-label="关闭预览"
              onClick={() => setPreview(null)}
            >
              <Icon name="close" />
            </button>
          </div>
          <p>
            {section === 'services'
              ? '只请求目标服务正常退出。随后在 10 秒内核对原进程与端口，30 秒后复查端口和对照进程。'
              : '所选缓存将进入系统回收站。卷可用空间的变化会记录在回执中。'}
          </p>
          <h3>将处理 · {preview.items.length}</h3>
          {preview.items.map((item) => (
            <div className="previewItem" key={item.id}>
              <strong>
                {item.name} ·{' '}
                {item.kind === 'service' ? '正常停止' : '移入回收站'}
              </strong>
              <span>
                来源 {item.source} · {item.path || item.id}
              </span>
              <Details data={item.evidence} title="预览时的身份依据" />
            </div>
          ))}
          <h3>保留</h3>
          <p>
            {items
              .filter((item) => !preview.items.some((p) => p.id === item.id))
              .map((item) => item.name)
              .join('、') || '无其他已登记对象'}
          </p>
          <div className="toolbar">
            <button disabled={!!busy} onClick={() => setPreview(null)}>
              返回选择
            </button>
            <button
              className="primary"
              disabled={!!busy || !localFiles}
              onClick={() => {
                const id = preview.id
                setPreview(null)
                select([])
                void perform(
                  section === 'services'
                    ? '正在停止并复核端口，约需 30 秒…'
                    : '执行并核对现场',
                  async () => {
                    await command({ action: 'execute', previewId: id })
                    setSection('receipts')
                    onExecuted()
                  },
                )
              }}
            >
              确认执行
            </button>
          </div>
        </>
      )}
    </div>
  )
}
