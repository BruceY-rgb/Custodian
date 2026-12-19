import type { Resource } from './bridge'

export const fixtureName = '隔离样例'
export interface ProcessReading {
  startedMicros?: number
  listeningPorts?: number[]
  pid: number
  name: string
  rssBytes: number
  footprintBytes?: number
  files: string[]
  project: string | null
  agent: string | null
}
/** What Activity Monitor shows. Resident size undercounts compressed pages and counts shared ones. */
export const memoryOf = (p: { rssBytes: number; footprintBytes?: number }) =>
  p.footprintBytes ?? p.rssBytes
interface ProcessSample {
  at: number
  processes: ProcessReading[]
  error?: string
}
export const processScopes = ['打开记录', '项目目录'] as const
type ProcessScope = (typeof processScopes)[number]
interface ProcessEvidence {
  at: number
  error?: string
  groups: Record<ProcessScope, ProcessReading[]>
}
export interface SessionRow {
  projectConflict?: boolean
  projectKey?: string
  sessionKey?: string
  nativeId?: string
  recordPaths?: string[]
  duplicateCount?: number
  archived?: boolean
  evidence?: string
  storage?: string
  scannedAt?: number
  historical?: boolean
  allocatedBytes?: number
  processes?: ProcessEvidence
  git?: { state: string; target: string; head?: string; base?: string } | null
  projectPath?: string
  cwd?: string
  projectName?: string
  projectId?: string
  branch?: string
  disk?: number
  mem?: number | null
  fixtureSource?: string
  hasService?: boolean
  source: string
  name: string
  path: string
  bytes: number
  at: number | null
}
export interface Scan {
  historical?: boolean
  unverified?: { source: string; path: string; reason: string; bytes: number }[]
  processSample?: ProcessSample | null
  version?: number
  at: number
  roots?: Record<string, string>
  scope: string[]
  rows: SessionRow[]
  errors: { source: string; reason: string }[]
  fixture: { fileCount: number; bytes: number; resources: Resource[] } | null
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

export interface RecommendationPlan {
  id: string
  items: {
    id: string
    root: string
    path: string
    bytes: number
    reason: string
    kind: string
    selectable: boolean
    /** False when the person has to opt in, such as an idle worktree. */
    suggested?: boolean
    provenance?: string
    tool?: string
    fingerprint?: string
    project?: string
    branch?: string | null
  }[]
  bytes: number
}
export type Observation = {
  bytes?: number | null
  branch?: string | null
  root: string
  kind: string
  reason: string
  path?: string
  location?: string
  name?: string
  pid?: number
  ports?: number[] | null
}
export type EditorNotice = {
  editor: 'VS Code' | 'Cursor'
  state: 'running' | 'busy' | 'unknown'
}
export interface Recommendations extends RecommendationPlan {
  editorNotices?: EditorNotice[]
  observed?: Observation[]
  retained?: Observation[]
  projects: number
  protected: number
  warnings: string[]
}
export interface Workspace {
  recommendations?: Recommendations
  recommendationError?: string
  sources: { name: string; path: string }[]
  scans: Scan[]
}
export function bytes(n: number) {
  const magnitude = Math.abs(n)
  const i =
    magnitude < 1024 ? 0 : magnitude < 2 ** 20 ? 1 : magnitude < 2 ** 30 ? 2 : 3
  return (
    (n / 1024 ** i).toLocaleString('zh-CN', { maximumFractionDigits: 1 }) +
    ' ' +
    ['B', 'KiB', 'MiB', 'GiB'][i]
  )
}
export function time(at: number | null | undefined) {
  return at == null
    ? '待采样'
    : new Date(at).toLocaleString('zh-CN', { hour12: false })
}
export function incomplete(scan: Scan | undefined, source: string) {
  return (
    !!scan &&
    (scan.errors.some((e) => e.source === source) ||
      !!scan.unverified?.some((e) => e.source === source))
  )
}
export function sourceBytes(scan: Scan | undefined, source: string) {
  if (!scan?.scope.includes(source) || incomplete(scan, source)) return null
  if (source === fixtureName) return scan.fixture?.bytes ?? null
  return scan.rows.reduce((n, r) => n + (r.source === source ? r.bytes : 0), 0)
}

export function projectIdentity(row: SessionRow) {
  if (row.projectKey) return 'directory:' + row.projectKey
  if (row.projectPath || row.cwd) return 'path:' + (row.projectPath || row.cwd)
  return row.source + ':' + (row.projectId || 'unknown')
}
export function sessionIdentity(row: SessionRow) {
  return row.sessionKey || JSON.stringify([row.source, row.path])
}
export function project(row: SessionRow) {
  const directory = (row.projectPath || row.cwd)?.replace(/[\\/]+$/, '')
  return (
    row.projectName ||
    directory?.split(/[\\/]/).pop() ||
    (row.source === fixtureName ? fixtureName : '未识别项目')
  )
}
export function workspaceRows(scan?: Scan): SessionRow[] {
  const sample = scan?.processSample
  const rows: SessionRow[] = (scan?.rows ?? []).map((raw) => {
    const row = { ...raw, scannedAt: scan?.at, historical: scan?.historical }
    if (!sample || scan?.historical) return row
    const groups: ProcessEvidence['groups'] = {
      打开记录: [],
      项目目录: [],
    }
    const matches = new Map<
      number,
      { scope: ProcessScope; process: ProcessReading }
    >()
    for (const p of sample.processes) {
      if (p.files.some((f) => (row.recordPaths ?? [row.path]).includes(f)))
        matches.set(p.pid, { scope: '打开记录', process: p })
      else if (
        p.project &&
        p.project === row.projectPath &&
        !matches.has(p.pid)
      )
        matches.set(p.pid, { scope: '项目目录', process: p })
    }
    for (const { scope, process } of matches.values())
      groups[scope].push(process)
    return { ...row, processes: { at: sample.at, error: sample.error, groups } }
  })
  if (scan?.fixture)
    for (const source of ['A', 'B']) {
      const items = scan.fixture.resources.filter((r) => r.source === source)
      const candidates = items.filter(
        (r) => r.kind === 'cache' && r.selectable && r.present,
      )
      const services = items.filter(
        (r) => r.kind === 'service' && r.selectable && r.present,
      )
      const sampled = services.map((r) => r.evidence.memoryBytes)
      const cwd = scan.roots?.[fixtureName] ?? ''
      rows.push({
        historical: scan.historical,
        scannedAt: scan.at,
        source: fixtureName,
        fixtureSource: source,
        name: '来源 ' + source,
        path: (cwd || fixtureName) + (cwd.includes('\\') ? '\\' : '/') + source,
        cwd,
        projectName: fixtureName,
        at: null,
        bytes: items
          .filter((r) => r.kind !== 'service' && r.present)
          .reduce((n, r) => n + Number(r.evidence.bytes ?? 0), 0),
        disk: candidates.reduce((n, r) => n + Number(r.evidence.bytes ?? 0), 0),
        mem: sampled.every((n) => typeof n === 'number')
          ? sampled.reduce<number>((a, n) => a + Number(n), 0)
          : null,
        hasService: services.length > 0,
      })
    }
  return rows
}
export function diskUsage(row: SessionRow) {
  return row.allocatedBytes ?? row.bytes
}
export function memory(row: SessionRow) {
  if (row.historical) return { value: null, label: '待重扫' }
  if (row.fixtureSource) return { value: row.mem, label: '隔离服务' }
  if (!row.processes) return { value: null, label: '尚未采样' }
  if (row.processes.error) return { value: null, label: '采样失败' }
  for (const label of ['打开记录'] as const) {
    const list = row.processes.groups[label]
    if (list.length)
      return { value: list.reduce((n, p) => n + memoryOf(p), 0), label }
  }
  return {
    value: null,
    label: row.processes.groups['项目目录'].length
      ? '仅项目关联'
      : '未匹配进程',
  }
}
// A shared PID can be visible in several sessions or projects. Count it once within a total.
export function observedMemory(scan: Scan | undefined, sources: string[]) {
  if (!scan || scan.historical || !sources.length) return null
  const live = sources.filter((s) => s !== fixtureName)
  const sample = scan.processSample
  if (
    live.length &&
    (!sample || sample.error || live.some((source) => incomplete(scan, source)))
  )
    return null
  const rows = scan.rows.filter((r) => live.includes(r.source))
  const paths = new Set(rows.flatMap((r) => r.recordPaths ?? [r.path]))
  const projects = new Set(rows.map((r) => r.projectPath).filter(Boolean))
  const counted = new Set<number>()
  let sum = 0
  for (const p of sample?.processes ?? []) {
    if (counted.has(p.pid)) continue
    if (
      (p.project && projects.has(p.project)) ||
      p.files.some((f) => paths.has(f))
    ) {
      counted.add(p.pid)
      sum += memoryOf(p)
    }
  }
  if (sources.includes(fixtureName)) {
    if (!scan.fixture) return null
    for (const r of scan.fixture.resources.filter(
      (r) => r.kind === 'service' && r.present && r.selectable,
    )) {
      if (typeof r.evidence.memoryBytes !== 'number') return null
      if (typeof r.evidence.pid === 'number') {
        if (counted.has(r.evidence.pid)) continue
        counted.add(r.evidence.pid)
      }
      sum += r.evidence.memoryBytes
    }
  }
  return sum
}
export const ageBands = ['0–6 天', '7–29 天', '30–59 天', '60 天以上']
export function days(row: SessionRow, at: number) {
  return row.at == null
    ? null
    : Math.max(0, Math.floor((at - row.at) / 86400000))
}
export function ageBand(row: SessionRow, at: number) {
  const d = days(row, at)
  return d === null ? '' : ageBands[d < 7 ? 0 : d < 30 ? 1 : d < 60 ? 2 : 3]
}
export const branchLegend = {
  merged: ['已合并', '#8c70b8'],
  open: ['未合并', '#549174'],
  base: ['基准分支', '#838fab'],
  unknown: ['分支待核实', '#9994a2'],
  none: ['无关联分支', '#d2cfd7'],
} as const
export function branchState(row: SessionRow): keyof typeof branchLegend {
  const state = row.git?.state
  if (state === 'merged' || state === 'open' || state === 'base') return state
  return row.fixtureSource ? 'none' : 'unknown'
}
export function matchesDrill(row: SessionRow, filter: string, at: number) {
  if (!filter) return true
  if (filter === '磁盘候选 · 缓存') return (row.disk ?? 0) > 0
  if (filter === '关联进程')
    return (
      !!row.processes?.groups['项目目录'].length || (memory(row).value ?? 0) > 0
    )
  if (filter === '可停服务') return row.hasService === true
  if (filter === '已闲置') return (days(row, at) ?? 0) >= 30
  if (filter === branchLegend[branchState(row)][0]) return true
  return ageBand(row, at) === filter
}

// Compare observations only. Neither a missing listener nor an unchanged
// endpoint proves anything about a task's lifecycle.
export function listenerNotes(scans: Scan[], visible: Observation[]) {
  const [current, previous] = scans
  const notes = new Map<Observation, string>()
  if (!current?.processSample || current.historical) return notes
  const sources = (s: Scan) =>
    JSON.stringify(s.scope.map((name) => [name, s.roots?.[name]]))
  const comparable =
    previous?.processSample &&
    current.processSample.at > previous.processSample.at &&
    sources(current) === sources(previous) &&
    [current, previous].every(
      (s) =>
        s.roots &&
        s.scope.every((name) => s.roots?.[name]) &&
        !s.processSample?.error &&
        !s.errors.length &&
        !s.unverified?.length,
    )
  function index(s: Scan) {
    const keys = new Map<string, string | undefined>()
    for (const row of s.rows) {
      const path = row.projectPath
      if (!path) continue
      const key = row.projectKey
      keys.set(path, keys.has(path) && keys.get(path) !== key ? undefined : key)
    }
    const byPort = new Map<string, ProcessReading | undefined>()
    const unknown = new Set<string>()
    for (const proc of s.processSample?.processes ?? []) {
      if (!proc.project) continue
      if (!proc.listeningPorts) unknown.add(proc.project)
      for (const port of proc.listeningPorts ?? []) {
        const key = JSON.stringify([proc.project, port])
        byPort.set(key, byPort.has(key) ? undefined : proc)
      }
    }
    return { keys, byPort, unknown }
  }
  const now = comparable && index(current)
  const before = comparable && index(previous)
  for (const item of visible) {
    if (!item.ports?.length) continue
    const root = item.root
    const key = now && now.keys.get(root)
    const changes = item.ports.map((port) => {
      if (
        !now ||
        !before ||
        !key ||
        key !== before.keys.get(root) ||
        now.unknown.has(root) ||
        before.unknown.has(root)
      )
        return
      const endpoint = JSON.stringify([root, port])
      const x = now.byPort.get(endpoint)
      const y = before.byPort.get(endpoint)
      if (
        !x ||
        !y ||
        x.pid !== item.pid ||
        !y.pid ||
        !x.startedMicros ||
        !y.startedMicros ||
        !Number.isSafeInteger(x.startedMicros) ||
        !Number.isSafeInteger(y.startedMicros)
      )
        return
      return x.pid === y.pid && x.startedMicros === y.startedMicros
        ? '两次扫描都观察到同一进程'
        : '两次扫描观察到的进程不同'
    })
    notes.set(
      item,
      changes
        .map(
          (change, i) =>
            '端口 ' + item.ports![i] + ' · ' + (change ?? '缺少可对比的采样'),
        )
        .join('，'),
    )
  }
  return notes
}
