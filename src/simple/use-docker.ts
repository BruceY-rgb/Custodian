import { useRef, useState } from 'react'
import { api, type ScanProgress } from './api'
import type { DockerReport, DockerActions } from './docker-model'

// This grant belongs to the open main window. Never persist it in the shared
// scope, which is also consumed by the menu bar and file review.
export function useDocker(lock: (busy: boolean) => boolean) {
  const [grant, setGrant] = useState<string | null>(null)
  const [report, setReport] = useState<DockerReport>()
  const [failure, setFailure] = useState('')
  const [kept, setKept] = useState<Set<string>>(new Set())
  const engine = useRef('')
  const scanId = useRef('')
  const saving = useRef(false)
  function clear() {
    if (grant && scanId.current) void api.discardDocker(scanId.current, grant).catch(() => {})
    scanId.current = ''
    setReport(undefined)
    setFailure('')
  }
  async function toggle() {
    setGrant(await api.dockerScope(!grant))
    clear()
    setKept(new Set())
    engine.current = ''
  }
  async function scan(id: string, stopped: () => boolean, files?: {
    scope: string[], progress: (p: ScanProgress) => void, failed: (message: string) => void
  }) {
    if (!grant || stopped()) return
    try {
      const result = files ? await api.mixed(files.scope, id, grant, files.progress, stopped) : undefined
      const next = result ? result.report : await api.dockerReport(id, grant)
      if (stopped()) {
        await api.discardDocker(id, grant)
        return
      }
      if (result?.fileError) files?.failed(result.fileError)
      if (!next) {
        setFailure(result?.dockerError || 'Docker 扫描未完成。')
        return result?.workspace
      }
      scanId.current = id
      // A volume name can be reused. Only immutable IDs survive a rescan.
      const same = next.engineKey === engine.current
      setKept(keys => same ? new Set([...keys].filter(k => !k.startsWith('volumes:'))) : new Set())
      engine.current = next.engineKey
      setReport(next)
      return result?.workspace
    } catch (e) {
      if (files && !stopped()) throw e
      if (!stopped()) setFailure(String(e))
    }
  }
  async function onKeep(key: string, keep: boolean) {
    if (!grant || !scanId.current || saving.current || !lock(true)) return
    saving.current = true
    try {
      await api.keepDocker(scanId.current, grant, key, keep)
      setKept(keys => {
        const next = new Set(keys)
        if (keep) next.add(key)
        else next.delete(key)
        return next
      })
    } catch {
      clear()
      setFailure('未能核实保留状态，请重新扫描。')
    } finally {
      saving.current = false
      lock(false)
    }
  }
  const id = scanId.current
  const actions: DockerActions | undefined = grant && id && !saving.current ? {
    preview: key => api.previewDocker(id, grant, key),
    cancel: preview => api.cancelDocker(preview, grant),
    execute: preview => api.executeDocker(preview, grant),
    lock,
  } : undefined
  return { enabled: !!grant, toggle, clear, scan, report, failure, kept, onKeep, actions }
}
