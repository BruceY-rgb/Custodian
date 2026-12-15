import { useEffect, useMemo, useRef, useState } from 'react'
import { command } from './bridge'
import { Glyph } from './glyph'
import { Orb, Start } from './care'
import {
  ReceiptLine,
  refreshed,
  type ProjectReceipt,
} from './project-cleanup'
import {
  bytes,
  days,
  listenerNotes,
  time,
  type Scan,
  type Recommendations,
  type Observation,
  type RecommendationPlan,
} from './workspace-model'

export function matchesSelection(
  plan: RecommendationPlan,
  selection: RecommendationPlan['items'],
) {
  if (!plan.id || !selection.length || plan.items.length !== selection.length)
    return false
  const selected = new Map(selection.map((row) => [row.id, row]))
  if (selected.size !== selection.length) return false
  for (const item of plan.items) {
    const row = selected.get(item.id)
    if (
      !row?.selectable ||
      !item.selectable ||
      row.root !== item.root ||
      row.path !== item.path ||
      row.kind !== item.kind ||
      row.bytes !== item.bytes
    )
      return false
    selected.delete(item.id)
  }
  return plan.bytes === selection.reduce((total, row) => total + row.bytes, 0)
}

type Row = RecommendationPlan['items'][number]
function category(item: Row): keyof typeof about {
  return item.kind in about ? (item.kind as keyof typeof about) : '旧安装包'
}

const about = {
  构建产物: {
    icon: 'stack',
    text: '由构建工具生成，代码不受影响。',
    risk: '下次构建会重新生成，首次会慢一些',
  },
  依赖目录: {
    icon: 'stack',
    text: '包管理器安装的依赖，锁文件已提交，内容与锁文件一致。',
    risk: '需要联网重新安装（npm ci），文件夹里的本地改动会一并移走',
  },
  闲置工作树: {
    icon: 'branch',
    text: 'Agent 创建的项目副本，没有改动，提交都已推送。',
    risk: '超过 7 天没用，继续那项工作前需要恢复',
  },
  旧安装包: {
    icon: 'disk',
    text: '项目里已有当前版本的安装包。',
    risk: '旧包可能是唯一副本',
  },
  编译缓存: {
    icon: 'chip',
    text: '编译时自动生成，需要时会重新创建。',
    risk: '下次编译可能稍慢',
  },
} as const

function groups(items: Row[]) {
  return [...new Set(items.map(category))].map((label) => {
    const rows = items.filter((item) => category(item) === label)
    return {
      label,
      rows,
      total: rows.reduce((sum, item) => sum + item.bytes, 0),
    }
  })
}

// Resources Custodian can explain but will not touch from here.
function Findings({
  rows,
  scan,
  drill,
}: {
  rows: Observation[]
  scan?: Scan
  drill?: (criterion: string) => void
}) {
  const services = rows.filter((r) => r.ports?.length).length
  const idle =
    scan?.rows.filter((r) => (days(r, scan.at) ?? 0) >= 30).length ?? 0
  const cards = (
    [
      ['运行中的服务', services, '个', '仍在监听端口，未停止。', '关联进程'],
      ['闲置会话', idle, '个', '30 天以上没有活动。', '已闲置'],
    ] as const
  ).filter(([, count]) => count > 0)
  if (!cards.length || !drill) return null
  return (
    <div className="care-findings">
      {cards.map(([label, count, unit, text, criterion]) => (
        <button key={label} onClick={() => drill(criterion)}>
          <span>
            <strong>
              {label} · {count} {unit}
            </strong>
            <small>{text}</small>
          </span>
          <em>仅查看</em>
          <span aria-hidden="true">›</span>
        </button>
      ))}
    </div>
  )
}

function Preserved({ rows, scans }: { rows: Observation[]; scans: Scan[] }) {
  const notes = listenerNotes(scans, rows)
  if (!rows.length) return null
  const services = rows.filter((r) => r.ports?.length).length
  const copies = rows.filter((r) => r.kind.startsWith('项目副本')).length
  return (
    <details data-testid="recommend-retained" className="rec-kept">
      <summary>
        已保留 {rows.length} 项
        {services > 0 && ' · ' + services + ' 个监听服务'}
        {copies > 0 && ' · ' + copies + ' 个项目副本或登记'} · 查看原因
      </summary>
      <div className="rec-records">
        {services > 0 && scans[0]?.processSample && (
          <p>
            端口采样于 {time(scans[0].processSample.at)}
            。重新扫描可对比变化，未观察到不代表已退出。
          </p>
        )}
        {rows.map((item, i) => (
          <div key={i}>
            <strong>
              {item.kind} {item.name} {item.pid && '· 进程号 ' + item.pid}
            </strong>
            {item.branch && (
              <span>
                {' '}
                · 分支 <bdi>{item.branch}</bdi>
              </span>
            )}
            {notes.has(item) ? (
              <p>{notes.get(item)}</p>
            ) : (
              item.ports?.map((port) => <span key={port}> · 端口 {port}</span>)
            )}
            {item.pid && !item.ports && ' · 端口未核实'}
            <p>{item.reason}</p>
            <code dir="ltr">
              {item.location ??
                (item.path ? item.root + '/' + item.path : item.root)}
            </code>
          </div>
        ))}
      </div>
    </details>
  )
}

