// One door to the backend. Outside the desktop app it serves demo data so the
// interface can be opened and checked in a plain browser.
import {
  command,
  native,
  onScanProgress,
  type ScanProgress,
  type Snapshot,
} from '../bridge'
import {
  fixtureName,
  type ProjectReceipt,
  type RecommendationPlan,
  type Workspace,
} from '../workspace-model'

export type { ScanProgress, Snapshot, ProjectReceipt, Workspace }
export type Plan = RecommendationPlan
export type Item = RecommendationPlan['items'][number]
export const demo = !native

const GB = 1024 ** 3
function item(
  id: number,
  kind: string,
  project: string,
  path: string,
  gb: number,
  suggested = true,
): Item {
  return {
    id: 'demo-' + id,
    root: '~/Code/' + project,
    path,
    bytes: Math.round(gb * GB),
    fingerprint: 'demo-' + id,
    reason: suggested ? '可重新生成，下次编译可能稍慢。' : '请先确认不再需要，旧版本可能是唯一副本。',
    kind,
    selectable: true,
    suggested,
    project,
  }
}
const demoItems: Item[] = [
  item(1, '编译缓存', 'atlas-console', 'tsconfig.tsbuildinfo', 0.002),
  item(2, '编译缓存', 'api-gateway', 'tsconfig.tsbuildinfo', 0.003),
  item(6, '闲置工作树', 'atlas-console', '.claude/worktrees/fix-auth', 0.5, false),
  item(7, '闲置工作树', 'custodian', '.codex/worktrees/refactor-ui', 0.4, false),
  item(8, '闲置工作树', 'api-gateway', '.claude/worktrees/migrate-db', 0.4, false),
  item(9, '旧版发布包', 'atlas-console', 'dist/Atlas-0.8.2.dmg', 1.2, false),
  item(10, '旧版发布包', 'atlas-console', 'dist/Atlas-0.8.3.dmg', 1.2, false),
  item(11, '编译缓存', 'docs-site', 'tsconfig.tsbuildinfo', 0.1),
]
const demoWorkspace = (found: boolean): Workspace => ({
  sources: [
    { name: 'Claude Code', path: '~/.claude' },
    { name: 'Codex', path: '~/.codex' },
  ],
  scans: found
    ? [
        {
          at: Date.now(),
          scope: ['Claude Code', 'Codex'],
          errors: [],
          fixture: null,
          rows: [
            ['Atlas Console', 3.8, 'Claude Code'],
            ['API Gateway', 2.4, 'Claude Code'],
            ['Custodian', 1.9, 'Codex'],
            ['Docs Site', 1.1, 'Claude Code'],
            ['Mobile BFF', 0.9, 'Codex'],
          ].map(([name, gb, source]) => ({
            source: source as string,
            name: name as string,
            path: '~/' + name,
            projectName: name as string,
            projectPath: '~/Code/' + String(name).toLowerCase().replace(' ', '-'),
            bytes: Math.round((gb as number) * GB),
            at: Date.now() - 86400000 * 3,
            // A couple of rows with live processes, so the glance view has something running.
            ...(['Atlas Console', 'Custodian'].includes(name as string)
              ? {
                  processes: {
                    at: Date.now(),
                    groups: {
                      打开记录: [{ pid: 4242, name: 'claude', rssBytes: 420 * 1024 ** 2, files: [], project: null, agent: source as string }],
                      项目目录: [],
                    },
                  },
                }
              : {}),
          })),
        },
      ]
    : [],
  recommendations: found
    ? {
        id: 'demo-inventory',
        items: demoItems,
        bytes: demoItems.reduce((n, i) => n + i.bytes, 0),
        projects: 5,
        protected: 1,
        retained: [{root:'~/Code/custodian',path:'target',kind:'构建产物',reason:'无法证明全部内容都能重建，保留整个目录。'}],
        observed: [
          { root: '~/Code/atlas-console', kind: '关联程序', reason: '', name: 'next dev', pid: 4310, ports: [3000] },
          { root: '~/Code/api-gateway', kind: '关联程序', reason: '', name: 'cargo run', pid: 4377, ports: [8080] },
        ],
        warnings: [],
      }
    : undefined,
})
let lastDemo = demoWorkspace(false)
const demoReceipts = new Map<string, ProjectReceipt>()
const wait = (ms: number) => new Promise((r) => setTimeout(r, ms))

