import type { Observation, RecommendationPlan, SessionRow } from '../workspace-model'

// Persist the engine's original source keys. A product is a view, never a new grant.
const sources = new Map<string, [string, string]>([
  ['Codex', ['Codex', '项目与会话']],
  ['Codex 缓存', ['Codex', '网页缓存']],
  ['Codex 桌面缓存', ['Codex', '应用缓存']],
  ['Codex 插件目录缓存', ['Codex', '远程插件目录缓存']],
  ['Codex 组件缓存', ['Codex', '组件与扩展下载缓存']],
  ['Codex 图形缓存', ['Codex', '图形缓存']],
  ['Claude Code', ['Claude', '项目与会话']],
  ['Claude Code 日志', ['Claude', 'CLI 旧日志']],
  ['Claude 桌面日志', ['Claude', '桌面旧日志']],
  ['Claude 桌面缓存', ['Claude', '桌面缓存']],
  ['Claude 图形缓存', ['Claude', '图形缓存']],
  ['Cursor 缓存', ['Cursor', '网页缓存与 Agent 日志']],
  ['Cursor 扩展与日志', ['Cursor', '编译缓存、扩展包与编辑器日志']],
  ['Cursor 过期扩展', ['Cursor', '已标记移除的扩展目录']],
  ['Cursor 图形缓存', ['Cursor', '图形缓存']],
  ['VS Code 过期扩展', ['VS Code', '已标记移除的扩展目录']],
  ['VS Code 缓存', ['VS Code', '缓存、扩展安装包与旧日志']],
  ['VS Code 图形缓存', ['VS Code', '图形缓存']],
  ['Gemini CLI', ['Gemini CLI', '项目与会话']],
  ['Gemini 浏览器缓存', ['Gemini CLI', 'Antigravity 网页、代码、组件与图形缓存']],
  ['MCP 缓存', ['MCP', '浏览器缓存']],
])
export const productOf = (source: string) => sources.get(source)?.[0] ?? source
export const scopeLabel = (source: string) => sources.get(source)?.[1] ?? source
export const distinctMarks = (names: string[]) => [...new Set(names.map(productOf))]

export function productScopes(names: string[], selected: string[]) {
  return distinctMarks(names).map(name => {
    const keys = names.filter(key => productOf(key) === name)
    const enabled = keys.filter(key => selected.includes(key))
    const state = !enabled.length ? false : enabled.length === keys.length ? true : 'mixed' as const
    const summary = keys.map(scopeLabel).join(' · ')
    return { name, keys, enabled, state, summary }
  })
}
export function toggleProduct(selected: string[], group: ReturnType<typeof productScopes>[number]) {
  return group.state === true ? selected.filter(s => !group.keys.includes(s)) : [...new Set([...selected, ...group.keys])]
}

type Item = RecommendationPlan['items'][number]
function cacheLabel(tool: string, path: string) {
  if (tool === 'VS Code 过期扩展' || tool === 'Cursor 过期扩展') return '过期扩展'
  if (tool === 'Codex 插件目录缓存') return '插件目录缓存'
  if (tool === 'Codex 组件缓存' || /\/(?:component|extensions)_crx_cache(?:\/|$)/.test(path)) return '组件缓存'
  if (tool.endsWith('图形缓存') || /\/(?:GPUCache|DawnGraphiteCache|DawnWebGPUCache|GraphiteDawnCache)(?:\/|$)/.test(path)) return '图形缓存'
  if (path.includes('/WebStorage/') || path.endsWith('/WebStorage')) return '离线缓存'
  if (path.includes('/CachedExtensionVSIXs/')) return '扩展安装包'
  if (path.includes('/CachedData/') || path.includes('/Code Cache/')) return '代码缓存'
  if (tool.includes('日志') || path.includes('/logs/')) return '诊断日志'
  return '网页缓存'
}
export function artifactLabel(item: Item) {
  return item.tool ? cacheLabel(item.tool, item.path) : item.kind
}

export function cacheGroups(rows: Item[], held: Observation[]) {
  const groups = new Map<string, { label: string; files: Item[]; kept: Observation[] }>()
  function group(label: string) {
    if (!groups.has(label)) groups.set(label, { label, files: [], kept: [] })
    return groups.get(label)!
  }
  for (const row of rows) if (row.tool) group(artifactLabel(row)).files.push(row)
  for (const row of held) group(cacheLabel(row.kind, row.path ?? '')).kept.push(row)
  return Array.from(groups.values(), g => {
    const eligible = g.files.reduce((n,f) => n + f.bytes, 0)
    const occupied = g.kept.reduce((n,f) => n + (f.bytes ?? 0), eligible)
    return { ...g, eligible, occupied, unknown: g.kept.some(f => f.bytes == null) }
  }).sort((a,b) => b.occupied - a.occupied)
}

// Shared project artifacts can be seen from every associated product. All views
// use the same item ID and the original inventory for totals and confirmation.
export function productItems(items: Item[], rows: SessionRow[], retained: Observation[] = []) {
  const projects = new Map<string, Set<string>>()
  for (const row of rows) {
    if (!row.projectPath || row.projectConflict) continue
    const names = projects.get(row.projectPath) ?? new Set()
    names.add(productOf(row.source))
    projects.set(row.projectPath, names)
  }
  const groups = new Map<string, Item[]>()
  for (const item of items) {
    const names = item.tool ? [productOf(item.tool)] : projects.get(item.project || item.root) ?? ['其他项目']
    for (const name of names) {
      const found = groups.get(name) ?? []
      found.push(item)
      groups.set(name, found)
    }
  }
  const held = new Map<string, Observation[]>()
  for (const row of retained) {
    if (!sources.has(row.kind)) continue
    const name = productOf(row.kind)
    const notes = held.get(name) ?? []
    notes.push(row)
    held.set(name, notes)
    if (!groups.has(name)) groups.set(name, [])
  }
  return [...groups].map(([name, rows]) => ({
    held: held.get(name) ?? [],
    key: 'product-' + name, name, rows,
    short: [...new Set([...rows.map(artifactLabel), ...(held.get(name) ?? []).map(r => cacheLabel(r.kind,r.path ?? ''))])].join(' · '),
    desc: '占用包含保留项。整组选中只勾选核验通过的项目。',
    icon: 'i-folder', tone: 'cyan',
  }))
}
