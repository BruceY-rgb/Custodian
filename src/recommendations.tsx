import { useEffect, useRef, useState } from 'react'
import { command } from './bridge'
import { Glyph } from './glyph'
import { ReceiptLine, type ProjectReceipt } from './project-cleanup'
import {
  bytes,
  type Recommendations,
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
      row.bytes !== item.bytes
    )
      return false
    selected.delete(item.id)
  }
  return plan.bytes === selection.reduce((total, row) => total + row.bytes, 0)
}

function Review({
  data,
  refresh,
  close,
  finish,
}: {
  data: Recommendations
  refresh: () => void
  close: () => void
  finish: (rows: ProjectReceipt[], error?: string) => void
}) {
  const dialog = useRef<HTMLDialogElement>(null)
  const [ids, setIds] = useState(
    () => new Set(data.items.map((item) => item.id)),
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
      <h2 id="rec-title">将所选旧安装包移入废纸篓？</h2>
      <p>保留当前版本、源码和会话记录。取消勾选即可保留某个旧版本。</p>
      <div className="pc-caution">
        旧包可能是唯一副本，请确认不再需要。移入废纸篓不会立即释放等量空间。
      </div>
      <div className="pc-rows">
        {data.items.map((item) => (
          <label className="pc-row" key={item.id}>
            <input
              type="checkbox"
              data-testid="recommend-include"
              checked={ids.has(item.id)}
              disabled={moving || checking}
              onChange={(e) => {
                const next = new Set(ids)
                if (e.target.checked) next.add(item.id)
                else next.delete(item.id)
                setPreview(undefined)
                setError('')
                setIds(next)
              }}
            />
            <span>
              <strong>{item.path.split('/').pop()}</strong>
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
          取消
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
  data,
  issue,
  refresh,
  invalidate,
  manual,
}: {
  data?: Recommendations
  issue?: string
  refresh: () => void
  invalidate: () => void
  manual: () => void
}) {
  const [open, setOpen] = useState(false)
  const [receipts, setReceipts] = useState<ProjectReceipt[]>()
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  async function restore(receiptId: string) {
    setBusy(true)
    setError('')
    try {
      const restored = await command<ProjectReceipt>({
        action: 'restore_project',
        receiptId,
      })
      setReceipts((rows) =>
        rows?.map((r) => (r.id === receiptId ? restored : r)),
      )
    } catch (e) {
      setError(String(e))
    } finally {
      setBusy(false)
    }
  }
  if (receipts)
    return (
      <section className="pc-page pc-result" data-testid="recommend-result">
        <div className="pc-actions">
          <h2 role="status">
            本次清理 · 可恢复 {receipts.filter((r) => r.canRestore).length} 项
          </h2>
          <button className="softbtn" disabled={busy} onClick={refresh}>
            重新扫描
          </button>
        </div>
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
            restore={restore}
            busy={busy}
          />
        ))}
      </section>
    )
  const count = data?.items.length ?? 0
  return (
    <section className="pc-page rec-summary" aria-label="清理建议">
      <div className="rec-line">
        <span className="rec-icon">
          <Glyph name="scan" />
        </span>
        <div>
          <h2>
            {count
              ? '建议回收 ' + count + ' 份旧安装包 · ' + bytes(data!.bytes)
              : !data
                ? '重新扫描以获取清理建议'
                : data.warnings.length
                  ? '已核实范围内暂无建议'
                  : '没有发现可回收的旧安装包'}
          </h2>
          {data && (
            <p>
              全部所选来源 · 已检查 {data.projects} 个 Git 项目 · 保留{' '}
              {data.protected} 个其他 DMG
            </p>
          )}
          {count > 0 && (
            <p>
              包名匹配、版本较旧、当前包仍在，旧包已被 Git
              忽略。可在确认前调整。
            </p>
          )}
          {issue && <p role="status">{issue}</p>}
          {!!data?.warnings.length && (
            <details>
              <summary>仅覆盖部分项目 · 查看原因</summary>
              {data.warnings.map((w) => (
                <p key={w}>{w}</p>
              ))}
            </details>
          )}
        </div>
        {count ? (
          <button
            className="blackbtn"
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
      {open && data && (
        <Review
          data={data}
          refresh={refresh}
          close={() => setOpen(false)}
          finish={(rows, problem) => {
            setOpen(false)
            setReceipts(rows)
            setError(problem ?? '')
            invalidate()
          }}
        />
      )}
    </section>
  )
}
