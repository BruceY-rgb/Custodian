export type DockerReport = {
  startedAt: number
  finishedAt: number
  diskBytes: number | null
  version: string
  engineKey: string
  notice?: string | null
  groups: DockerGroup[]
}

export type DockerGroup = {
  kind: 'images' | 'containers' | 'volumes' | 'cache'
  bytes: number | null
  reclaimable: number | null
  warning?: string | null
  rows: DockerRow[]
}

export type DockerRow = {
  key: string
  name: string
  bytes: number | null
  state: 'review' | 'protected' | 'unknown'
  reason: string
  project?: string | null
  projectNames?: string[]
  projectEvidence?: 'label' | 'reference' | 'shared' | 'unknown'
  refKeys?: string[] | null
  containerState?: string | null
  detail?: string | null
  refs?: number | null
  uniqueBytes?: number | null
  at?: number | null
  parents?: string[]
  subtype?: string
  mutable?: boolean | null
  eligible?: boolean
  unreferenced?: boolean
  dangling?: boolean
  deletion?: 'manual' | 'recommended'
  aliases?: string[]
  tagged?: boolean
  tagCount?: number
  multiPlatform?: boolean
}

export type DockerPreview = { id: string, key: string, bytes: number, ttlSeconds?: number }
export type DockerOutcome = { status: 'removed' | 'skipped' | 'unknown', message: string, bytes: number | null }
export type DockerActions = {
  preview: (key: string) => Promise<DockerPreview>
  cancel: (id: string) => Promise<void>
  execute: (id: string) => Promise<DockerOutcome>
  lock: (busy: boolean) => boolean
}

export function matchesPreview(row: DockerRow, plan: DockerPreview) {
  return typeof plan?.id === 'string' && !!plan.id && plan.key === row.key && plan.bytes === row.bytes &&
    (plan.ttlSeconds == null || (Number.isSafeInteger(plan.ttlSeconds) && plan.ttlSeconds > 0))
}

function validBytes(value: number | null | undefined): value is number {
  return value != null && Number.isSafeInteger(value) && value >= 0
}

function sumSizes(rows: Iterable<DockerRow>) {
  let sum = 0
  for (const { bytes } of rows) {
    if (!validBytes(bytes)) return null
    sum += bytes
  }
  return Number.isSafeInteger(sum) ? sum : null
}

function policyBytes({ kind, bytes, warning, rows }: DockerGroup, eligible: Set<DockerRow>) {
  const unknown = { safeBytes: null, protectedBytes: null }
  if (warning || rows.some(row => row.state === 'unknown') || (bytes != null && !validBytes(bytes))) return unknown
  // Images can share layers. Use the Engine category total for read-only resources.
  if (kind !== 'cache') {
    const safeBytes = [...eligible].reduce((sum, row) => sum + (row.uniqueBytes ?? 0), 0)
    if (!Number.isSafeInteger(safeBytes) || (bytes != null && safeBytes > bytes)) return unknown
    return { safeBytes, protectedBytes: bytes == null ? null : bytes - safeBytes }
  }
  if (rows.some(row => typeof row.mutable !== 'boolean' || typeof row.eligible !== 'boolean')) return unknown
  const measured = sumSizes(rows)
  if (measured == null || (bytes != null && measured !== bytes)) return unknown
  const safeBytes = sumSizes(eligible)
  if (safeBytes == null) return unknown
  return { safeBytes, protectedBytes: bytes == null ? null : bytes - safeBytes }
}

export function reviewGroup(group: DockerGroup, kept: ReadonlySet<string>) {
  const { kind, rows, warning } = group
  // Start from the unchanged scan every time. Record each direct blocker, even
  // when another branch has already queued the same ancestor.
  const byKey = new Map<string, DockerRow>()
  const blockedBy = new Map<string, string[]>()
  const childrenCount = new Map<string, number>()
  if (kind === 'cache') {
    for (const row of rows) {
      byKey.set(row.key, row)
      for (const key of row.parents ?? []) childrenCount.set(key, (childrenCount.get(key) ?? 0) + 1)
    }
    const queue = new Set(rows.filter(row => row.state !== 'review' || kept.has(row.key)))
    for (const child of queue) {
      for (const key of child.parents ?? []) {
        const parent = byKey.get(key)
        if (!parent) continue
        const children = blockedBy.get(key)
        if (children) children.push(child.name)
        else blockedBy.set(key, [child.name])
        queue.add(parent)
      }
    }
  }
  const review = rows.filter(row => row.state === 'review' && !kept.has(row.key) && !blockedBy.has(row.key))
  // Only narrow the platform's grant. Even another reviewable child makes a parent ineligible.
  const conflict = kind === 'cache' && group.bytes != null && sumSizes(rows) !== group.bytes
  const eligible = new Set(kind !== 'cache' || warning || conflict ? [] : review.filter(row =>
    row.eligible === true && row.mutable === false && !childrenCount.has(row.key) &&
    row.bytes != null && Number.isSafeInteger(row.bytes) && row.bytes > 0))
  const manual = new Set<DockerRow>()
  if (!warning && (kind === 'containers' || kind === 'images')) {
    for (const row of rows) {
      if (kept.has(row.key) || row.state === 'unknown' || !validBytes(row.bytes) || !row.refKeys) continue
      if (kind === 'containers') {
        if (row.deletion === 'manual' && row.containerState === 'exited' && row.at != null &&
          row.refKeys.some(key => key.startsWith('images:'))) manual.add(row)
      } else if (row.unreferenced && row.refs === 0 && row.refKeys.length === 0) {
        if (row.deletion === 'manual' && row.tagged && row.aliases?.length) manual.add(row)
        if (row.deletion === 'recommended' && row.dangling && row.state === 'review' &&
          row.multiPlatform === false && row.aliases?.length === 0 && validBytes(row.uniqueBytes)) eligible.add(row)
      }
    }
  }
  return {
    byKey, blockedBy, review, eligible, manual, childrenCount,
    ...policyBytes(group, eligible),
    recordBytes: kind === 'cache' ? sumSizes(review) : null,
    unknown: rows.filter(row => row.state === 'unknown').length,
    unreferenced: rows.filter(row => row.unreferenced).length,
    dangling: rows.filter(row => row.dangling).length,
  }
}

// Docker reports decimal units. The Mac figure measures allocated blocks in GiB.
export function dockerSize(bytes?: number | null) {
  if (bytes == null || !Number.isSafeInteger(bytes) || bytes < 0) return '未提供'
  const index = bytes < 1e3 ? 0 : bytes < 1e6 ? 1 : bytes < 1e9 ? 2 : bytes < 1e12 ? 3 : 4
  const value = (bytes / 1000 ** index).toLocaleString('zh-CN', { maximumFractionDigits: 2 })
  return value + ' ' + ['B', 'kB', 'MB', 'GB', 'TB'][index]
}
