import type { DockerGroup, DockerRow } from './docker-model'

export const categories = ['images', 'containers', 'volumes'] as const
type Kind = typeof categories[number]
type Item = { kind: Kind, row: DockerRow }
type Bucket = {
  id: string
  label: string
  type: 'project' | 'shared' | 'unknown'
  items: Item[]
}

function ownership({ projectNames: names, projectEvidence: source }: DockerRow): Omit<Bucket, 'items'> {
  if (source === 'shared' && names && names.length > 1)
    return { id: 'shared', type: 'shared', label: '跨项目共享' }
  if ((source === 'label' || source === 'reference') && names?.length === 1)
    return { id: 'project:' + names[0], type: 'project', label: names[0] }
  return { id: 'unknown', type: 'unknown', label: '归属未核实' }
}

function usage({ kind, row }: Item) {
  return kind === 'images' ? row.uniqueBytes : row.bytes
}

function subtotal(items: Item[], kind: Kind) {
  const subset = items.filter(item => item.kind === kind)
  let bytes = 0
  for (const item of subset) {
    const value = usage(item)
    if (value == null || value < 0 || !Number.isSafeInteger(value) || !Number.isSafeInteger(bytes + value))
      return { kind, count: subset.length, bytes: null }
    bytes += value
  }
  return { kind, count: subset.length, bytes }
}

export function projectInventory(groups: DockerGroup[]) {
  const byKey = new Map<string, Item>()
  const buckets = new Map<string, Bucket>()
  let incomplete = categories.some(kind => !groups.some(group => group.kind === kind))
  let otherContainers = 0
  let total = 0
  for (const { kind, rows, warning } of groups) {
    if (kind === 'cache') continue
    if (warning) incomplete = true
    for (const row of rows) {
      if (byKey.has(row.key)) { incomplete = true; continue }
      const item = { kind, row }
      byKey.set(row.key, item)
      if (kind === 'containers' && row.containerState !== 'exited') {
        if (row.containerState) otherContainers++
        else incomplete = true
        continue
      }
      if (!row.refKeys || row.state === 'unknown') incomplete = true
      const owner = ownership(row)
      let bucket = buckets.get(owner.id)
      if (!bucket) {
        bucket = { ...owner, items: [] }
        buckets.set(owner.id, bucket)
      }
      bucket.items.push(item)
      total++
    }
  }
  const sections = [...buckets.values()].sort((a, b) => a.type.localeCompare(b.type) ||
    b.items.length - a.items.length || a.label.localeCompare(b.label)).map(bucket => {
    bucket.items.sort((a, b) => categories.indexOf(a.kind) - categories.indexOf(b.kind) ||
      (usage(b) ?? -1) - (usage(a) ?? -1) || a.row.key.localeCompare(b.row.key))
    return { ...bucket, stats: categories.map(kind => subtotal(bucket.items, kind)) }
  })
  return { byKey, sections, incomplete, otherContainers, total }
}
