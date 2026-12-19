import { useMemo, useState, type ReactNode } from 'react'
import type { Item } from './api'
import { bytes, type EditorNotice, type Observation } from '../workspace-model'
import { cacheGroups, productOf } from './products'
import { fullPath } from './review'

const PAGE = 50

export function EditorNoticeBar({ notices, busy, rescan }: {
  notices: EditorNotice[]
  busy: boolean
  rescan: () => void
}) {
  if (!notices.length) return null
  return <div className="editor-notice" data-testid="editor-notice">
    <div role="status">
      {notices.map(({ editor, state }) => <p key={editor}>
        {state === 'running'
          ? <>扫描时 <b>{editor} 正在运行</b>。请保存工作并完全退出 {editor} 后重新扫描。</>
          : state === 'busy'
            ? <><b>{editor} 目录被占用</b>。请退出相关程序后重新扫描。</>
            : <>无法确认 <b>{editor} 的占用状态</b>。已保留相关文件，请稍后重新扫描。</>}
      </p>)}
    </div>
    <button disabled={busy} onClick={rescan}>重新扫描</button>
  </div>
}

// Paging limits DOM work only. Selection and preview use the complete inventory.
export function Paged<T>({ rows, render }: { rows: T[]; render: (row: T) => ReactNode }) {
  const [index, setIndex] = useState(0)
  const pages = Math.ceil(rows.length / PAGE)
  const page = Math.min(index, Math.max(0, pages - 1))
  return <>
    {pages > 1 && <div className="file-pages">
      <button disabled={!page} onClick={() => setIndex(page-1)}>上一页</button>
      <span>{page+1} / {pages} · 共 {rows.length} 项</span>
      <select aria-label="跳至指定页" value={page} onChange={e => setIndex(Number(e.target.value))}>
        {Array.from({length:pages},(_,p) => <option key={p} value={p}>第 {p+1} 页</option>)}
      </select>
      <button disabled={page+1 === pages} onClick={() => setIndex(page+1)}>下一页</button>
    </div>}
    {rows.slice(page*PAGE, (page+1)*PAGE).map(render)}
  </>
}

type Props = {
  rows: Item[]
  held: Observation[]
  chosen: Set<string>
  busy: boolean
  pick: (rows: Item[], on: boolean) => void
  render: (i: Item) => ReactNode
}

export function CacheList({ rows, held, chosen, busy, pick, render }: Props) {
  const groups = useMemo(() => cacheGroups(rows, held), [rows,held])
  const [open, setOpen] = useState(new Set<string>())
  return <>{groups.map(({ label, files, kept, eligible, occupied, unknown }) => {
    const expanded = open.has(label)
    const selected = files.filter(i => chosen.has(i.id)).length
    const all = files.length > 0 && files.length === selected
    const warning = label === '过期扩展' ? '仅移走已标记移除的版本目录。恢复目录不会重新启用扩展。'
      : label === '图形缓存' ? '每项会移动整个图形缓存目录。下次使用时应用可能需要重新生成缓存。'
      : label === '插件目录缓存' ? '仅移走远程插件列表的本地副本，已安装的插件会保留。'
      : label === '组件缓存' ? '再次安装或更新组件时可能需要重新下载。'
      : label === '旧日志' ? '诊断记录可能是唯一副本。' : label === '扩展安装包' ? '离线重装可能需要安装包。' : ''
    return <section key={label} className="cache-group" data-kind={label}>
      <div className="cache-line">
        <button className="cache-toggle" role="checkbox" aria-label={(all ? '取消全选' : '全选') + label}
          aria-checked={all || (selected ? 'mixed' : false)} disabled={busy || !files.length} onClick={() => pick(files,!all)}>
          <span className={'ck' + (all ? ' on' : selected ? ' partial' : '')} />
        </button>
        <button className="cache-open" aria-expanded={expanded} onClick={() => {
          setOpen(previous => {
            const next = new Set(previous)
            if (!next.delete(label)) next.add(label)
            return next
          })
        }}>
          <span className="cache-name"><b>{label}</b>
            <small>{files.length ? `已选 ${selected}/${files.length} 项` : '全部保留'}{files.length && kept.length ? ` · 保留 ${kept.length} 项` : ''}</small>
          </span>
          <span className="cache-size"><b>{unknown && !occupied ? '占用未知' : (unknown ? '已统计 ' : '占用 ') + bytes(occupied)}</b>
            <small>{files.length ? '可选 ' + bytes(eligible) : '查看原因'}</small>
          </span>
          <span className="disclose" aria-hidden="true">›</span>
        </button>
      </div>
      {warning && !!files.length && <p className="cache-warning">{warning}</p>}
      {expanded && <div className="cache-files">
        <Paged rows={files} render={render} />
        {!!kept.length && <details className="note" open={!files.length}>
          <summary>已保留 {kept.length} 项 · 查看原因</summary>
          <Paged rows={kept} render={r => <div className="item" key={JSON.stringify([r.root,r.path,r.kind])}>
            <div className="m"><b>{productOf(r.kind)} · {r.reason}</b>
              <span>{r.path ? fullPath({ root:r.root, path:r.path }) : r.root}</span></div>
            <em>{r.bytes == null ? '未知' : bytes(r.bytes)}</em>
          </div>} />
        </details>}
      </div>}
    </section>
  })}</>
}