// Exclusions are presentation preferences only. Each new inventory
// still requires a fresh, exact-ID preview before execution.
export type Exclusions = {
  kinds: Set<string>
  files: Set<string>
  /** Opt-ins by scan-local ID, so a rescan never remembers an approval. */
  picked: Set<string>
}
export const emptyExclusions = (): Exclusions => ({
  kinds: new Set(),
  files: new Set(),
  picked: new Set(),
})
const fileKey = (row: Row) => JSON.stringify([row.root, row.kind, row.path])
export function chosen(rows: Row[], skip: Exclusions) {
  return rows.filter(
    (r) =>
      r.selectable &&
      !skip.kinds.has(r.kind) &&
      !skip.files.has(fileKey(r)) &&
      (r.suggested !== false || skip.picked.has(r.id)),
  )
}
export function toggleRows(
  all: Row[],
  skip: Exclusions,
  rows: Row[],
  checked: boolean,
  whole: boolean,
): Exclusions {
  const kinds = new Set(skip.kinds)
  const files = new Set(skip.files)
  const picked = new Set(skip.picked)
  const kind = rows[0].kind
  if (whole) {
    if (checked) kinds.delete(kind)
    else kinds.add(kind)
  } else if (checked && kinds.delete(kind)) {
    for (const row of all) if (row.kind === kind) files.add(fileKey(row))
  }
  for (const row of rows) {
    if (checked) {
      files.delete(fileKey(row))
      if (row.suggested === false) picked.add(row.id)
    } else {
      files.add(fileKey(row))
      picked.delete(row.id)
    }
  }
  return { kinds, files, picked }
}

