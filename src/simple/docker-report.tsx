import { useEffect, useMemo, useRef, useState } from 'react'
import { time } from '../workspace-model'
import { Agent } from './agent'
import { Paged } from './cache-list'
import {
  dockerSize as size, matchesPreview, reviewGroup, type DockerActions, type DockerGroup, type DockerOutcome,
  type DockerPreview, type DockerReport, type DockerRow,
} from './docker-model'
import './docker-report.css'
import { DockerProjects } from './docker-projects'

export type { DockerActions, DockerOutcome, DockerPreview, DockerReport } from './docker-model'

type Retention = {
  busy?: boolean
  kept: ReadonlySet<string>
  onKeep: (key: string, keep: boolean) => void
}

const labels = { images: '镜像', containers: '容器', volumes: '卷', cache: '内置构建缓存' }
const states = { review: '待复核', protected: '已保护', unknown: '待核实' }
const hints = {
  images: '仅推荐已核实的悬空镜像。带标签的无引用镜像可手动删除，请先确认能重新构建或拉取。',
  containers: '仅统计可写层。已退出的容器仍可能有未保存的数据。',
  volumes: '无引用的卷也可能保存数据库。所有卷都受保护。',
  cache: '仅可逐条核对超过 7 天未使用、不可变且没有子项依赖的缓存。状态未知时不清理。保留子项会保护它依赖的父层。',
}

function details(kind: DockerGroup['kind'], row: DockerRow) {
  switch (kind) {
    case 'cache':
      return [row.subtype, row.mutable == null ? '可变性未知' : row.mutable ? '可变' : '不可变',
        '末次使用 ' + (row.at == null ? '未知' : time(row.at))]
    case 'containers':
      return [row.at != null && '退出于 ' + time(row.at), '挂载 ' + (row.refs ?? '未知'), row.project || '归属未知']
    case 'images':
      return ['容器引用 ' + (row.refs ?? '未知'), '镜像间独占估计 ' + size(row.uniqueBytes)]
    case 'volumes':
      return ['引用 ' + (row.refs ?? '未知')]
  }
}

type GroupProps = Retention & {
  group: DockerGroup
  model: ReturnType<typeof reviewGroup>
  preview?: (row: DockerRow) => void
}