export const api = {
  async load(): Promise<Workspace> {
    if (demo) return lastDemo
    return command<Workspace>({ action: 'workspace' })
  },
  async snapshot(): Promise<Snapshot | undefined> {
    if (demo) return undefined
    return command<Snapshot>({ action: 'snapshot' })
  },
  async scan(
    scope: string[],
    scanId: string,
    progress: (p: ScanProgress) => void,
  ): Promise<Workspace> {
    if (demo) {
      for (const stage of ['sessions', 'processes', 'projects'] as const) {
        for (let i = 1; i <= 4; i++) {
          await wait(260)
          progress({
            scanId,
            stage,
            source: 'Claude Code',
            sessions: stage === 'sessions' ? i * 12 : 90,
            checked: i * 2,
            bytes: Math.round(((stage === 'projects' ? i + 4 : i) * 1.0) * GB),
          })
        }
      }
      const w = demoWorkspace(true)
      w.scans[0].scope = scope
      w.scans[0].rows = w.scans[0].rows.filter(r => scope.includes(r.source))
      const rec = w.recommendations!
      const projects = new Set(w.scans[0].rows.map(r => r.projectPath!))
      rec.items = rec.items.filter(i => projects.has(i.root) && !demoReceipts.get('r-' + i.id)?.canRestore)
      rec.bytes = rec.items.reduce((n,i) => n + i.bytes, 0)
      rec.retained = rec.retained?.filter(r => projects.has(r.root))
      rec.observed = rec.observed?.filter(r => projects.has(r.root))
      rec.projects = projects.size
      rec.protected = rec.retained?.length ?? 0
      lastDemo = { ...w, recommendations: undefined }
      return w
    }
    const off = await onScanProgress((p) => {
      if (p.scanId === scanId) progress(p)
    }).catch(() => () => {})
    try {
      return await command<Workspace>({
        action: 'scan_workspace',
        scope,
        scanId,
        recommendations: true,
      })
    } finally {
      off()
    }
  },
  stop(scanId: string) {
    return demo ? Promise.resolve() : command({ action: 'cancel_inventory', scanId })
  },
  async preview(inventoryId: string, ids: string[]): Promise<Plan> {
    if (demo) {
      const items = demoItems.filter((i) => ids.includes(i.id))
      return { id: 'demo-preview', items, bytes: items.reduce((n, i) => n + i.bytes, 0) }
    }
    return command<Plan>({ action: 'preview_project', inventoryId, ids })
  },
  async cancelPreview(previewId: string) {
    if (!demo) await command({ action: 'cancel_project_preview', previewId })
  },
  async history(): Promise<ProjectReceipt[]> {
    return demo ? [...demoReceipts.values()] : command({ action: 'project_receipts' })
  },
  async execute(previewId: string, items: Item[]): Promise<ProjectReceipt[]> {
    if (demo) {
      await wait(900)
      return items.map((i) => {
        const r: ProjectReceipt = {
          id: 'r-' + i.id,
          path: i.root + '/' + i.path,
          status: '已移入废纸篓',
          reason: '',
          canRestore: true,
          bytes: i.bytes,
          at: Date.now(),
        }
        demoReceipts.set(r.id, r)
        return r
      })
    }
    const { receipts } = await command<{ receipts: ProjectReceipt[] }>({
      action: 'execute_project',
      previewId,
    })
    return receipts
  },
  async restore(receiptId: string): Promise<ProjectReceipt> {
    if (demo) {
      await wait(200)
      const row = { ...demoReceipts.get(receiptId)!, status: '已恢复', canRestore: false }
      demoReceipts.set(receiptId, row)
      return row
    }
    return command<ProjectReceipt>({ action: 'restore_project', receiptId })
  },
  setBackground(enabled: boolean) {
    return demo ? Promise.resolve({ background: enabled }) : command<{ background: boolean }>({ action: 'set_background', enabled })
  },
}

export function scopeOf(ws: Workspace | undefined) {
  const names = (ws?.sources ?? []).map((s) => s.name).filter((n) => n !== fixtureName)
  return names
}
