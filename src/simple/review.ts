// Preferences outlive one scan. Only the engine's current preview ID can authorize a move.
import type { Item, Plan, ProjectReceipt } from './api'
import type { Recommendations } from '../workspace-model'

const location = (i: Item) => JSON.stringify([i.root, i.path])
const identity = (i: Item) => JSON.stringify([i.root, i.path, i.kind, i.bytes, i.fingerprint, i.provenance, i.suggested, i.project, i.branch, i.reason])
export const fullPath = (i: Pick<Item, 'root' | 'path'>) => i.root + (i.root.includes('\\') && !i.root.includes('/') ? '\\' : '/') + i.path
export const scopeKey = (names: string[]) => JSON.stringify([...new Set(names)].sort())

export function validItems(items: Item[]) {
  const unique = (key: (i: Item) => string) => new Set(items.map(key)).size === items.length
  return unique(i => i.id) && unique(location) && unique(fullPath) && items.every(i =>
    [i.id, i.root, i.path, i.fingerprint].every(s => typeof s === 'string' && s.length > 0)
    && Number.isSafeInteger(i.bytes) && i.bytes >= 0 && i.selectable === true
    && ((i.kind === '编译缓存' && i.suggested === true && (
          (!i.provenance && /^(?:(?:node_modules\/\.(?:tmp|cache)|dist|build|\.cache)\/)?tsconfig(?:\.[a-zA-Z0-9_-]{1,48})?\.tsbuildinfo$/.test(i.path)) ||
          (i.provenance === 'npm-lock-v3' && i.path === 'node_modules/.package-lock.json') ||
          ((i.provenance === 'npm-local-tarball-v1' || i.provenance === 'npm-registry-copy-v1') && /^\.npm(?:-cache)?\/_cacache\/content-v2\/sha512\/[0-9a-f]{2}\/[0-9a-f]{2}\/[0-9a-f]{124}$/.test(i.path)) ||
          (i.provenance === 'yarn-archive-v1' && /^\.yarn\/cache\/[a-zA-Z0-9][a-zA-Z0-9_.-]{0,149}-npm-\d+\.\d+\.\d+-[0-9a-f]{10}-[0-9a-f]{10}\.zip$/.test(i.path)) ||
          (i.provenance === 'pnpm-store-file-v1' && /^\.pnpm-store\/v10\/files\/[0-9a-f]{2}\/[0-9a-f]{126}$/.test(i.path)) ||
          (i.provenance === 'cargo-incremental-object-v1' && /^target\/debug\/incremental\/[a-zA-Z0-9_]{1,96}-[a-z0-9]{13}\/s-[a-z0-9]{10}-[a-z0-9]{7}-[a-z0-9]{25}\/[a-z0-9]{25}\.o$/.test(i.path)) ||
          (i.provenance === 'cargo-rlib-v1' && /^target\/(?:debug|release)\/deps\/lib[a-zA-Z0-9_]+-[a-f0-9]{16}\.rmeta$/.test(i.path))
        )) ||
        (i.kind === '构建产物' && i.provenance === 'cargo-check-frozen-twice-v1' &&
         i.path === 'target' && i.project === i.root && i.suggested === true) ||
        (['旧版发布包', '闲置工作树'].includes(i.kind) && i.suggested === false)))
}

export function validateInventory(data: Recommendations) {
  const held = new Set([...(data.retained ?? []), ...(data.observed ?? [])].map(i => i.location ?? (i.path ? fullPath({root:i.root, path:i.path}) : i.root)))
  const paths = [...held, ...data.items.map(fullPath)]
  const overlap = data.items.some(i => i.kind === '构建产物' &&
    paths.some(path => path.startsWith(fullPath(i) + '/')))
  if (!data.id || !validItems(data.items) || overlap || data.items.some(i => held.has(fullPath(i))) ||
      data.bytes !== data.items.reduce((n, i) => n + i.bytes, 0))
    throw new Error('候选身份、状态或大小不一致，已阻止清理。请重新扫描。')
}

export class Preferences {
  private prior = new Map<string, Set<string>>()
  private scope = ''
  private rows: Item[] = []

  // Call only after the requested scope has completed, never on start/cancel.
  adopt(scope: string[], data: Recommendations) {
    validateInventory(data)
    this.scope = scopeKey(scope)
    this.rows = data.items
    const last = this.prior.get(this.scope)
    return this.remember(new Set(data.items.filter(i => i.suggested &&
      (!last || last.has(identity(i)))).map(i => i.id)))
  }

  remember(ids: Set<string>) {
    this.prior.set(this.scope, new Set(this.rows.filter(i => i.suggested && ids.has(i.id)).map(identity)))
    return ids
  }
}

export function exactPreview(plan: Plan, selection: Item[]) {
  if (!plan.id || !selection.length || plan.items.length !== selection.length ||
      !validItems(selection) || !validItems(plan.items)) return false
  const byId = new Map(selection.map(i => [i.id, identity(i)]))
  return plan.items.every(i => identity(i) === byId.get(i.id)) &&
    plan.bytes === selection.reduce((n, i) => n + i.bytes, 0)
}

// Never bind an unexpected receipt to this batch. Missing rows remain visible.
export function reconcile(selection: Item[], results: ProjectReceipt[]): ProjectReceipt[] {
  const paths = new Map(results.map(r => [r.path, r]))
  const ids = new Set(results.map(r => r.id))
  const ambiguous = paths.size !== results.length || ids.size !== results.length
  return selection.map(i => {
    const path = fullPath(i)
    const r = paths.get(path)
    if (!ambiguous && r?.id && r.bytes === i.bytes &&
      (r.canRestore === true && r.status === '已移入废纸篓' ||
       r.canRestore === false && ['已跳过','待核实','已恢复','已不在废纸篓','内容不完整'].includes(r.status))) return r
    return { id: 'unknown-' + i.id, path, bytes:i.bytes, at:Date.now(), canRestore:false,
      status:'待核实', reason:'未收到匹配的回执，请检查清理记录和原路径。' }
  })
}

export async function restoreOne(row: ProjectReceipt, restore: (id: string) => Promise<ProjectReceipt>) {
  if (!row.canRestore || row.status !== '已移入废纸篓') return row
  const next = await restore(row.id)
  if (next.id !== row.id || next.path !== row.path || next.bytes !== row.bytes ||
      next.canRestore !== false || !['已恢复', '待核实', '已不在废纸篓', '内容不完整'].includes(next.status))
    throw new Error('恢复回执与所选文件不符，请核对原路径。')
  return next
}