function Group({ group, kept, onKeep, model, preview, busy }: GroupProps) {
  const { kind, rows, warning } = group
  const [open, setOpen] = useState(false)
  const { byKey, blockedBy, review, eligible, recordBytes, safeBytes, protectedBytes, dangling, unreferenced, unknown } = model
  const { manual } = model
  const complete = !warning && !unknown
  const summary = [
    kind === 'images' && (complete || unreferenced) && `${unreferenced} 个镜像没有容器引用`,
    kind === 'images' && (complete || dangling) && `${dangling} 个悬空镜像`,
    kind === 'volumes' && (complete || unreferenced) && `${unreferenced} 个卷无引用`,
    unknown && `${unknown} 项待核实`,
    warning && !review.length ? '复核数量未核实'
      : kind === 'cache' ? `${review.length} 条旧缓存待复核 · 记录大小 ${size(recordBytes)}`
      : `${review.length} 项待复核`,
    preview && manual.size > 0 && `${manual.size} 项仅可手动删除`,
    preview && eligible.size > 0 && `${eligible.size} 条可单独核对清理`,
  ].filter(Boolean).join(' · ')

  return <section className="docker-group" data-docker-kind={kind}>
    <button className="docker-toggle" aria-expanded={open} onClick={() => setOpen(!open)}>
      <span>
        <b>{labels[kind]}</b>
        <span className="docker-count">{warning && !rows.length ? '未完整读取' : `${warning ? '已读取 ' : ''}${rows.length} 项`}</span>
        <small aria-live="polite">{summary}</small>
        {warning && <small className="docker-warning">{warning}</small>}
      </span>
      <span className="docker-number" data-docker-metric="total"><small>占用</small>{size(group.bytes)}</span>
      <span className="docker-number" data-docker-metric="reclaimable"><small>Docker 估计可回收</small>{size(group.reclaimable)}</span>
      <span className="docker-number" data-docker-metric="safe"><small>安全可清理</small>{safeBytes == null ? '未核实' : size(safeBytes)}</span>
      <span className="docker-number" data-docker-metric="protected"><small>受保护空间</small>{protectedBytes == null ? '未核实' : size(protectedBytes)}</span>
      <span className="disclose" aria-hidden="true">›</span>
    </button>
    {open && <div className="docker-rows">
      <p>{hints[kind]}</p>
      <Paged rows={manual.size || eligible.size
        ? [...eligible, ...manual, ...rows.filter(row => !eligible.has(row) && !manual.has(row))] : rows} render={row => {
        const marked = kept.has(row.key)
        const blockers = blockedBy.get(row.key)
        const state = marked || (blockers && row.state === 'review') ? 'protected' : row.state
        const parents = row.parents?.map(key => byKey.get(key)?.name ?? '未核实')
        return <div className="docker-record" key={row.key}
          data-mutable={kind === 'cache' ? row.mutable ?? 'unknown' : undefined}
          data-eligible={kind === 'cache' ? eligible.has(row) : undefined}
          data-children={kind === 'cache' ? model.childrenCount.get(row.key) ?? 0 : undefined}>
          <div>
            <b>{row.name}</b>
            <small>{[row.detail, ...details(kind, row)].filter(Boolean).join(' · ')}</small>
            <small><strong data-state={state}>{manual.has(row) ? '仅手动删除' : eligible.has(row) ? '推荐清理' : states[state]}</strong>
              {marked && ' · 已标记保留'}
              {blockers && row.state === 'review' && ' · 保留项仍依赖'}
              {' · '}{row.reason}
              {state === 'review' && model.childrenCount.has(row.key) && ' · 有子项依赖，不能单独清理'}
            </small>
            {(!!parents?.length || blockers) && <details>
              <summary>依赖关系{blockers && ` · ${blockers.length} 个子项阻止复核`}</summary>
              {!!parents?.length && <p>依赖的父层　{parents.join('、')}</p>}
              {blockers && <p>阻止复核的子项　{blockers.join('、')}</p>}
            </details>}
          </div>
          <span className="docker-number">{kind === 'containers' && <small>可写层</small>}{size(row.bytes)}</span>
          <div className="docker-actions">
            <button className="docker-keep" disabled={busy} aria-pressed={marked}
              aria-label={`${marked ? '取消保留' : '保留'} ${row.name}`} onClick={() => onKeep(row.key, !marked)}>
              {marked ? '取消保留' : '保留'}
            </button>
            {preview && manual.has(row) && <button className="docker-preview manual" disabled={busy}
              aria-label={`核对删除 ${row.name}`} onClick={() => preview(row)}>核对删除</button>}
            {preview && eligible.has(row) && <button className="docker-preview" disabled={busy}
              aria-label={`核对清理 ${row.name}`} onClick={() => preview(row)}>核对清理</button>}
          </div>
        </div>
      }} />
    </div>}
  </section>
}

type Review = { row: DockerRow, actions: DockerActions } & (
  | { phase: 'checking' | 'executing' | 'cancelling' }
  | { phase: 'confirm', plan: DockerPreview, deadline?: number }
)

