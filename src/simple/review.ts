// Preferences outlive one scan. Only the engine's current preview ID can authorize a move.
import type { Item, Plan, ProjectReceipt } from './api'
import type { Recommendations } from '../workspace-model'

const location = (i: Item) => JSON.stringify([i.root, i.path])
const identity = (i: Item) => JSON.stringify([i.root, i.path, i.kind, i.bytes, i.fingerprint, i.tool, i.provenance, i.suggested, i.project, i.branch, i.reason])
export const fullPath = (i: Pick<Item, 'root' | 'path'>) => i.root + (i.root.includes('\\') && !i.root.includes('/') ? '\\' : '/') + i.path
export const scopeKey = (names: string[]) => JSON.stringify([...new Set(names)].sort())

const toolRules = new Map([
  ['Codex 缓存', /^Library\/Caches\/Codex\/(?:Default(?:\/Partitions\/codex-[\w.%-]*)?|codex-browser-app)$/],
  ['Codex 桌面缓存', /^Library\/Application Support\/Codex$/],
  ['Claude 桌面缓存', /^Library\/Application Support\/Claude$/],
  ['VS Code 缓存', /^Library\/Application Support\/Code$/],
  ['Cursor 缓存', /^Library\/Application Support\/Cursor$/],
  ['Gemini 浏览器缓存', /^\.gemini\/antigravity-browser-profile\/Default$/],
  ['MCP 缓存', /^(?:\.cache\/chrome-devtools-mcp\/chrome-profile|Library\/Caches\/ms-playwright-mcp\/mcp-[\w.%-]*)\/Default$/],
])
const obsoleteRules = new Map([
  ['VS Code 过期扩展', { prefix: '.vscode/extensions/', provenance: 'vscode-obsolete-v1' }],
  ['Cursor 过期扩展', { prefix: '.cursor/extensions/', provenance: 'cursor-obsolete-v1' }],
])
const graphicsApps = new Map([
  ['VS Code 图形缓存', 'Code'], ['Cursor 图形缓存', 'Cursor'],
  ['Codex 图形缓存', 'Codex'], ['Claude 图形缓存', 'Claude'],
])
const componentRoots = new Map([
  ['Gemini 浏览器缓存', '.gemini/antigravity-browser-profile/'],
  ['Codex 组件缓存', 'Library/Application Support/Codex/'],
])
const toolProvenance = new Set(['tool-cache-v1', 'graphics-cache-v1', ...Array.from(obsoleteRules.values(), r => r.provenance)])
export const isTool = (name: string) =>
  obsoleteRules.has(name) || graphicsApps.has(name) || componentRoots.has(name) || toolRules.has(name) ||
  name === 'Codex 插件目录缓存' || name === 'Claude Code 日志' || name === 'Claude 桌面日志' || name === 'Cursor 扩展与日志'

function validGraphics(tool: string, path: string) {
  if (tool === 'Gemini 浏览器缓存')
    return /^\.gemini\/antigravity-browser-profile\/(?:Default\/(?:GPUCache|DawnGraphiteCache|DawnWebGPUCache)|GraphiteDawnCache)$/.test(path)
  const app = graphicsApps.get(tool)
  const match = /^Library\/Application Support\/([^/]+)\/(?:GPUCache|DawnGraphiteCache|DawnWebGPUCache|GraphiteDawnCache|GPUPersistentCache)$/.exec(path)
  return !!match && app === match[1]
}