function Review({
  focus,
  skip,
  update,
  data,
  refresh,
  close,
  finish,
}: {
  focus?: string
  data: Recommendations
  skip: Exclusions
  update: (next: Exclusions) => void
  refresh: () => void
  close: () => void
  finish: (rows: ProjectReceipt[], error?: string) => void
}) {
  const dialog = useRef<HTMLDialogElement>(null)
  const ids = useMemo(
    () => new Set(chosen(data.items, skip).map((item) => item.id)),
    [data, skip],
  )
  const [preview, setPreview] = useState<RecommendationPlan>()
  const [error, setError] = useState('')
  const [moving, setMoving] = useState(false)
  const lock = useRef(false)
  useEffect(() => {
    const el = dialog.current!
    el.showModal()
    if (focus)
      el.querySelector(`[data-group="${focus}"]`)?.scrollIntoView({
        block: 'start',
      })
    return () => el.close()
  }, [])
  useEffect(() => {
    if (!ids.size) return
    let active = true
    const selected = data.items.filter((row) => ids.has(row.id))
    command<RecommendationPlan>({
      action: 'preview_project',
      inventoryId: data.id,
      ids: [...ids],
    })
      .then((plan) => {
        if (!matchesSelection(plan, selected))
          throw new Error('核对结果与所选文件不一致')
        if (active) setPreview(plan)
      })
      .catch((e) => {
        if (active) setError(String(e))
      })
    return () => {
      active = false
    }
  }, [ids, data])
  async function execute() {
    if (!preview || lock.current) return
    lock.current = true
    setMoving(true)
    try {
      const { receipts } = await command<{ receipts: ProjectReceipt[] }>({
        action: 'execute_project',
        previewId: preview.id,
      })
      finish(
        receipts,
        receipts.length !== ids.size
          ? '部分结果未知，请查看项目清理记录。'
          : '',
      )
    } catch (e) {
      finish([], String(e) + '。请查看项目清理记录后重新扫描。')
    }
  }
  const categories = groups(data.items)
  function select(rows: Row[], checked: boolean, whole = false) {
    setPreview(undefined)
    setError('')
    update(toggleRows(data.items, skip, rows, checked, whole))
  }
  const checking = !!ids.size && !preview && !error
  return (
    <dialog
      className="pc-preview rec-dialog"
      ref={dialog}
      aria-labelledby="rec-title"
      onCancel={(e) => {
        e.preventDefault()
        if (!lock.current) close()
      }}
    >
      <h2 id="rec-title">确认要清理的内容</h2>
      <p>只会处理勾选的项目。移入废纸篓后仍可恢复，清空后才会释放空间。</p>
      <div className="pc-rows">
        {categories.map(({ rows, label, total }) => {
          const selected = rows.filter((row) => ids.has(row.id)).length
          return (
            <section key={label} data-group={label} aria-label={label}>
              <div className="rec-group">
                {categories.length > 1 ? (
                  <label>
                    <input
                      type="checkbox"
                      checked={selected === rows.length}
                      ref={(node) => {
                        if (node)
                          node.indeterminate =
                            selected > 0 && selected < rows.length
                      }}
                      data-testid="recommend-category"
                      disabled={moving || checking}
                      onChange={(e) => select(rows, e.target.checked, true)}
                    />
                    <strong>{label}</strong>
                  </label>
                ) : (
                  <strong>{label}</strong>
                )}
                <small>{about[label].risk}</small>
                <span>
                  {selected}/{rows.length} 项 · 共 {bytes(total)}
                </span>
              </div>
              {rows.map((item) => (
                <label className="pc-row" key={item.id}>
                  <input
                    type="checkbox"
                    data-testid="recommend-include"
                    checked={ids.has(item.id)}
                    disabled={moving || checking}
                    onChange={(e) => select([item], e.target.checked)}
                  />
                  <span>
                    <strong>{item.path.split('/').pop()}</strong>{' '}
                    <small>
                      {(item.project ?? item.root).split('/').pop()}
                      {item.branch && ' · ' + item.branch}
                    </small>
                    <code dir="ltr">
                      {item.root}/{item.path}
                    </code>
                    {item.suggested != null && <small>{item.reason}</small>}
                  </span>
                  <b>{bytes(item.bytes)}</b>
                </label>
              ))}
            </section>
          )
        })}
      </div>
      {error && (
        <div role="alert" className="pc-alert">
          {error}。本次未执行操作。
          <button
            className="softbtn"
            data-testid="recommend-refresh"
            onClick={refresh}
          >
            重新扫描
          </button>
        </div>
      )}
      <footer>
        <span role="status">
          {moving
            ? '正在逐项核验并移动…'
            : checking
              ? '正在核对文件…'
              : preview
                ? ids.size + ' 项 · ' + bytes(preview.bytes)
                : ids.size + ' 项'}
        </span>
        <button
          className="softbtn"
          data-testid="recommend-cancel"
          disabled={moving}
          onClick={close}
        >
          返回
        </button>
        <button
          className="blackbtn"
          data-testid="recommend-execute"
          disabled={moving || !preview}
          onClick={() => void execute()}
        >
          {moving ? '正在移入…' : '移入废纸篓'}
        </button>
      </footer>
    </dialog>
  )
}