function ConfirmDeletion({ review, finish }: { review: Review, finish: (submit: boolean) => void }) {
  const dialog = useRef<HTMLDialogElement>(null)
  const [accepted, setAccepted] = useState(false)
  const [expired, setExpired] = useState(false)
  const deadline = review.phase === 'confirm' ? review.deadline : undefined
  useEffect(() => {
    if (deadline == null) return
    const timeout = window.setTimeout(() => setExpired(true), deadline - Date.now())
    return () => window.clearTimeout(timeout)
  }, [deadline])
  useEffect(() => {
    const element = dialog.current!
    element.showModal()
    return () => element.close()
  }, [])
  const { row, phase } = review
  const ready = phase === 'confirm'
  const kind = row.key.startsWith('containers:') ? 'containers' : row.key.startsWith('images:') ? 'images' : 'cache'
  const cache = kind === 'cache'
  const noun = kind === 'containers' ? '已退出的容器' : '本地镜像'
  return <dialog className="docker-confirm" ref={dialog} aria-labelledby="docker-confirm-title"
    onKeyDown={event => { if (event.key === 'Escape') event.stopPropagation() }}
    onCancel={event => { event.preventDefault(); if (ready) finish(false) }}>
    <h2 id="docker-confirm-title">{cache ? '清理这一条构建缓存？' : `删除这个${noun}？`}</h2>
    <small>本机 Docker Desktop{cache ? ' · 内置构建器' : ' · 单项删除'}</small>
    <div className="docker-target">
      {!cache && <b>{row.name}</b>}
      <small>{row.key.slice(row.key.indexOf(':') + 1)}</small>
      <b>{kind === 'containers' ? '可写层' : cache ? '记录大小' : '镜像大小'} {size(row.bytes)}</b>
      <small>{details(kind, row).filter(Boolean).join(' · ')}</small>
      {kind === 'images' && !!row.aliases?.length && <div className="docker-aliases">
        <small>关联标签和摘要</small>{row.aliases.map(name => <small key={name}>{name}</small>)}
      </div>}
    </div>
    {ready ? <>
      {cache ? <p>缓存未共享，也没有子项依赖。清理后，下次构建可能更慢。记录大小不代表 Mac 能释放的空间。</p>
        : kind === 'containers' ? <p>容器的配置、日志和可写层将被删除，未保存的修改会丢失。保留镜像、卷和宿主机挂载目录。</p>
        : <p>移除本地镜像及关联标签，之后可能需要重新构建或拉取。{row.multiPlatform && '此次操作针对整个本地镜像索引。'}{(row.tagCount ?? 0) > 1 && '多个标签可能导致 Docker 拒绝删除。'}不会强制删除或移除父镜像。</p>}
      {expired ? <p role="alert" className="docker-warning">预览已过期，请取消后重新核对。</p>
        : review.plan.ttlSeconds && <small>本次预览有效期为 {review.plan.ttlSeconds} 秒。</small>}
      <label><input type="checkbox" disabled={expired} checked={accepted && !expired}
        onChange={event => setAccepted(event.target.checked)} />
        {cache ? '我知道这条缓存不会移入废纸篓，清理后无法撤销' : '我已核对目标，了解永久删除无法撤销'}</label>
      <div className="docker-buttons">
        <button onClick={() => finish(false)}>取消</button>
        <button disabled={!accepted || expired} onClick={() => {
          if (deadline != null && Date.now() >= deadline) setExpired(true)
          else if (accepted && !expired) finish(true)
        }}>{cache ? '永久清理这条缓存' : kind === 'containers' ? '永久删除此容器' : '永久删除此镜像'}</button>
      </div>
    </> : <p role="status">{phase === 'checking' ? '正在核对目标和引用关系…'
      : phase === 'executing' ? '正在清理并核实结果…' : '正在取消…'}</p>}
  </dialog>
}

// Navigating away can unmount the card without discarding its scan. A completed
// or failed attempt invalidates that snapshot until a fresh report arrives.
const progress = new WeakMap<DockerReport, Set<string>>()
const outcomes = new WeakMap<DockerReport, DockerOutcome & { name: string }>()
const results = { removed: '已删除', skipped: '已跳过清理', unknown: '清理结果未知' }

type CardProps = Retention & { report: DockerReport, actions?: DockerActions }

export function DockerCard(props: CardProps) {
  return <Report key={props.report.startedAt} {...props} />
}

