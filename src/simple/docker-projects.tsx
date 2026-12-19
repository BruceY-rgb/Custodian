import { useMemo, useState } from 'react'
import { time } from '../workspace-model'
import { Paged } from './cache-list'
import { dockerSize, type DockerGroup, type DockerRow } from './docker-model'
import { projectInventory } from './docker-project-model'
import './docker-projects.css'

type Props = {
  groups: DockerGroup[]
  targets: ReadonlySet<DockerRow>
  preview?: (row: DockerRow) => void
  kept: ReadonlySet<string>
  reviewed: ReadonlySet<string>
  busy?: boolean
  onKeep: (key: string, keep: boolean) => void
  onReview: (key: string) => void
}

const labels = { images: '镜像', containers: '容器', volumes: '卷' }
const measures = { images: '镜像独占估计', containers: '退出容器可写层', volumes: '卷占用' }
const evidence = {
  label: 'Compose 标签', reference: '按容器引用归集', shared: '跨项目引用', unknown: '缺少一致的项目依据',
}

function References({ row, byKey }: {
  row: DockerRow, byKey: ReturnType<typeof projectInventory>['byKey']
}) {
  if (!row.refKeys || row.refKeys.some(key => !byKey.has(key)))
    return <small className="docker-warning">引用关系未完整核实</small>
  if (!row.refKeys.length) return <small>没有容器引用</small>
  return <details className="docker-links">
    <summary>{row.containerState ? '使用的镜像和卷' : '引用此项的容器'} · {row.refKeys.length}</summary>
    {row.refKeys.map(key => {
      const { kind, row: ref } = byKey.get(key)!
      return <small key={key} data-reference={kind}>
        {labels[kind]}　{ref.name} · {kind === 'containers' ? ref.detail : ref.projectNames?.join('、') || '归属未核实'}
        {kind === 'containers' && ' · ' + (ref.project || '归属未核实')}
      </small>
    })}
  </details>
}

export function DockerProjects({ groups, targets, preview, kept, reviewed, onKeep, onReview, busy }: Props) {
  const { sections, byKey, incomplete, otherContainers, total } = useMemo(() => projectInventory(groups), [groups])
  const [open, setOpen] = useState<Set<string>>(new Set())
  return <div className="docker-projects">
    <p className="docker-policy">按 Compose 标签和容器引用归集。共享资源只列一次，镜像独占估计扣除镜像间共享层。
      {otherContainers > 0 && `另有 ${otherContainers} 个非退出容器只参与引用核对。`}
      <small role="status">本次已复核 {reviewed.size} / {total} 项 · 复核标记仅记录进度，删除需另行确认。</small>
      {incomplete && <small className="docker-warning">部分数据未核实，仅列出已读取的对象和已确认退出的容器。请重新扫描。</small>}
    </p>
    {!total && !incomplete && <p className="docker-policy">没有镜像、已退出容器或卷。</p>}
    {sections.map(({ id, label, type, items, stats }) => {
      const expanded = open.has(id)
      return <section key={id} className="docker-group" data-project-group={type}>
        <button className="docker-toggle" aria-expanded={expanded} onClick={() => {
          const next = new Set(open)
          if (expanded) next.delete(id)
          else next.add(id)
          setOpen(next)
        }}>
          <span><b>{label}</b><small>{items.filter(({ row }) => reviewed.has(row.key)).length} / {items.length} 项已复核</small></span>
          {stats.map(({ kind, count, bytes }) => <span key={kind} className="docker-number" data-project-metric={kind}>
            <small>{measures[kind]} · {count}</small>{count ? dockerSize(bytes) : '—'}
          </span>)}
          <span className="disclose" aria-hidden="true">›</span>
        </button>
        {expanded && <div className="docker-rows">
          <Paged rows={items} render={({ kind, row }) => {
            const done = reviewed.has(row.key)
            const marked = kept.has(row.key)
            return <div key={row.key} className="docker-record" data-project-item={kind}>
              <div>
                <b>{labels[kind]}　{row.name}</b>
                <small>{[evidence[row.projectEvidence ?? 'unknown'], type === 'shared' && row.projectNames?.join('、'),
                  kind === 'containers' && row.project, row.detail, row.at != null && '退出于 ' + time(row.at),
                  kind === 'images' && '镜像大小 ' + dockerSize(row.bytes)].filter(Boolean).join(' · ')}</small>
                <small>{marked && '已保留 · '}{row.reason}</small>
                <References row={row} byKey={byKey} />
              </div>
              <span className="docker-number"><small>{measures[kind]}</small>
                {dockerSize(kind === 'images' ? row.uniqueBytes : row.bytes)}</span>
              <div className="docker-actions">
                <button className="docker-keep docker-reviewed" aria-pressed={done}
                  aria-label={`${done ? '撤销复核' : '标记已复核'} ${row.name}`}
                  onClick={() => onReview(row.key)}>{done ? '✓ 已复核' : '标记复核'}</button>
                <button className="docker-keep" aria-pressed={marked} disabled={busy}
                  aria-label={`${marked ? '取消保留' : '保留'} ${row.name}`}
                  onClick={() => onKeep(row.key, !marked)}>{marked ? '取消保留' : '保留'}</button>
                {preview && targets.has(row) && <button className="docker-preview manual" disabled={busy}
                  aria-label={`核对删除 ${row.name}`} onClick={() => preview(row)}>核对删除</button>}
              </div>
            </div>
          }} />
        </div>}
      </section>
    })}
    <footer>项目仅按 Compose 名称区分，同名项目可能合并。无引用的卷仍可能包含数据库。复核标记在重新扫描后清空。</footer>
  </div>
}
