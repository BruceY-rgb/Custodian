import { invoke, isTauri } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'

export type Evidence = Record<string, unknown>
export interface Resource {
  id: string
  source: string
  kind: 'cache' | 'pinned' | 'service'
  path: string
  name: string
  selectable: boolean
  present: boolean
  evidence: Evidence
}
export interface Receipt {
  id: string
  previewId: string
  ruleId: string | null
  resourceId: string
  action:
    | 'recycle'
    | 'purge'
    | 'restore'
    | 'stop'
    | 'archive'
    | 'unarchive'
    | 'delete'
  name?: string
  path?: string
  threadId?: string
  status: string
  reason: string
  at: number
  evidence: Evidence
  canRestore: boolean
}
export interface WatchStatus {
  paused: boolean
  projects: {
    id: string
    root: string
    checked: number
    changed: boolean
    issue?: string | null
  }[]
}
export interface Snapshot {
  dockerAvailable?: boolean
  watches?: WatchStatus
  platform: string
  schedulerError?: string | null
  root: string | null
  database: string
  background: boolean
  sources: { id: string; enabled: boolean; reviewRequired: boolean }[]
  resources: Resource[]
  receipts: Receipt[]
  queue: { previewId: string; ruleId: string; dueMs: number; pending: number }[]
  baseline: { status: string; evidence: Evidence }
}
export interface Preview {
  id: string
  items: Resource[]
}
type Request =
  | { action: 'docker_scope'; enabled: boolean }
  | { action: 'scan_docker' | 'discard_docker'; scanId: string; grant: string }
  | { action: 'keep_docker'; scanId: string; grant: string; key: string; keep: boolean }
  | { action: 'preview_docker'; scanId: string; grant: string; key: string }
  | { action: 'cancel_docker_preview'; previewId: string; grant: string }
  | { action: 'execute_docker'; previewId: string; grant: string; confirmed: true }
  | { action: 'watch_project'; root: string }
  | { action: 'revoke_watch'; watchId: string }
  | { action: 'pause_watches'; paused: boolean }
  | { action: 'check_watches' }
  | { action: 'project_inventory'; root: string; scanId: string }
  | { action: 'cancel_inventory'; scanId: string }
  | { action: 'preview_project'; inventoryId: string; ids: string[] }
  | { action: 'cancel_project_preview'; previewId: string }
  | { action: 'execute_project'; previewId: string }
  | { action: 'restore_project'; receiptId: string }
  | { action: 'project_receipts' }
  | { action: 'workspace' }
  | {
      action: 'scan_workspace'
      dockerGrant?: string
      scope: string[]
      scanId: string
      recommendations: boolean
    }
  | {
      action:
        | 'snapshot'
        | 'prepare_fixture'
        | 'scan'
        | 'start_services'
        | 'close_window'
        | 'prepare_baseline'
        | 'run_baseline'
    }
  | { action: 'preview'; ids: string[]; method?: 'recycle' | 'purge' }
  | { action: 'history_options'; rowPath: string }
  | { action: 'preview_history'; rowPath: string; method: 'archive' | 'delete' }
  | { action: 'execute_history'; previewId: string }
  | { action: 'restore_history'; receiptId: string }
  | { action: 'execute'; previewId: string }
  | { action: 'restore' | 'locate'; receiptId: string }
  | { action: 'set_background'; enabled: boolean }
  | { action: 'set_source'; source: string; enabled: boolean }
  | { action: 'review_rule'; source: string }
  | { action: 'queue_rule'; delaySeconds: number }

export const native = isTauri()
export function command<T = unknown>(request: Request): Promise<T> {
  return invoke<T>('workbench', { request })
}

// Display only. Results and authorization always come from the command itself.
export interface ScanProgress {
  tool?: string
  toolFiles?: number
  checkingPaths?: number
  totalPaths?: number
  scanId: string
  stage: 'sessions' | 'processes' | 'projects'
  source?: string
  sessions?: number
  project?: string | null
  checked?: number
  files?: number
  bytes?: number
}
export function onScanProgress(handler: (p: ScanProgress) => void) {
  return listen<ScanProgress>('scan-progress', (e) => handler(e.payload))
}

export function chooseProject() {
  return invoke<string | null>('choose_project')
}
