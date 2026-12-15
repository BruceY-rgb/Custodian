import { useEffect, useMemo, useRef, useState } from 'react'
import { command } from './bridge'
import { Glyph } from './glyph'
import {
  bytes,
  time,
  type Scan,
  projectIdentity,
  sessionIdentity,
} from './workspace-model'
import './project-cleanup.css'

type Item = {
  id: string
  path: string
  kind: string
  bytes: number
  reason: string
  selectable: boolean
}
export type ProjectReceipt = {
  id: string
  path: string
  status: string
  reason: string
  canRestore: boolean
  bytes: number
  at: number
  freeDelta?: number
}
/** Keeps the batch on screen and takes only newer facts about its rows. */
export function refreshed(rows: ProjectReceipt[], latest: ProjectReceipt[]) {
  const byId = new Map(latest.map((row) => [row.id, row]))
  return rows.map((row) => byId.get(row.id) ?? row)
}
type Preview = { id: string; bytes: number; items: Item[] }
type Inventory = Preview & {
  root: string
  /** True when the walk was capped or unreadable, so bytes is a lower bound. */
  partial?: boolean
  warnings: string[]
  checkouts?: { path: string; branch?: string | null; reason: string }[]
  checkoutIssue?: string
}

export function ReceiptLine({
  restoreTestId = 'project-restore',
  receipt,
  restore,
  busy,
}: {
  receipt: ProjectReceipt
  restoreTestId?: string
  restore: (id: string) => void
  busy: boolean
}) {
  const delta = receipt.freeDelta
  return (
    <div className="pc-receipt">
      <div>
        <strong>{receipt.status}</strong> · {time(receipt.at)}
        <code>{receipt.path}</code>
        <p>{receipt.reason}</p>
        <small>
          对象占用 {bytes(receipt.bytes)} · 卷可用空间变化{' '}
          {delta == null ? '未测得' : (delta > 0 ? '+' : '') + bytes(delta)}
        </small>
      </div>
      {receipt.canRestore && (
        <button
          type="button"
          className="softbtn"
          data-testid={restoreTestId}
          aria-label={'恢复到原路径 ' + receipt.path}
          disabled={busy}
          onClick={() => restore(receipt.id)}
        >
          恢复到原路径
        </button>
      )}
    </div>
  )
}

function CleanupPreview({
  plan,
  inventory,
  cancel,
  execute,
  busy,
}: {
  plan: Preview
  inventory: Inventory
  cancel: () => void
  execute: () => void
  busy: boolean
}) {
  const dialog = useRef<HTMLDialogElement>(null)
  useEffect(() => {
    const node = dialog.current!
    node.showModal()
    return () => node.close()
  }, [])
  const remove = new Set(plan.items.map((i) => i.id))
  const keep = inventory.items.filter((i) => !remove.has(i.id))
  return (
    <dialog
      className="pc-preview"
      ref={dialog}
      aria-labelledby="pc-preview-title"
      onCancel={(e) => {
        e.preventDefault()
        if (!busy) cancel()
      }}
    >
      <h2 id="pc-preview-title">确认移入废纸篓</h2>
      <code>{inventory.root}</code>
      <div className="pc-caution">
        旧安装包可能是唯一副本。移除缓存后下次编译可能变慢。移入废纸篓不会立即释放等量空间。
      </div>
      <h3>
        将处理 · {plan.items.length} 项 · {bytes(plan.bytes)}
      </h3>
      {plan.items.map((item) => (
        <div key={item.id} className="pc-file">
          <code>{item.path}</code>
          <b>{bytes(item.bytes)}</b>
        </div>
      ))}
      <details>
        <summary>
          保留源码、会话历史及全部未选资源 · 清单中另有 {keep.length} 项
        </summary>
        {keep.map((item) => (
          <code key={item.id}>{item.path}</code>
        ))}
      </details>
      <footer>
        <button className="softbtn" disabled={busy} onClick={cancel}>
          返回修改
        </button>
        <button
          className="blackbtn"
          data-testid="project-execute"
          disabled={busy || !plan.items.length}
          onClick={execute}
        >
          {busy ? '正在核对并执行…' : '确认移入废纸篓'}
        </button>
      </footer>
    </dialog>
  )
}

