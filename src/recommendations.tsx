import { useEffect, useMemo, useRef, useState } from 'react'
import { command } from './bridge'
import { Glyph } from './glyph'
import { ReceiptLine, type ProjectReceipt } from './project-cleanup'
import {
  bytes,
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
function category(item: Row) {
  return item.kind === '编译缓存' ? '编译缓存' : '旧安装包'
}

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
export type Exclusions = { kinds: Set<string>; files: Set<string> }
export const emptyExclusions = (): Exclusions => ({
  kinds: new Set(),
  files: new Set(),
})
const fileKey = (row: Row) => JSON.stringify([row.root, row.kind, row.path])
export function chosen(rows: Row[], skip: Exclusions) {
  return rows.filter(
    (r) =>
      r.selectable && !skip.kinds.has(r.kind) && !skip.files.has(fileKey(r)),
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
  const kind = rows[0].kind
  if (whole) {
    if (checked) kinds.delete(kind)
    else kinds.add(kind)
  } else if (checked && kinds.delete(kind)) {
    for (const row of all) if (row.kind === kind) files.add(fileKey(row))
  }
  for (const row of rows) {
    if (checked) files.delete(fileKey(row))
    else files.add(fileKey(row))
  }
  return { kinds, files }
}

function Review({
  skip,
  update,
  data,
  refresh,
  close,
  finish,
}: {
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
      <h2 id="rec-title">将所选文件移入废纸篓？</h2>
      <p>取消勾选即可保留。同一窗口和扫描范围内会记住排除项。</p>
      <div className="pc-caution">
        {categories.some((g) => g.label === '旧安装包') &&
          '旧安装包可能是唯一副本。'}
        {categories.some((g) => g.label === '编译缓存') &&
          '清理缓存后，下次编译可能稍慢。'}
        废纸篓内的文件仍占用空间。
      </div>
      {categories.length > 1 && (
        <div className="rec-categories">
          {categories.map(({ rows, label, total }) => {
            const selected = rows.filter((row) => ids.has(row.id)).length
            return (
              <label key={label}>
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
                {label} · {selected}/{rows.length} · 共 {bytes(total)}
              </label>
            )
          })}
        </div>
      )}
      <div className="pc-rows">
        {data.items.map((item) => (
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
              <small>{category(item)}</small>
              <code dir="ltr">
                {item.root}/{item.path}
              </code>
            </span>
            <b>{bytes(item.bytes)}</b>
          </label>
        ))}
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
            ? '正在逐项核验…'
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
          返回调整
        </button>
        <button
          className="blackbtn"
          data-testid="recommend-execute"
          disabled={moving || !preview}
          onClick={() => void execute()}
        >
          确认移入废纸篓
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
}: {
  scans?: Scan[]
  exclusions?: Exclusions
  onExclusions?: (next: Exclusions) => void
  data?: Recommendations
  issue?: string
  refresh: () => void
  invalidate: () => void
  manual: () => void
}) {
  const [local, setLocal] = useState(emptyExclusions)
  const skip = exclusions ?? local
  const update = onExclusions ?? setLocal
  const [open, setOpen] = useState(false)
  const [batch, setBatch] = useState<Row[]>([])
  const [receipts, setReceipts] = useState<ProjectReceipt[]>()
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  const restorable = receipts?.filter((row) => row.canRestore) ?? []
  const restoring = useRef(false)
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
    const other = receipts.length - restorable.length - restored
    return (
      <section className="pc-page pc-result" data-testid="recommend-result">
        <div className="pc-actions">
          <h2 role="status">
            已移入 {restorable.length} 项 · 已恢复 {restored} 项
            {other > 0 && ' · 跳过或待核实 ' + other + ' 项'}
          </h2>
          {restorable.length > 1 && (
            <button
              className="blackbtn"
              data-testid="recommend-restore-all"
              disabled={busy}
              onClick={() => void restore(restorable.map((r) => r.id))}
            >
              {busy ? '正在恢复…' : '全部恢复'}
            </button>
          )}
          <button className="softbtn" disabled={busy} onClick={refresh}>
            重新扫描
          </button>
        </div>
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
            const unknown = included.length - moved - back - skipped
            return (
              <span key={label}>
                <strong>{label}</strong>
                {moved > 0 && ' · 已移入 ' + moved + ' 项'}
                {back > 0 && ' · 已恢复 ' + back + ' 项'}
                {rows.length > included.length &&
                  ' · 按选择保留 ' + (rows.length - included.length) + ' 项'}
                {skipped > 0 && ' · 已跳过 ' + skipped + ' 项'}
                {unknown > 0 && ' · 待核实 ' + unknown + ' 项'}
              </span>
            )
          })}
        </div>
        <p>
          可在「项目清理」中查看记录。废纸篓里的文件仍占空间，恢复时不会覆盖同名文件。
        </p>
        {error && (
          <div role="alert" className="pc-alert">
            {error}
          </div>
        )}
        {receipts.map((row) => (
          <ReceiptLine
            key={row.id}
            receipt={row}
            restoreTestId="recommend-restore"
            restore={(id) => void restore([id])}
            busy={busy}
          />
        ))}
      </section>
    )
  }
  const items = data?.items ?? []
  const selected = chosen(items, skip)
  const count = selected.length
  const total = selected.reduce((n, row) => n + row.bytes, 0)
  const categories = groups(data?.items ?? [])
  const retained = [...(data?.retained ?? []), ...(data?.observed ?? [])]
  return (
    <section className="pc-page rec-summary" aria-label="清理建议">
      <div className="rec-line">
        <span className="rec-icon">
          <Glyph name="scan" />
        </span>
        <div>
          <p>
            全部所选来源 ·{' '}
            {data ? '已检查 ' + data.projects + ' 个项目' : '尚无有效建议'}
          </p>
          <h2 aria-live="polite">
            {count
              ? '建议回收 ' +
                count +
                (categories.length === 1 && categories[0].label === '旧安装包'
                  ? ' 份旧安装包'
                  : ' 个文件') +
                ' · ' +
                bytes(total)
              : items.length
                ? '已全部跳过，未选择文件'
                : !data
                  ? '重新扫描以获取清理建议'
                  : data.warnings.length
                    ? '已核实范围内暂无建议'
                    : data.projects
                      ? '没有发现可推荐的安装包或编译缓存'
                      : '没有找到可以检查的项目'}
          </h2>
          <p>源码、会话和项目副本会保留，程序不会被停止。</p>
          {issue && <p role="status">{issue}</p>}
        </div>
        {items.length ? (
          <button
            className="blackbtn"
            disabled={!count}
            data-testid="recommend-review"
            onClick={() => setOpen(true)}
          >
            查看清理建议
          </button>
        ) : (
          <button className="softbtn" onClick={data ? manual : refresh}>
            {data ? '单独检查项目' : '重新扫描'}
          </button>
        )}
      </div>
      {categories.length > 0 && (
        <div className="care-choices">
          {categories.map(({ label, rows, total }) => {
            const active = chosen(rows, skip)
            const n = active.length
            const size = active.reduce((sum, row) => sum + row.bytes, 0)
            const cache = label === '编译缓存'
            return (
              <label key={label} className="care-choice" data-skip={!n}>
                <span className="care-symbol">
                  <Glyph name={cache ? 'chip' : 'disk'} />
                </span>
                <span>
                  <strong>
                    {label} · {n || rows.length} 项 · {bytes(n ? size : total)}
                  </strong>
                  <small>
                    {n === 0 ? '已跳过' : n < rows.length ? '已选部分' : '已选'}{' '}
                    ·{' '}
                    {cache
                      ? '下次编译可能稍慢'
                      : '已有当前版本，旧包可能是唯一副本'}
                  </small>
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
            )
          })}
        </div>
      )}
      {(retained.length > 0 || !!data?.warnings.length) && (
        <div className="rec-disclosures">
          <Preserved rows={retained} scans={scans} />
          {!!data?.warnings.length && (
            <details>
              <summary>仅覆盖部分项目 · 查看原因</summary>
              {data.warnings.map((w) => (
                <p key={w}>{w}</p>
              ))}
            </details>
          )}
        </div>
      )}
      {open && data && (
        <Review
          skip={skip}
          update={update}
          data={data}
          refresh={refresh}
          close={() => setOpen(false)}
          finish={(rows, problem) => {
            setOpen(false)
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
