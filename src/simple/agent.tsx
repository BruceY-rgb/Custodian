import { productOf } from './products'

const marks = new Map([
  ['Docker', 'docker.png'],
  ['Codex', 'codex.png'],
  ['Claude', 'claude.svg'],
  ['VS Code', 'vscode.png'],
  ['Gemini CLI', 'gemini.png'],
  ['Cursor', 'cursor.svg'],
  ['MCP', 'mcp.svg'],
])

export function Agent({ name, size = 40, ring }: { name: string; size?: number; ring?: boolean }) {
  const file = marks.get(productOf(name))
  const brand = file?.split('.')[0] ?? 'unknown'
  return (
    <span className={'agent ' + brand + (ring ? ' framed' : '')} style={{ width: size, height: size }} title={name}>
      {file
        ? <img alt="" src={'/agents/' + file} draggable={false} />
        : <span aria-hidden="true">{Array.from(name)[0] ?? '?'}</span>}
    </span>
  )
}
