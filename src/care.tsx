// The cleanup flow shares one visual across start, scan, result and done.
import type { ReactNode } from 'react'
import type { ScanProgress } from './bridge'
import { Glyph } from './glyph'
import { bytes } from './workspace-model'
import './care.css'

export function Orb({
  state,
  children,
}: {
  state: 'ready' | 'scanning' | 'found' | 'done'
  children: ReactNode
}) {
  return (
    <div className="orb" data-state={state}>
      <span className="orb-core">{children}</span>
    </div>
  )
}

export function Start({
  title,
  detail,
  notice,
  label,
  start,
  children,
}: {
  title: string
  detail: string
  notice?: string
  label: string
  start: () => void
  children?: ReactNode
}) {
  return (
    <section className="care-stage" data-testid="care-start">
      <Orb state="ready">
        <Glyph name="scan" />
      </Orb>
      <h1>{title}</h1>
      <p>{detail}</p>
      {notice && (
        <p role="status" className="care-notice">
          {notice}
        </p>
      )}
      <div className="care-buttons">
        <button className="blackbtn care-go" onClick={start}>
          {label}
        </button>
        {children}
      </div>
    </section>
  )
}

const stages = ['sessions', 'processes', 'projects'] as const
export function Scanning({
  progress,
  recommendations,
  stopping,
  stop,
}: {
  progress?: ScanProgress
  recommendations: boolean
  stopping: boolean
  stop: () => void
}) {
  const at = progress ? stages.indexOf(progress.stage) : 0
  const found = progress?.bytes ?? 0
  const title = stopping
    ? '正在停止…'
    : progress?.stage === 'projects'
      ? '正在查找可以清理的文件…'
      : progress?.stage === 'processes'
        ? '正在查看运行中的程序…'
        : '正在读取 ' + (progress?.source ?? 'Agent') + ' 会话…'
  const steps = [
    ['读取会话', progress?.sessions ? progress.sessions + ' 条' : ''],
    ['查看运行中的程序', ''],
    [
      '检查项目中的安装包和缓存',
      progress?.stage === 'projects'
        ? '已检查 ' + (progress.checked ?? 0) + ' 个项目'
        : '',
    ],
  ].slice(0, recommendations ? 3 : 2)
  return (
    <section className="care-stage" data-testid="care-scanning">
      <Orb state="scanning">
        {found > 0 ? (
          <>
            <b>{bytes(found)}</b>
            <small>已发现</small>
          </>
        ) : (
          <Glyph name="scan" />
        )}
      </Orb>
      <h1 role="status">{title}</h1>
      <p className="care-current">
        {(!stopping && progress?.project) || '扫描只读取信息，不会移动文件。'}
      </p>
      <ol className="care-steps">
        {steps.map(([label, value], i) => (
          <li
            key={label}
            data-state={i < at ? 'done' : i === at ? 'active' : 'waiting'}
            aria-current={i === at ? 'step' : undefined}
          >
            <i aria-hidden="true">{i < at ? '✓' : ''}</i>
            <span>{label}</span>
            <small>{value}</small>
          </li>
        ))}
      </ol>
      <div className="care-buttons">
        <button
          className="softbtn care-go"
          data-testid="scan-stop"
          disabled={stopping}
          onClick={stop}
        >
          停止
        </button>
      </div>
    </section>
  )
}