function validTool(i: Item) {
  if (i.kind !== '工具缓存与日志' || !i.tool || i.suggested !== false || i.project || i.branch ||
      !i.root.startsWith('/') || /[\x00-\x1f]/.test(i.root + i.path) ||
      (i.root + '/' + i.path).split('/').some(s => s === '..' || s === '.')) return false
  const editor = obsoleteRules.get(i.tool)
  if (editor)
    return i.provenance === editor.provenance && i.path.startsWith(editor.prefix) &&
      /^[a-z0-9_-]+\.[a-z0-9_-]+-\d+\.\d+\.\d+(?:-darwin-(?:arm64|x64)|-universal)?$/.test(i.path.slice(editor.prefix.length))
  if (i.provenance === 'graphics-cache-v1') return validGraphics(i.tool, i.path)
  if (i.provenance !== 'tool-cache-v1') return false
  if (i.tool === 'Codex 插件目录缓存')
    return /^\.codex\/cache\/remote_plugin_catalog\/[a-f0-9]{16}\.json$/.test(i.path)
  const component = componentRoots.get(i.tool)
  if (component && i.path.startsWith(component) &&
      /^(?:component|extensions)_crx_cache\/[a-f0-9]{64}$/.test(i.path.slice(component.length))) return true
  if (i.tool === 'Claude 桌面日志')
    return /^Library\/Logs\/Claude\/(?:main[1-4]?|claude\.ai-web1?|mcp|chrome-native-host|in-app-browser|remote-control|ssh|swift|cowork_vm_node)\.log$/.test(i.path)
  if (i.tool === 'Claude Code 日志')
    return /^Library\/Caches\/claude-cli-nodejs\/(?!\.)[\w.%-]+\/(?:errors|mcp-logs-[\w.%-]*)\/[\dT:.Z-]{19,32}\.jsonl$/.test(i.path)
  if (i.tool === 'Cursor 缓存' && /^\.local\/share\/cursor-agent\/logs\/(?!\.)[\w.%-]+\.log$/.test(i.path)) return true
  if (i.tool === 'Claude 桌面缓存' && /^Library\/Application Support\/Claude\/Cache\.noindex\/Cache_Data\/[a-f\d]{16}_[01]$/i.test(i.path)) return true
  if (i.tool === 'VS Code 缓存' || i.tool === 'Cursor 扩展与日志') {
    const prefix = 'Library/Application Support/' + (i.tool === 'VS Code 缓存' ? 'Code/' : 'Cursor/')
    if (!i.path.startsWith(prefix)) return false
    const tail = i.path.slice(prefix.length)
    if (/^CachedData\/[a-fA-F0-9]{40}\/chrome\/(js|wasm)\/[a-fA-F0-9]{16}_[01]$/.test(tail) ||
        /^CachedExtensionVSIXs\/[\w-]+\.[\w-]+-\d+\.\d+\.\d+(?:-darwin-(?:arm64|x64)|-universal)?(?:\.vsix)?$/.test(tail) ||
        /^logs\/\d{8}T\d{6}\/(?:window\d+\/(?:exthost\/(?:[\w-]+\.[\w-]+\/)?)?)?(?!\.)[\w.%-]+\.log$/.test(tail)) return true
  }
  const match = /^(.+)\/(?:Cache(?:\/Cache_Data)?|Code Cache\/(?:js|wasm))\/[0-9a-fA-F]{16}_[01]$/.exec(i.path)
  return !!match && toolRules.get(i.tool)?.test(match[1]) === true
}

export function validItems(items: Item[]) {
  const unique = (key: (i: Item) => string) => new Set(items.map(key)).size === items.length
  return unique(i => i.id) && unique(location) && unique(fullPath) && items.every(i =>
    [i.id, i.root, i.path, i.fingerprint].every(s => typeof s === 'string' && s.length > 0)
    && Number.isSafeInteger(i.bytes) && i.bytes >= 0 && i.selectable === true
    && (i.tool !== undefined || toolProvenance.has(i.provenance ?? '') ? validTool(i) : (i.kind === '编译缓存' && i.suggested === true && (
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
  const overlap = data.items.some(i => (i.kind === '构建产物' || i.provenance === 'graphics-cache-v1') &&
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
    if (data.items.some(i => i.tool && !scope.includes(i.tool))) throw new Error('工具缓存超出所选范围，请重新扫描。')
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
