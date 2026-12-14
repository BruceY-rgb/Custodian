import type { Evidence, Receipt } from './bridge'

export function byteSize(value: unknown) {
  if (typeof value !== 'number' || !Number.isFinite(value)) return '未知'
  const abs = Math.abs(value)
  const unit =
    abs >= 2 ** 30 ? 'GiB' : abs >= 2 ** 20 ? 'MiB' : abs >= 1024 ? 'KiB' : 'B'
  const divisor = { GiB: 2 ** 30, MiB: 2 ** 20, KiB: 1024, B: 1 }[unit]
  return (
    value.toLocaleString('zh-CN') +
    ' B' +
    (divisor === 1
      ? ''
      : '（' + (value / divisor).toFixed(2) + ' ' + unit + '）')
  )
}
function record(value: unknown): Evidence {
  return value && typeof value === 'object' && !Array.isArray(value)
    ? (value as Evidence)
    : {}
}
function answer(value: unknown) {
  return typeof value === 'boolean' ? (value ? '是' : '否') : '未核实'
}
function Fields({ rows }: { rows: [string, unknown][] }) {
  return (
    <dl className="readings">
      {rows.map(([key, value]) => (
        <div key={key}>
          <dt>{key}</dt>
          <dd>{String(value ?? '未知')}</dd>
        </div>
      ))}
    </dl>
  )
}
function location(value: unknown) {
  if (typeof value !== 'string') return null
  try {
    return record(JSON.parse(value)).location
  } catch {
    return value
  }
}
export function ReceiptReadings({ receipt }: { receipt: Receipt }) {
  const observation = record(receipt.evidence.operation)
  const checks = receipt.evidence.unselectedFileChecks
  let rows: [string, unknown][] = []
  if (
    (receipt.action === 'recycle' && receipt.status === 'recycled') ||
    (receipt.action === 'purge' && receipt.status === 'purged')
  ) {
    rows = [
      ['原路径', observation.originalPath],
      receipt.action === 'purge'
        ? ['原路径已不存在', answer(observation.originalPathAbsent)]
        : ['回收站条目', location(observation.recycleLocator)],
      [
        '同卷可用空间 · 操作前',
        byteSize(observation.sameVolumeFreeBytesBefore),
      ],
      ['同卷可用空间 · 操作后', byteSize(observation.sameVolumeFreeBytesAfter)],
      ['可用空间净变化', byteSize(observation.observedNetBytes)],
      [
        '可归因的释放量',
        observation.attributableReleasedBytes == null
          ? '暂无法核实'
          : byteSize(observation.attributableReleasedBytes),
      ],
    ]
  } else if (receipt.action === 'restore' && receipt.status === 'restored') {
    rows = [
      ['恢复位置', observation.originalPath],
      ['初态 SHA-256', record(observation.expected).sha256],
      ['恢复后 SHA-256', record(observation.restored).sha256],
      ['内容哈希一致', answer(observation.hashMatches)],
    ]
  } else if (
    receipt.action === 'stop' &&
    Object.hasOwn(observation, 'firstCheck')
  ) {
    const late = record(observation.lateCheck)
    const owners = late.listenerPids
    rows = [
      ['原进程在 10 秒内退出', answer(observation.processExitedWithin10s)],
      [
        '延时复查',
        typeof observation.lateCheckMs === 'number'
          ? (observation.lateCheckMs / 1000).toFixed(2) + ' 秒后'
          : undefined,
      ],
      [
        '复查时监听 PID',
        Array.isArray(owners) ? owners.join('、') || '无监听' : undefined,
      ],
      ['检测到重启', answer(observation.restarted)],
      [
        '对照服务身份及监听仍匹配',
        answer(record(observation.controlAfter).verified),
      ],
    ]
  }
  if (Array.isArray(checks)) {
    for (const check of checks.map(record)) {
      rows.push([
        String(check.resourceId) + ' 内容哈希一致',
        answer(check.unchanged),
      ])
    }
  }
  return rows.length ? <Fields rows={rows} /> : null
}
export function BaselineReadings({ evidence }: { evidence: Evidence }) {
  const scans = evidence.scans
  if (!Array.isArray(scans) || scans.length !== 2) return null
  const workingSet = record(evidence.workingSet)
  const elapsed = (scan: unknown) => {
    const ms = record(scan).elapsedMs
    return typeof ms === 'number' ? (ms / 1000).toFixed(3) + ' 秒' : '未知'
  }
  return (
    <Fields
      rows={[
        ['文件数', evidence.fileCount],
        ['首次扫描', elapsed(scans[0])],
        ['无改动复扫', elapsed(scans[1])],
        ['扫描峰值专用工作集', byteSize(workingSet.scanPeakBytes)],
        ['关窗空闲专用工作集（中位数）', byteSize(workingSet.idleMedianBytes)],
      ]}
    />
  )
}