export function ProjectCleanup({
  scan,
  initialRoot,
  chooseFolder,
  invalidate,
}: {
  scan?: Scan
  invalidate?: () => void
  chooseFolder?: () => Promise<string | null>
  initialRoot?: string
}) {
  const [agent, setAgent] = useState('')
  const [session, setSession] = useState('')
  const [root, setRoot] = useState(initialRoot ?? '')
  const [inventory, setInventory] = useState<Inventory>()
  const [plan, setPlan] = useState<Preview>()
  const [selected, setSelected] = useState<string[]>([])
  const [kind, setKind] = useState('')
  const [receipts, setReceipts] = useState<ProjectReceipt[]>([])
  const [error, setError] = useState('')
  const [historyError, setHistoryError] = useState('')
  const [busy, setBusy] = useState('')
  const scanning = useRef('')
  const [results, setResults] = useState<ProjectReceipt[]>([])
  const latest = new Set(results.map((r) => r.id))
  const past = receipts.filter((r) => !latest.has(r.id))
  const lock = useRef(false)
  const historyVersion = useRef(0)
  const rows = useMemo(
    () =>
      scan?.rows.filter((row) => !!row.projectPath && !row.fixtureSource) ?? [],
    [scan],
  )
  const agents = [...new Set(rows.map((r) => r.source))]
  const sessions = rows.filter((r) => !agent || r.source === agent)
  // The selector groups only proven aliases. Never silently rewrite a typed execution path.
  const options = new Map<string, string>()
  for (const row of sessions) {
    if (session && sessionIdentity(row) !== session) continue
    const key = projectIdentity(row)
    if (!options.has(key) || row.projectPath === root)
      options.set(key, row.projectPath!)
  }
  const projects = [...new Set(options.values())].sort()
  const exact = rows.filter((r) => r.projectPath === (inventory?.root ?? root))
  const keys = new Set(exact.map(projectIdentity))
  const linked =
    keys.size === 1 ? rows.filter((r) => keys.has(projectIdentity(r))) : []
  const sources = [...new Set(linked.map((r) => r.source))]
  const items = useMemo(
    () =>
      [...(inventory?.items ?? [])].sort(
        (a, b) => b.bytes - a.bytes || a.path.localeCompare(b.path),
      ),
    [inventory],
  )
  const kinds = [...new Set(items.map((i) => i.kind))]
  const visible = kind ? items.filter((i) => i.kind === kind) : items
  const recommended = visible.filter((i) => i.selectable).map((i) => i.id)
  const selectedIds = new Set(selected)
  const size = items.reduce(
    (sum, i) => sum + (selectedIds.has(i.id) ? i.bytes : 0),
    0,
  )
  function reset() {
    setSelected([])
    setPlan(undefined)
    setInventory(undefined)
    setKind('')
  }
  function changeRoot(path: string) {
    reset()
    setRoot(path)
    setError('')
    setResults([])
  }
  async function readHistory() {
    const id = ++historyVersion.current
    try {
      const data = await command<ProjectReceipt[]>({
        action: 'project_receipts',
      })
      if (historyVersion.current === id) {
        setReceipts([...data].sort((a, b) => b.at - a.at))
        setResults((rows) => refreshed(rows, data))
        setHistoryError('')
      }
    } catch (e) {
      if (historyVersion.current === id)
        setHistoryError('读取清理记录失败 · ' + String(e))
    }
  }
  useEffect(() => {
    void readHistory()
    // The Trash may have been emptied or put back in Finder meanwhile.
    const sync = () => void readHistory()
    window.addEventListener('focus', sync)
    return () => window.removeEventListener('focus', sync)
  }, [])
  async function run(label: string, task: () => Promise<void>) {
    if (lock.current) return
    lock.current = true
    setBusy(label)
    setError('')
    setResults([])
    try {
      await task()
    } catch (e) {
      setError(String(e))
    } finally {
      lock.current = false
      setBusy('')
    }
  }
  async function load() {
    invalidate?.()
    reset()
    const scanId = crypto.randomUUID()
    scanning.current = scanId
    try {
      const data = await command<Inventory>({
        action: 'project_inventory',
        root,
        scanId,
      })
      if (scanning.current === scanId) setInventory(data)
    } finally {
      scanning.current = ''
    }
  }
  async function cancelInventory() {
    const scanId = scanning.current
    if (!scanId) return
    setBusy('正在取消扫描…')
    try {
      await command({ action: 'cancel_inventory', scanId })
    } catch (e) {
      setError(String(e))
    }
  }
  async function preview(ids = selected) {
    if (!inventory || !ids.length) return
    const selectedIds = new Set(ids)
    const value = await command<Preview>({
      action: 'preview_project',
      inventoryId: inventory.id,
      ids,
    })
    if (
      value.items.length !== selectedIds.size ||
      new Set(value.items.map((i) => i.id)).size !== selectedIds.size ||
      value.items.some((i) => !selectedIds.has(i.id))
    ) {
      throw Error('预览与选择不一致，请重新扫描。')
    }
    setPlan(value)
  }
  async function apply(restoreId?: string) {
    if (!restoreId && !plan) return
    reset()
    try {
      const response = restoreId
        ? [
            await command<ProjectReceipt>({
              action: 'restore_project',
              receiptId: restoreId,
            }),
          ]
        : (
            await command<{ receipts: ProjectReceipt[] }>({
              action: 'execute_project',
              previewId: plan!.id,
            })
          ).receipts
      setResults(response)
    } finally {
      await readHistory()
    }
  }

  return (
    <section className="workspace pc-page">
      <div className="sectiontitle">
        <h1>项目清理</h1>
        <a
          className="softbtn"
          href={results.length ? '#pc-result' : '#pc-history'}
        >
          清理记录 · {receipts.length}
        </a>
      </div>
      <form
        className="pc-scope"
        onSubmit={(e) => {
          e.preventDefault()
          if (root) void run('正在扫描项目…', load)
        }}
      >
        <div className="pc-pickers">
          <label>
            Agent
            <select
              value={agent}
              disabled={!!busy}
              onChange={(e) => {
                setAgent(e.target.value)
                setSession('')
                changeRoot('')
              }}
            >
              <option value="">全部来源</option>
              {agents.map((a) => (
                <option value={a} key={a}>
                  {a}
                </option>
              ))}
            </select>
          </label>
          <label>
            会话
            <select
              value={session}
              disabled={!!busy}
              onChange={(e) => {
                const key = e.target.value
                setSession(key)
                changeRoot(
                  sessions.find((r) => sessionIdentity(r) === key)
                    ?.projectPath ?? '',
                )
              }}
            >
              <option value="">全部会话</option>
              {sessions.map((s) => (
                <option key={sessionIdentity(s)} value={sessionIdentity(s)}>
                  {s.name} · {s.source} · {s.path.split('/').pop()}
                </option>
              ))}
            </select>
          </label>
          <label>
            项目
            <select
              value={projects.includes(root) ? root : ''}
              disabled={!!busy}
              onChange={(e) => changeRoot(e.target.value)}
            >
              <option value="">
                {projects.length ? '选择项目或手动输入' : '手动输入项目路径'}
              </option>
              {projects.map((p) => (
                <option value={p} key={p}>
                  {p}
                </option>
              ))}
            </select>
          </label>
        </div>
        <div className="pc-path">
          <Glyph name="folder" />
          <input
            aria-label="项目绝对路径"
            data-testid="project-root"
            spellCheck={false}
            autoComplete="off"
            value={root}
            placeholder="选择一个项目文件夹，或粘贴路径"
            disabled={!!busy}
            onChange={(e) => {
              setAgent('')
              setSession('')
              changeRoot(e.target.value)
            }}
          />
          {chooseFolder && (
            <button
              type="button"
              className="softbtn"
              disabled={!!busy}
              data-testid="choose-folder"
              onClick={async () => {
                try {
                  const folder = await chooseFolder()
                  if (folder) {
                    setAgent('')
                    setSession('')
                    changeRoot(folder)
                  }
                } catch (e) {
                  setError(String(e))
                }
              }}
            >
              选择文件夹
            </button>
          )}
          <button
            type="submit"
            className="blackbtn"
            data-testid="project-scan"
            disabled={!root || !!busy}
          >
            <Glyph name="scan" />
            只读扫描
          </button>
        </div>
        <p>
          {linked.length
            ? `上次工作区扫描中，${sources.join('、')} 有 ${linked.length} 条记录关联此目录。`
            : keys.size > 1
              ? '同一路径对应多个目录身份，关联未知，请重新扫描。'
              : '可以直接选择项目文件夹。'}
          检查整个项目。核对缓存时会在本机计算源文件指纹，不保存源码。
        </p>
      </form>
      {busy && (
        <p role="status" className="pc-note">
          {busy}
          {busy === '正在扫描项目…' && (
            <button className="softbtn" onClick={cancelInventory}>
              取消扫描
            </button>
          )}
        </p>
      )}
      {error && (
        <p role="alert" className="pc-alert">
          {error}
        </p>
      )}
      {results.length > 0 && (
        <div className="pc-result" id="pc-result" role="status">
          <h2>本次结果 · {results.length} 项</h2>
          {results.map((r) => (
            <ReceiptLine
              key={r.id}
              receipt={r}
              busy={!!busy}
              restore={(id) => void run('正在恢复…', () => apply(id))}
            />
          ))}
          <p>
            请重新扫描以查看最新占用。卷可用空间还会受其他写入和系统快照影响。
          </p>
        </div>
      )}
      {!inventory && !busy && !results.length && !error && (
        <div className="pc-guide">
          <Glyph name="disk" />
          <div>
            <h2>检查项目占用</h2>
            <p>
              查看文件与目录占用，回收核实过的旧安装包和编译缓存。源码及会话历史会保留。
            </p>
          </div>
        </div>
      )}
      {inventory && (
        <>
          <div className="pc-heading">
            <div>
              <h2>
                已测磁盘占用 {inventory.partial ? '至少 ' : ''}{bytes(inventory.bytes)}{inventory.partial ? '（盘点不完整）' : ''} · {items.length} 项
              </h2>
              <code>{inventory.root}</code>
            </div>
            <select
              aria-label="资源类型"
              value={kind}
              disabled={!!busy}
              onChange={(e) => {
                setKind(e.target.value)
                setSelected([])
              }}
            >
              <option value="">全部资源</option>
              {kinds.map((k) => (
                <option key={k} value={k}>
                  {k}
                </option>
              ))}
            </select>
          </div>
          {inventory.checkoutIssue && (
            <p className="pc-caution">{inventory.checkoutIssue}</p>
          )}
          {!!inventory.checkouts?.length && (
            <details className="pc-note">
              <summary>
                Git 工作树 · {inventory.checkouts.length} 个登记位置，全部保留
              </summary>
              <p>
                只读取仓库登记信息。其他工作树的内容和磁盘占用未计入，使用状态未知。
              </p>
              {inventory.checkouts.map((item) => (
                <p key={item.path}>
                  <code>{item.path}</code> · {item.branch || '分支未知'} ·{' '}
                  {item.reason}
                </p>
              ))}
            </details>
          )}
          {inventory.warnings.map((w, i) => (
            <p key={i} className="pc-caution">
              {w}
            </p>
          ))}
          {!!recommended.length && !selected.length && (
            <div className="pc-actions">
              <strong>本页有 {recommended.length} 项可回收</strong>
              <button
                className="blackbtn"
                disabled={!!busy}
                onClick={() => {
                  setSelected(recommended)
                  void run('正在核对推荐文件…', () => preview(recommended))
                }}
              >
                查看全部建议
              </button>
            </div>
          )}
          {!!items.length && (
            <p className="pc-note">
              按占用从大到小排列。切换筛选会清空选择。只可回收通过核验的旧安装包和编译缓存。
            </p>
          )}
          {!items.length && (
            <p className="empty">
              该项目没有可展示的资源。请检查路径及访问权限。
            </p>
          )}
          <div className="pc-rows">
            {visible.map((item) => (
              <label key={item.id} className="pc-row">
                <input
                  type="checkbox"
                  disabled={!item.selectable || !!busy}
                  checked={selectedIds.has(item.id)}
                  data-testid={item.selectable ? 'project-select' : undefined}
                  aria-label={item.path}
                  onChange={(e) =>
                    setSelected(
                      e.target.checked
                        ? [...selected, item.id]
                        : selected.filter((id) => id !== item.id),
                    )
                  }
                />
                <span>
                  <code>{item.path}</code>
                  <small>
                    {item.kind} · {item.reason}
                  </small>
                </span>
                <b>{bytes(item.bytes)}</b>
                <span className={item.selectable ? 'pc-choice' : 'pc-keep'}>
                  {item.selectable ? '可选择' : '保留'}
                </span>
              </label>
            ))}
          </div>
          <div className="pc-actions">
            <span aria-live="polite">
              已选择 {selected.length} 项 · {bytes(size)}
            </span>
            <button
              className="blackbtn"
              data-testid="project-preview"
              disabled={!selected.length || !!busy}
              onClick={() => void run('正在核对所选文件…', preview)}
            >
              预览清理
            </button>
          </div>
          {plan && (
            <CleanupPreview
              plan={plan}
              inventory={inventory}
              busy={!!busy}
              cancel={() => setPlan(undefined)}
              execute={() => void run('正在执行并核验…', () => apply())}
            />
          )}
        </>
      )}
      <section id="pc-history" tabIndex={-1}>
        <div className="pc-heading">
          <h2>{results.length ? '其他清理记录' : '全部项目清理记录'}</h2>
          <button
            className="softbtn"
            disabled={!!busy}
            onClick={() => void readHistory()}
          >
            刷新记录
          </button>
        </div>
        {historyError && (
          <p role="alert" className="pc-alert">
            {historyError}
          </p>
        )}
        {!past.length && !historyError && (
          <p>
            {results.length
              ? '暂无其他记录。'
              : '清理后可在这里核对逐项结果，查看可恢复的文件。'}
          </p>
        )}
        {past.map((r) => (
          <ReceiptLine
            key={r.id}
            receipt={r}
            busy={!!busy || !!historyError}
            restore={(id) => void run('正在恢复…', () => apply(id))}
          />
        ))}
      </section>
    </section>
  )
}