export function CleanupSuggestions({
  scans = [],
  exclusions,
  onExclusions,
  data,
  issue,
  refresh,
  invalidate,
  manual,
  drill,
}: {
  scans?: Scan[]
  exclusions?: Exclusions
  onExclusions?: (next: Exclusions) => void
  data?: Recommendations
  issue?: string
  refresh: () => void
  invalidate: () => void
  manual: () => void
  drill?: (criterion: string) => void
}) {
  const [local, setLocal] = useState(emptyExclusions)
  const skip = exclusions ?? local
  const update = onExclusions ?? setLocal
  const [open, setOpen] = useState<{ focus?: string }>()
  const [batch, setBatch] = useState<Row[]>([])
  const [receipts, setReceipts] = useState<ProjectReceipt[]>()
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  const restorable = receipts?.filter((row) => row.canRestore) ?? []
  const restoring = useRef(false)
  const showing = receipts !== undefined
  // The Trash is usually emptied in Finder, so look again on return.
  useEffect(() => {
    if (!showing) return
    const sync = () => {
      if (restoring.current) return
      command<ProjectReceipt[]>({ action: 'project_receipts' }).then(
        (latest) => {
          if (!restoring.current)
            setReceipts((rows) => rows && refreshed(rows, latest))
        },
        () => undefined,
      )
    }
    window.addEventListener('focus', sync)
    return () => window.removeEventListener('focus', sync)
  }, [showing])
  async function restore(ids: string[]) {
    if (restoring.current || !ids.length) return
    restoring.current = true
    setBusy(true)
    setError('')
    const failures: string[] = []
    try {
      for (const receiptId of ids) {
        try {
          const value = await command<ProjectReceipt>({
            action: 'restore_project',
            receiptId,
          })
          setReceipts((rows) =>
            rows?.map((row) => (row.id === receiptId ? value : row)),
          )
        } catch (e) {
          failures.push(String(e))
        }
      }
      if (failures.length)
        setError(failures.length + ' 项未能恢复。' + failures[0])
    } finally {
      setBusy(false)
      restoring.current = false
    }
  }
  if (receipts) {
    const restored = receipts.filter((r) => r.status === '已恢复').length
    const gone = receipts.filter((r) => r.status === '已不在废纸篓')
    const other =
      receipts.length - restorable.length - restored - gone.length
    const moved = restorable.reduce((n, row) => n + row.bytes, 0)
    return (
      <section
        className="pc-page care-stage care-done"
        data-testid="recommend-result"
      >
        <Orb state={restorable.length || gone.length ? 'done' : 'ready'}>
          <Glyph name={restorable.length || gone.length ? 'check' : 'scan'} />
        </Orb>
        <h1 role="status">
          {restorable.length
            ? '已将 ' + bytes(moved) + ' 移入废纸篓'
            : gone.length
              ? '已清理 ' + bytes(gone.reduce((n, row) => n + row.bytes, 0))
              : restored
                ? '文件已恢复到原来的位置'
                : '没有确认到已移动的文件'}
        </h1>
        <p>
          {restorable.length
            ? '清空废纸篓后才会释放空间。在那之前可以随时恢复。'
            : gone.length
              ? '这些内容已不在废纸篓，无法在这里恢复。'
              : restored
                ? '这次清理已撤销。'
                : '请查看明细，或重新扫描核对当前状态。'}
          {restorable.length > 0 &&
            gone.length > 0 &&
            ' 另有 ' + gone.length + ' 项已不在废纸篓。'}
          {other > 0 && ' 另有 ' + other + ' 项跳过或待核实。'}
        </p>
        <div className="care-outcome" data-testid="recommend-outcome">
          {groups(batch).map(({ label, rows }) => {
            const included = chosen(rows, skip)
            const result = included.map((r) =>
              receipts.find(
                (receipt) => receipt.path === r.root + '/' + r.path,
              ),
            )
            const moved = result.filter((r) => r?.canRestore).length
            const back = result.filter((r) => r?.status === '已恢复').length
            const skipped = result.filter((r) => r?.status === '已跳过').length
            const cleared = result.filter(
              (r) => r?.status === '已不在废纸篓',
            ).length
            const unknown =
              included.length - moved - back - skipped - cleared
            return (
              <span key={label}>
                <strong>{label}</strong>
                {moved > 0 && ' · 已移入 ' + moved + ' 项'}
                {cleared > 0 && ' · 已不在废纸篓 ' + cleared + ' 项'}
                {back > 0 && ' · 已恢复 ' + back + ' 项'}
                {rows.length > included.length &&
                  ' · 按选择保留 ' + (rows.length - included.length) + ' 项'}
                {skipped > 0 && ' · 已跳过 ' + skipped + ' 项'}
                {unknown > 0 && ' · 待核实 ' + unknown + ' 项'}
              </span>
            )
          })}
        </div>
        {error && (
          <div role="alert" className="pc-alert">
            {error}
          </div>
        )}
        <div className="care-buttons">
          <button
            className="blackbtn care-go"
            data-testid="recommend-done"
            disabled={busy}
            onClick={() => setReceipts(undefined)}
          >
            完成
          </button>
          {restorable.length > 1 && (
            <button
              className="softbtn care-go"
              data-testid="recommend-restore-all"
              disabled={busy}
              onClick={() => void restore(restorable.map((r) => r.id))}
            >
              {busy ? '正在恢复…' : '全部恢复'}
            </button>
          )}
        </div>
        {receipts.length > 0 && (
          <details
            className="care-log"
            open={other > 0 || receipts.length === 1}
          >
            <summary>查看明细 · {receipts.length} 项</summary>
            <p>
              这些记录也保存在「项目清理」中。恢复时不会覆盖同名文件。
            </p>
            {receipts.map((row) => (
              <ReceiptLine
                key={row.id}
                receipt={row}
                restoreTestId="recommend-restore"
                restore={(id) => void restore([id])}
                busy={busy}
              />
            ))}
          </details>
        )}
      </section>
    )
  }
  if (!data)
    return (
      <Start
        title="看看现在能清理多少"
        detail="扫描只读取信息，确认前不移动文件。"
        notice={issue}
        label="重新扫描"
        start={refresh}
      />
    )
  const items = data.items
  const selected = chosen(items, skip)
  const count = selected.length
  const total = selected.reduce((n, row) => n + row.bytes, 0)
  const found = items.reduce((n, row) => n + row.bytes, 0)
  // Nothing is preselected, as opposed to everything being skipped by hand.
  const optional = !count && !chosen(items, emptyExclusions()).length
  const categories = groups(items)
  const retained = [...(data.retained ?? []), ...(data.observed ?? [])]
  return (
    <section className="pc-page rec-summary care-results" aria-label="清理建议">
      <header className="care-hero">
        <Orb state="found">
          {items.length ? (
            <>
              <b>{bytes(count ? total : found)}</b>
              <small>{count ? '可清理' : '可选择'}</small>
            </>
          ) : (
            <Glyph name={data.projects ? 'check' : 'folder'} />
          )}
        </Orb>
        <div>
          <h1 aria-live="polite">
            {count
              ? '可以清理 ' + bytes(total)
              : items.length
                ? optional
                  ? '找到 ' + bytes(found) + '，由你决定是否清理'
                  : '已全部跳过，未选择文件'
                : data.warnings.length
                  ? '已核实的范围内没有可清理的文件'
                  : data.projects
                    ? '没有需要清理的文件'
                    : '没有找到可以检查的项目'}
          </h1>
          <p>
            已检查 {data.projects} 个项目
            {count > 0 && '，选中 ' + count + ' 项'}
            {found > total &&
              count > 0 &&
              '，另有 ' + bytes(found - total) + ' 可自行选择'}
            。源码、会话和有改动的工作树会保留，程序不会被停止。
          </p>
          {issue && <p role="status">{issue}</p>}
          <div className="care-buttons">
            {items.length ? (
              <button
                className="blackbtn care-go"
                disabled={!count}
                data-testid="recommend-review"
                onClick={() => setOpen({})}
              >
                查看并清理
              </button>
            ) : (
              <button className="softbtn care-go" onClick={manual}>
                单独检查项目
              </button>
            )}
          </div>
        </div>
      </header>
      {categories.length > 0 && (
        <div className="care-choices">
          {categories.map(({ label, rows, total }) => {
            const active = chosen(rows, skip)
            const n = active.length
            const size = active.reduce((sum, row) => sum + row.bytes, 0)
            return (
              <article key={label} className="care-choice" data-skip={!n}>
                <label>
                  <span className="care-symbol">
                    <Glyph name={about[label].icon} />
                  </span>
                  <span>
                    <strong>{label}</strong>
                    <b>{bytes(n ? size : total)}</b>
                  </span>
                  <input
                    type="checkbox"
                    checked={n === rows.length}
                    data-testid="recommend-choice"
                    aria-label={'选择' + label}
                    ref={(el) => {
                      if (el) el.indeterminate = n > 0 && n < rows.length
                    }}
                    onChange={(e) =>
                      update(
                        toggleRows(items, skip, rows, e.target.checked, true),
                      )
                    }
                  />
                </label>
                <p>
                  {about[label].text}
                  {about[label].risk}。
                </p>
                <footer>
                  <small>
                    {n === 0
                      ? (rows.some((r) => r.suggested !== false)
                          ? '已跳过 '
                          : '未选择 ') +
                        rows.length +
                        ' 项'
                      : '已选 ' + n + '/' + rows.length + ' 项'}
                  </small>
                  <button
                    className="softbtn"
                    aria-label={'查看' + label}
                    onClick={() => setOpen({ focus: label })}
                  >
                    查看
                  </button>
                </footer>
              </article>
            )
          })}
        </div>
      )}
      <Findings rows={retained} scan={scans[0]} drill={drill} />
      {(retained.length > 0 || data.warnings.length > 0) && (
        <div className="rec-disclosures">
          <Preserved rows={retained} scans={scans} />
          {data.warnings.length > 0 && (
            <details>
              <summary>仅覆盖部分项目 · 查看原因</summary>
              {data.warnings.map((w) => (
                <p key={w}>{w}</p>
              ))}
            </details>
          )}
        </div>
      )}
      {open && (
        <Review
          focus={open.focus}
          skip={skip}
          update={update}
          data={data}
          refresh={refresh}
          close={() => setOpen(undefined)}
          finish={(rows, problem) => {
            setOpen(undefined)
            setBatch(items)
            setReceipts(rows)
            setError(problem ?? '')
            invalidate()
          }}
        />
      )}
    </section>
  )
}