function Report({ report, kept, onKeep, actions, busy }: CardProps) {
  const { startedAt, finishedAt, version, diskBytes, groups } = report
  const models = useMemo(() => groups.map(group => reviewGroup(group, kept)), [groups, kept])
  const [outcome, setOutcome] = useState(() => outcomes.get(report))
  const [projects, setProjects] = useState(false)
  const [reviewed, setReviewed] = useState(() => progress.get(report) ?? new Set<string>())
  const [review, setReview] = useState<Review>()
  const active = useRef<Review>()

  useEffect(() => () => {
    const pending = active.current
    active.current = undefined
    if (pending?.phase === 'confirm') {
      void pending.actions.cancel(pending.plan.id).catch(() => {}).finally(() => pending.actions.lock(false))
    }
  }, [])

  function transition(next?: Review) {
    active.current = next
    setReview(next)
  }

  function end({ actions, row }: Review, result?: DockerOutcome) {
    if (result) {
      const receipt = { ...result, name: row.name }
      outcomes.set(report, receipt)
      setOutcome(receipt)
    }
    transition()
    actions.lock(false)
  }

  async function preview(row: DockerRow) {
    if (!actions || active.current || outcomes.has(report)) return
    const current: Review = { phase: 'checking', row, actions }
    if (actions.lock(true) === false) return
    transition(current)
    try {
      const started = Date.now()
      const plan = await actions.preview(row.key)
      if (active.current && matchesPreview(row, plan)) {
        const deadline = plan.ttlSeconds ? started + plan.ttlSeconds * 1000 : undefined
        transition({ phase: 'confirm', row, plan, actions, deadline })
        return
      }
      if (plan?.id) await actions.cancel(plan.id)
      end(current, { status: 'skipped', message: '核对结果与扫描记录不符。', bytes: null })
    } catch {
      end(current, { status: 'skipped', message: '未能核实目标和引用关系。', bytes: null })
    }
  }

  async function finish(submit: boolean) {
    const current = active.current
    if (current?.phase !== 'confirm') return
    const { plan, row, actions } = current
    transition({ phase: submit ? 'executing' : 'cancelling', row, actions })
    try {
      if (submit) end(current, await actions.execute(plan.id))
      else {
        await actions.cancel(plan.id)
        end(current)
      }
    } catch {
      end(current, {
        status: submit ? 'unknown' : 'skipped', bytes: null,
        message: submit ? '无法确认 Docker 的处理结果，请勿重复提交。' : '未能确认预览已取消。',
      })
    }
  }

  const recommended = models.flatMap(model => [...model.eligible])
  const manual = models.flatMap(model => [...model.manual])
  const targets = new Set([...manual, ...recommended])
  const canReview = actions && targets.size > 0
  return <article className="docker-report" data-testid="docker-report">
    <header>
      <Agent name="Docker" size={36} />
      <div>
        <h2>Docker 本地占用 <span>{outcome ? '报告已过期' : canReview ? '逐条复核' : '只读'}</span></h2>
        <small>API {version} · 采样 {time(startedAt)} 至 {time(finishedAt)}</small>
      </div>
      {!outcome && <div className="docker-number">
        <small>Mac 已分配空间</small>
        {diskBytes == null ? '无法核实' : (diskBytes / 2 ** 30).toFixed(2) + ' GiB'}
      </div>}
    </header>
    {outcome ? <div className="docker-outcome" role="status">
      <div>
        <b>{results[outcome.status]} · {outcome.name}</b>
        <small>{outcome.message}</small>
        {outcome.status === 'removed' && outcome.bytes != null &&
          <small>已处理对象的逻辑大小 {size(outcome.bytes)}，Mac 实际释放空间未核实。</small>}
        <small>请重新扫描以核实最新状态。不会自动重试。</small>
      </div>
    </div> : <>
      {report.notice && <p className="docker-notice" role="status">{report.notice}</p>}
      {actions && <div className="docker-suggestions">
        <details>
          <summary>推荐清理 {recommended.length} 项 <span>仅手动删除 {manual.length} 项</span></summary>
          {!recommended.length && <small>未发现符合条件的旧构建缓存或悬空镜像。</small>}
          <Paged rows={recommended} render={row => <div key={row.key} className="docker-suggestion">
            <div>{row.key.startsWith('cache:') ? '构建缓存' : '悬空镜像'}　{row.name}
              <small>{row.reason} · {size(row.uniqueBytes ?? row.bytes)}</small>
            </div>
            <button disabled={busy} className="docker-keep" onClick={() => onKeep(row.key, true)}>保留</button>
            <button disabled={busy} className="docker-preview" onClick={() => preview(row)}>核对清理</button>
          </div>} />
          {!!manual.length && <small>展开镜像或容器，点「核对删除」逐项确认。手动项不计入安全可清理空间。</small>}
        </details>
      </div>}
      <div className="docker-views" role="group" aria-label="Docker 查看方式">
        <button aria-pressed={!projects} onClick={() => setProjects(false)}>按资源类型</button>
        <button aria-pressed={projects} onClick={() => setProjects(true)}>按项目复核</button>
      </div>
      {projects ? <DockerProjects groups={groups} targets={targets} preview={actions && preview} kept={kept} onKeep={onKeep} busy={busy}
        reviewed={reviewed} onReview={key => {
          const next = new Set(reviewed)
          if (next.has(key)) next.delete(key)
          else next.add(key)
          progress.set(report, next)
          setReviewed(next)
        }} /> : <>
        <p className="docker-policy">Docker 估计可能包含受保护项。仅推荐旧缓存和悬空镜像，已退出容器和无引用的带标签镜像需手动核对，卷只读。</p>
        {groups.map((group, i) => <Group key={group.kind} group={group} model={models[i]} kept={kept}
          onKeep={onKeep} busy={busy} preview={actions && preview} />)}
        <footer>共享层可能重复计量，各类空间不可相加。安全可清理按推荐缓存大小或镜像独占估计计算，Mac 实际释放空间可能更少。标记保留不会清理任何对象。
          {canReview && '每项均需单独确认，删除后无法撤销。'}</footer>
      </>}
    </>}
    {review && <ConfirmDeletion review={review} finish={finish} />}
  </article>
}
