const shapes = {
  disk: (
    <>
      <ellipse cx="12" cy="6" rx="8.5" ry="3.5" />
      <path d="M3.5 6v11c0 4.5 17 4.5 17 0V6M3.5 12c0 4.5 17 4.5 17 0" />
    </>
  ),
  chip: (
    <>
      <rect x="5" y="5" width="14" height="14" rx="3" />
      <rect x="9" y="9" width="6" height="6" rx="1" />
      <path d="M8 2v3m4-3v3m4-3v3M8 19v3m4-3v3m4-3v3M2 8h3m-3 4h3m-3 4h3m14-8h3m-3 4h3m-3 4h3" />
    </>
  ),
  branch: (
    <>
      <circle cx="7" cy="5" r="2" />
      <circle cx="7" cy="19" r="2" />
      <circle cx="17" cy="7" r="2" />
      <path d="M7 7v10m0-3c8 0 10-2 10-5" />
    </>
  ),
  stack: (
    <>
      {' '}
      <path d="m3 8 9-5 9 5-9 5zM3 12l9 5 9-5M3 16l9 5 9-5" />{' '}
    </>
  ),
  codex: (
    <>
      {' '}
      <path d="m8 7-5 5 5 5m8-10 5 5-5 5m-3-12-2 14" />{' '}
    </>
  ),
  claude: (
    <>
      {' '}
      <path d="m12 2 0 20M2 12h20M5 5l14 14M5 19 19 5m-4-2-6 18m-6-6 18-6" />{' '}
    </>
  ),
  folder: (
    <>
      {' '}
      <path d="M3 7V5h7l2 3h9v11H3z" />{' '}
    </>
  ),
  overview: (
    <>
      {' '}
      <rect x="3" y="3" width="8" height="8" rx="2" />
      <rect x="14" y="3" width="7" height="5" rx="1.5" />
      <rect x="3" y="14" width="8" height="7" rx="2" />
      <rect x="14" y="11" width="7" height="10" rx="2" />{' '}
    </>
  ),
  settings: (
    <>
      {' '}
      <path d="M4 7h16M4 17h16" />
      <circle cx="9" cy="7" r="3" fill="none" />
      <circle cx="15" cy="17" r="3" fill="none" />{' '}
    </>
  ),
  report: (
    <>
      {' '}
      <path d="M5 3h10l4 4v14H5zM14 3v5h5M8 16v-3m4 3v-5m4 5v-2" />{' '}
    </>
  ),
  scan: (
    <>
      {' '}
      <path d="M4 9V4h5m6 0h5v5m0 6v5h-5m-6 0H4v-5m2-3h12" />{' '}
    </>
  ),
  agent: (
    <>
      {' '}
      <rect x="3" y="6" width="18" height="13" rx="4" />
      <path d="M12 6V3M8 12h1m6 0h1m-7 4h6" />{' '}
    </>
  ),
  check: (
    <>
      <path d="m5 12.5 4.5 4.5L19 7.5" />
    </>
  ),
  search: (
    <>
      {' '}
      <circle cx="10" cy="10" r="6.5" />
      <path d="m15 15 6 6" />{' '}
    </>
  ),
  upRight: (
    <>
      {' '}
      <path d="M6 18 18 6M7 6h11v11" />{' '}
    </>
  ),
  close: (
    <>
      {' '}
      <path d="m6 6 12 12M18 6 6 18" />{' '}
    </>
  ),
  lock: (
    <>
      {' '}
      <rect x="5" y="10" width="14" height="11" rx="2" />
      <path d="M8 10V7a4 4 0 0 1 8 0v3" />{' '}
    </>
  ),
  pc: (
    <>
      {' '}
      <rect x="3" y="4" width="18" height="13" rx="2" />
      <path d="M2 20h20" />{' '}
    </>
  ),
} as const
export function Glyph({ name }: { name: keyof typeof shapes }) {
  return (
    <svg className="icon" viewBox="0 0 24 24" aria-hidden="true">
      {shapes[name]}
    </svg>
  )
}
/** One entry per supported agent; the files live in public/agents (see SOURCES.md). */
const AGENT_LOGOS: Record<string, { glyph: string; src: string }> = {
  Codex: { glyph: 'codex', src: '/agents/codex.png' },
  'Claude Code': { glyph: 'claude', src: '/agents/claude.svg' },
  'Gemini CLI': { glyph: 'gemini', src: '/agents/gemini.png' },
}
export function SourceMark({
  name,
  small = false,
}: {
  name: string
  small?: boolean
}) {
  const glyph = AGENT_LOGOS[name] ? AGENT_LOGOS[name].glyph : 'folder'
  return (
    <span className={(small ? 'agentlogo ' : 'appmark ') + glyph}>
      {glyph === 'folder' ? (
        <Glyph name="folder" />
      ) : (
        <img
          className="customlogo"
          alt=""
          src={AGENT_LOGOS[name].src}
        />
      )}
    </span>
  )
}
