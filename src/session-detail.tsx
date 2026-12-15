import { useEffect, useRef, useState, type ComponentProps } from 'react'
import { command, type Preview, type Resource } from './bridge'
import { Glyph, SourceMark } from './glyph'
import {
  branchLegend,
  branchState,
  bytes,
  days,
  diskUsage,
  memory,
  processScopes,
  project,
  time,
  type SessionRow,
  memoryOf,
} from './workspace-model'

type FileMethod = 'recycle' | 'purge'
type HistoryMethod = 'archive' | 'delete'
interface HistoryOptions {
  supported: boolean
  reason: string
  agent: string
  threadId: string
  path: string
  version: string
  actions: HistoryMethod[]
}
interface HistoryPreview extends HistoryOptions {
  previewId: string
  action: HistoryMethod
  actionLabel: string
  recovery: string
}
interface DetailProps {
  row: SessionRow
  resources: Resource[]
  executed: () => void
  close: () => void
  platform: string
}
interface DisplayItem {
  key: string
  name: string
  description: string
  path?: string
  kind: 'cache' | 'pinned' | 'service' | 'history' | 'process'
  metric?: number | null
  canSelect: boolean
  pending?: boolean
}
type Reviewed =
  | { type: 'fixture'; preview: Preview }
  | { type: 'history'; preview: HistoryPreview }

function ResourceLine({
  item,
  selected,
  toggle,
  locked,
}: {
  item: DisplayItem
  selected: boolean
  toggle: (key: string) => void
  locked: boolean
}) {
  const process = item.kind === 'service' || item.kind === 'process'
  const icon: ComponentProps<typeof Glyph>['name'] = process
    ? 'chip'
    : item.kind === 'history'
      ? 'stack'
      : 'folder'
  return (
    <label
      className={'resource detail-resource' + (item.canSelect ? '' : ' locked')}
    >
      {item.canSelect ? (
        <input
          type="checkbox"
          aria-label={'选择 ' + item.name}
          checked={selected}
          onChange={() => toggle(item.key)}
          disabled={locked}
        />
      ) : (
        <span className="lockedmark" aria-label="保留" title={item.description}>
          <Glyph name="lock" />
        </span>
      )}
      <span className="itemicon">
        <Glyph name={icon} />
      </span>
      <span className="itemtext">
        <strong>{item.name}</strong>
        <small>{item.description}</small>
      </span>
      <span
        className={
          'numchip ' +
          (process ? 'mem' : 'disk') +
          (!item.canSelect ? ' zero' : '')
        }
      >
        <Glyph name={process ? 'chip' : 'disk'} />
        {item.metric == null ? '未知' : bytes(item.metric)}
      </span>
    </label>
  )
}
function fixtureItem(r: Resource, platform: string): DisplayItem {
  const service = r.kind === 'service'
  const supported = ['macos', 'windows'].includes(platform)
  const verified = r.evidence.verified === true
  const isControl = r.id === 'control'
  let reason: string
  if (r.kind === 'pinned') reason = '固定保留'
  else if (!supported) reason = '当前平台未提供此动作'
  else if (service && (!verified || !r.present)) reason = '原进程未核实 · 保留'
  else if (isControl) reason = '对照服务 · 保留运行'
  else if (!r.present) reason = '原路径缺失'
  else if (!r.selectable) reason = '身份或授权待复核 · 本次保留'
  else
    reason = service
      ? '本轮样例独占 · 可正常停止'
      : '本来源独占 · 可移入回收站或永久删除'
  const value = service ? r.evidence.memoryBytes : r.evidence.bytes
  const description = service
    ? 'PID ' +
      (r.evidence.pid ?? '未知') +
      ' · 端口 ' +
      (r.evidence.port ?? '未知') +
      ' · ' +
      reason
    : reason
  return {
    key: r.id,
    name: r.name,
    description,
    kind: r.kind,
    path: r.path,
    metric: typeof value === 'number' ? value : null,
    canSelect:
      supported &&
      r.selectable &&
      r.present &&
      (!service || (verified && r.id === 'target')),
    pending:
      r.kind !== 'pinned' &&
      !isControl &&
      (!r.selectable || !r.present || (service && !verified)),
  }
}
function observedProcesses(row: SessionRow): DisplayItem[] {
  return processScopes.flatMap((scope) =>
    (row.processes?.groups[scope] ?? []).map((p) => ({
      key: 'pid-' + p.pid,
      kind: 'process' as const,
      name: p.name,
      description: 'PID ' + p.pid + ' · ' + scope + ' · 缺少独占停止依据',
      metric: memoryOf(p),
      canSelect: false,
    })),
  )
}
function summaryMetric(items: DisplayItem[]) {
  return items.some((i) => i.metric == null)
    ? '大小未知'
    : bytes(items.reduce((sum, item) => sum + (item.metric ?? 0), 0))
}
function fixtureReason(row: SessionRow, items: DisplayItem[]) {
  if (row.fixtureSource && items.some((item) => item.kind === 'pinned'))
    return '固定保留的文件不在可处理范围内。'
  if (!row.fixtureSource)
    return '会话历史需单独勾选。关联进程保留运行，归属依据可在下方核对。'
  return '仅处理所选样例；执行前重新核对来源和资源身份。'
}
function actionText(
  kind: DisplayItem['kind'],
  method: FileMethod,
  plan: HistoryPreview | null,
) {
  if (kind === 'service') return '请求正常停止'
  if (kind === 'history') return plan?.actionLabel || '核对原生历史动作'
  return method === 'purge' ? '永久删除文件' : '移入系统回收站'
}
function BranchEvidence({ row }: { row: SessionRow }) {
  const rows = [
    ['项目根目录', row.projectPath || row.cwd || '尚未记录'],
    ['工作目录', row.cwd || '尚未记录'],
    ['会话分支', row.branch || '尚未记录'],
    ['比较基准', row.git?.target || '尚未核实'],
    ['合并状态', branchLegend[branchState(row)][0]],
    ...(row.git?.head ? [['分支提交', row.git.head]] : []),
    ...(row.git?.base ? [['基准提交', row.git.base]] : []),
  ]
  return (
    <>
      <h3 className="blocktitle">工作树依据</h3>
      {rows.map(([name, value]) => (
        <div className="branchline" key={name}>
          <span>{name}</span>
          <span>{value}</span>
        </div>
      ))}
      <p className="descriptor detail-note">工作树与源码目录本次保留。</p>
    </>
  )
}
export function SessionDetail(props: DetailProps) {
  return <Inspection key={props.row.source + ':' + props.row.path} {...props} />
}
function Inspection({
  row,
  resources,
  close,
  executed,
  platform,
}: DetailProps) {
  const [tab, setTab] = useState('资源')
  const [checked, setChecked] = useState<string[]>([])
  const [options, setOptions] = useState<HistoryOptions | null>(null)
  const [optionsError, setOptionsError] = useState('')
  const [expanded, setExpanded] = useState(false)
  const [inPreview, setInPreview] = useState(false)
  const [review, setReview] = useState<Reviewed | null>(null)
  const [fileMethod, setFileMethod] = useState<FileMethod>('recycle')
  const [historyMethod, setHistoryMethod] = useState<HistoryMethod>('archive')
  const [busy, setBusy] = useState('')
  const [error, setError] = useState('')
  const lock = useRef(false)
  const body = useRef<HTMLDivElement>(null)
  const fixture = !!row.fixtureSource
  useEffect(() => {
    if (fixture || row.historical) return
    let alive = true
    command<HistoryOptions>({ action: 'history_options', rowPath: row.path })
      .then((next) => {
        if (alive) {
          setOptions(next)
          if (
            !next.actions.includes('archive') &&
            next.actions.includes('delete')
          )
            setHistoryMethod('delete')
        }
      })
      .catch((reason) => {
        if (alive) setOptionsError(String(reason))
      })
    return () => {
      alive = false
    }
  }, [fixture, row.path, row.historical])
  useEffect(() => {
    body.current?.scrollTo(0, 0)
  }, [inPreview, tab])
  const scoped = resources.filter(
    (r) => fixture && r.source === row.fixtureSource,
  )
  const historyReady =
    !row.historical && !!options?.supported && options.actions.length > 0
  const historyChoices = options?.actions
    .map((action) => (action === 'archive' ? '归档' : '永久删除'))
    .join('或')
  const history: DisplayItem = {
    key: 'native-history',
    kind: 'history',
    name: '本地会话历史',
    path: row.path,
    metric: diskUsage(row),
    canSelect: historyReady,
    description: historyReady
      ? '可' +
        historyChoices +
        ' · ' +
        row.source +
        ' · ' +
        (options?.threadId || row.name)
      : row.historical
        ? '上次扫描记录，请重扫后再核对原生历史。'
        : optionsError ||
          options?.reason ||
          (options ? '当前版本未验证可执行动作' : '正在核对原生会话能力…'),
    pending: !historyReady,
  }
  const items = fixture
    ? scoped.map((r) => fixtureItem(r, platform))
    : [history, ...observedProcesses(row)]
  const picked = items.filter((i) => i.canSelect && checked.includes(i.key))
  const processes = items.filter((i) => ['service', 'process'].includes(i.kind))
  const missingSample =
    !fixture && (row.historical || !row.processes || !!row.processes.error)
  const files = items.filter((i) => !['service', 'process'].includes(i.kind))
  const selectedFiles = picked.filter((i) => i.kind === 'cache')
  const mayPreview = picked.length > 0 && !busy
  const mem = memory(row)
  const age = days(row, row.scannedAt ?? row.at ?? 0)
  const state = fixture
    ? '隔离样例'
    : age == null
      ? '待核对'
      : age >= 30
        ? '已闲置'
        : '近期活跃'
  const planItems =
    review?.type === 'fixture'
      ? review.preview.items.map((r) => fixtureItem(r, platform))
      : review?.type === 'history'
        ? [{ ...history, path: review.preview.path }]
        : picked
  const selectedIds = new Set(planItems.map((i) => i.key))
  const kept = items.filter((i) => !selectedIds.has(i.key) && !i.pending)
  const uncertain = items.filter((i) => !selectedIds.has(i.key) && i.pending)
  const historyPlan = review?.type === 'history' ? review.preview : null
  const hasPurge = selectedFiles.length > 0 && fileMethod === 'purge'
  const confirm = historyPlan
    ? '确认' + historyPlan.actionLabel
    : hasPurge
      ? picked.some((i) => i.kind === 'service')
        ? '确认永久删除并停服务'
        : '确认永久删除文件'
      : '确认执行'
  function toggle(key: string) {
    setChecked((before) =>
      before.includes(key) ? before.filter((k) => k !== key) : [...before, key],
    )
    setFileMethod('recycle')
    if (options?.actions.includes('archive')) setHistoryMethod('archive')
    setReview(null)
    setError('')
  }
  async function prepare(method = fileMethod, mode = historyMethod) {
    if (lock.current || picked.length === 0) return
    lock.current = true
    setBusy('正在生成预览…')
    setError('')
    setFileMethod(method)
    setHistoryMethod(mode)
    setReview(null)
    setInPreview(true)
    try {
      if (fixture) {
        const preview = await command<Preview>({
          action: 'preview',
          ids: picked.map((i) => i.key),
          method,
        })
        if (
          preview.items.length !== picked.length ||
          preview.items.some((r) => !picked.some((i) => i.key === r.id))
        )
          throw Error('资源清单已变化，请返回选择。')
        setReview({ type: 'fixture', preview })
      } else {
        const preview = await command<HistoryPreview>({
          action: 'preview_history',
          rowPath: row.path,
          method: mode,
        })
        setReview({ type: 'history', preview })
      }
    } catch (e) {
      setError(String(e))
    } finally {
      lock.current = false
      setBusy('')
    }
  }
  async function execute() {
    if (lock.current || !review) return
    lock.current = true
    setBusy('正在执行并复核…')
    setError('')
    try {
      if (review.type === 'fixture')
        await command({ action: 'execute', previewId: review.preview.id })
      else
        await command({
          action: 'execute_history',
          previewId: review.preview.previewId,
        })
      executed()
    } catch (e) {
      setReview(null)
      setError(String(e))
    } finally {
      setBusy('')
      lock.current = false
    }
  }
  const line = (item: DisplayItem) => (
    <ResourceLine
      key={item.key}
      item={item}
      selected={selectedIds.has(item.key)}
      toggle={toggle}
      locked={!!busy}
    />
  )
  const serviceScope = processes.filter((i) => i.canSelect)
  return (
    <>
      <header className="sheethead detail-head">
        <div className="sheetmeta">
          <span className="hstack">
            <SourceMark name={row.source} small />
            {row.source} / {project(row)}
          </span>
          <button className="iconbtn" aria-label="关闭详情" onClick={close}>
            <Glyph name="close" />
          </button>
        </div>
        <h2 id="sheet-title">{row.name}</h2>
        <div className="hstack detail-state">
          <span className="smallchip">{state}</span>
          <span className={'git-indicator git-' + branchState(row)}>
            <Glyph name="branch" />
            {branchLegend[branchState(row)][0]}
          </span>
          <span className="slabel">最近活动 · {time(row.at)}</span>
        </div>
        <p className="descriptor detail-summary">
          {fixture
            ? '本轮创建的独占缓存和服务按来源独立核验。'
            : 'summary' in row &&
                typeof row.summary === 'string' &&
                row.summary.trim()
              ? row.summary
              : '暂无会话摘要。'}
        </p>
      </header>
      <div className="sheetbody session-detail-body" ref={body}>
        {inPreview ? (
          <>
            <h3 className="previewtitle">核对本次操作</h3>
            <p className="descriptor">
              {row.source} / {project(row)} · {row.name}
            </p>
            {selectedFiles.length > 0 && (
              <>
                <h4 className="blocktitle">文件处理方式</h4>
                <div className="modes">
                  <label>
                    <input
                      type="radio"
                      name="file-method"
                      checked={fileMethod === 'recycle'}
                      disabled={!!busy}
                      onChange={() => void prepare('recycle')}
                    />{' '}
                    移入回收站
                  </label>
                  <label>
                    <input
                      type="radio"
                      name="file-method"
                      checked={fileMethod === 'purge'}
                      disabled={!!busy}
                      onChange={() => void prepare('purge')}
                    />{' '}
                    永久删除文件
                  </label>
                </div>
                <div className="notice">
                  {fileMethod === 'recycle'
                    ? '同卷回收后文件仍占用磁盘空间，可在回执中定位或恢复。'
                    : '永久删除仅对本次预览的文件生效。系统回收站无法恢复这些文件。'}
                </div>
              </>
            )}
            {!fixture && (
              <>
                <h4 className="blocktitle">原生会话历史动作</h4>
                <div className="modes">
                  {options?.actions.map((mode) => (
                    <label key={mode}>
                      <input
                        type="radio"
                        name="history-method"
                        checked={historyMethod === mode}
                        disabled={!!busy}
                        onChange={() => void prepare(fileMethod, mode)}
                      />{' '}
                      {mode === 'archive'
                        ? '归档，可恢复'
                        : '永久删除本地会话历史'}
                    </label>
                  ))}
                </div>
                {historyPlan && (
                  <p className="notice">{historyPlan.recovery}</p>
                )}
              </>
            )}
            {historyPlan && (
              <div className="branchline">
                <span>原生会话</span>
                <span>
                  {historyPlan.agent} · {historyPlan.threadId} ·{' '}
                  {historyPlan.version}
                </span>
              </div>
            )}
            <h4 className="blocktitle">
              将处理 <small>{planItems.length} 项</small>
            </h4>
            {planItems.map((i) => (
              <div className="receipt detail-receipt" key={i.key}>
                <b>
                  {i.name} · {actionText(i.kind, fileMethod, historyPlan)}
                </b>
                <span>{i.kind === 'service' ? i.description : i.path}</span>
              </div>
            ))}
            <h4 className="blocktitle">保留</h4>
            {kept.map((i) => (
              <div className="receipt detail-receipt" key={i.key}>
                <b>{i.name}</b>
                <span>{i.canSelect ? '未勾选' : i.description}</span>
              </div>
            ))}
            <div className="receipt detail-receipt">
              <b>项目目录与关联工作树</b>
              <span>{row.projectPath || row.cwd || '未纳入本次操作'}</span>
            </div>
            {uncertain.length > 0 && (
              <>
                <h4 className="blocktitle">待复核 · 本次保留</h4>
                {uncertain.map((i) => (
                  <div className="receipt detail-receipt" key={i.key}>
                    <b>{i.name}</b>
                    <span>{i.description}</span>
                  </div>
                ))}
              </>
            )}
          </>
        ) : (
          <>
            <div className="benefits">
              <div className="benefit">
                <small>
                  {fixture
                    ? '磁盘候选 · 预计可清'
                    : '会话历史 · ' +
                      (row.allocatedBytes != null ? '已分配空间' : '文件大小')}
                </small>
                <strong>
                  {fixture
                    ? summaryMetric(files.filter((i) => i.canSelect))
                    : bytes(diskUsage(row))}
                </strong>
              </div>
              <div className="benefit">
                <small>
                  {fixture
                    ? '可停止进程 · 当前占用'
                    : '进程内存 · ' + mem.label}
                </small>
                <strong>
                  {fixture
                    ? summaryMetric(serviceScope)
                    : mem.value == null
                      ? '待核实'
                      : bytes(mem.value)}
                </strong>
              </div>
            </div>
            <div className="evidence">
              <Glyph name="lock" />
              {fixtureReason(row, items)}
            </div>
            <nav className="tabbar" aria-label="详情分区">
              {['资源', '文件树', '工作树'].map((t) => (
                <button
                  key={t}
                  className={tab === t ? 'on' : ''}
                  aria-pressed={tab === t}
                  onClick={() => setTab(t)}
                >
                  {t}
                </button>
              ))}
            </nav>
            {tab === '资源' && (
              <>
                <h3 className="blocktitle">
                  后台服务{' '}
                  <small>
                    {missingSample
                      ? '未知 · ' + mem.label
                      : processes.length +
                        ' 个' +
                        (fixture ? '已登记' : '关联进程')}
                  </small>
                </h3>
                {missingSample ? (
                  <p className="descriptor">
                    {row.processes?.error ||
                      '当前进程状态未知，请重新只读扫描。'}
                  </p>
                ) : processes.length === 0 ? (
                  <p className="descriptor">
                    {row.processes?.error ||
                      (fixture
                        ? '尚无已登记的测试服务。'
                        : '本轮未匹配到关联进程。')}
                  </p>
                ) : (
                  <>
                    {(expanded ? processes : processes.slice(0, 3)).map(line)}
                    {processes.length > 3 && (
                      <button
                        className="textbtn"
                        onClick={() => setExpanded(!expanded)}
                      >
                        {expanded
                          ? '收起列表'
                          : '查看其余 ' + (processes.length - 3) + ' 个进程'}
                      </button>
                    )}
                    <details className="details">
                      <summary>进程身份与采样依据</summary>
                      {fixture ? (
                        scoped
                          .filter((r) => r.kind === 'service')
                          .map((r) => (
                            <div className="treepath" key={r.id}>
                              <strong>{r.name}</strong>
                              <p>
                                PID {String(r.evidence.pid ?? '未知')} ·
                                启动标识 {String(r.evidence.started ?? '未知')}{' '}
                                · 归属 {String(r.evidence.owner ?? '待核实')} ·
                                采样于{' '}
                                {time(
                                  typeof r.evidence.observedMs === 'number'
                                    ? r.evidence.observedMs
                                    : null,
                                )}
                              </p>
                            </div>
                          ))
                      ) : (
                        <>
                          <p className="treepath">
                            采样于 {time(row.processes?.at)}，RSS
                            为当前用户进程的驻留内存。
                          </p>
                          {processScopes
                            .filter(
                              (scope) => row.processes?.groups[scope].length,
                            )
                            .map((scope) => (
                              <p className="treepath" key={scope}>
                                {scope} · {row.processes!.groups[scope].length}{' '}
                                个 ·{' '}
                                {scope === '打开记录'
                                  ? '采样时持有这份会话记录的文件句柄。'
                                  : '工作目录位于本项目，可能与其他会话共享。'}
                              </p>
                            ))}
                        </>
                      )}
                    </details>
                  </>
                )}
                <h3 className="blocktitle">
                  文件与缓存{' '}
                  <small>
                    {fixture
                      ? '候选 ' +
                        summaryMetric(files.filter((i) => i.canSelect))
                      : '原生会话记录'}
                  </small>
                </h3>
                {files.map(line)}
                {!fixture && (
                  <>
                    <p className="descriptor">
                      {row.archived && '已归档 · '}
                      {row.evidence}
                    </p>
                    <p className="treepath">{row.path}</p>
                    {!!row.duplicateCount && (
                      <details className="details">
                        <summary>
                          另有 {row.duplicateCount} 份同一会话记录 · 本次保留
                        </summary>
                        {row.recordPaths
                          ?.filter((path) => path !== row.path)
                          .map((path) => (
                            <p className="treepath" key={path}>
                              {path}
                            </p>
                          ))}
                      </details>
                    )}
                  </>
                )}
              </>
            )}
            {tab === '文件树' && (
              <div className="tree">
                <details open>
                  <summary>
                    <Glyph name="folder" />{' '}
                    {fixture
                      ? '来源 ' + row.fixtureSource + ' 的隔离目录'
                      : '会话数据目录'}
                  </summary>
                  <div className="treechildren">
                    {files.map((i) => (
                      <div key={i.key}>
                        {line(i)}
                        <p className="treepath">{i.path}</p>
                      </div>
                    ))}
                  </div>
                </details>
              </div>
            )}
            {tab === '工作树' && <BranchEvidence row={row} />}
          </>
        )}
        {busy && (
          <p className="notice" role="status">
            {busy}
          </p>
        )}
        {error && (
          <p className="notice detail-error" role="alert">
            {error}
          </p>
        )}
      </div>
      <footer className="sheetfoot">
        {inPreview ? (
          <>
            <button
              className="softbtn"
              disabled={!!busy}
              onClick={() => {
                setInPreview(false)
                setReview(null)
                setError('')
              }}
            >
              返回选择
            </button>
            <button
              className="blackbtn"
              disabled={!review || !!busy}
              onClick={() => void execute()}
            >
              {busy || confirm}
            </button>
          </>
        ) : (
          <>
            <div>
              <strong>已选 {picked.length} 项</strong>
              <small>
                {fixture
                  ? '文件 ' +
                    summaryMetric(selectedFiles) +
                    ' · 服务 ' +
                    picked.filter((i) => i.kind === 'service').length +
                    ' 个'
                  : picked.length
                    ? '原生历史 1 份 · 可选' + historyChoices
                    : '原生历史 0 份 · 服务 0 个'}
              </small>
            </div>
            <button
              className="blackbtn"
              disabled={!mayPreview}
              title={
                mayPreview ? '查看本次操作与保留范围' : '请先勾选可处理的资源'
              }
              onClick={() => void prepare()}
            >
              预览操作 <Glyph name="upRight" />
            </button>
          </>
        )}
      </footer>
    </>
  )
}
