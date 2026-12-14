const assert = require('node:assert/strict')
const { test } = require('node:test')
const { buildSync } = require('esbuild')
const { outputFiles } = buildSync({
  entryPoints: ['src/workspace-model.ts'],
  platform: 'node',
  bundle: true,
  write: false,
  format: 'cjs',
})
const m = { exports: {} }
new Function('module', 'exports', outputFiles[0].text)(m, m.exports)
const { workspaceRows, observedMemory, memory, matchesDrill, days } = m.exports
const day = 86_400_000
const rows = ['A', 'B'].map((path) => ({
  source: 'Codex',
  projectPath: '/lab',
  name: path,
  path,
  at: day,
}))
const processRow = {
  pid: 17,
  project: null,
  agent: 'Codex',
  files: [],
  rssBytes: 1024,
}
const scan = (p) => ({
  rows,
  errors: [],
  at: 30 * day,
  processSample: { at: 30 * day, processes: [p] },
})
test('name alone cannot associate a process or add to totals', () => {
  const s = scan(processRow)
  assert.equal(observedMemory(s, ['Codex']), 0)
  for (const r of workspaceRows(s)) {
    assert.equal(memory(r).value, null)
    assert.equal(matchesDrill(r, '关联进程', s.at), false)
  }
})
test('same repository shares a project PID but a record handle only matches A', () => {
  const s = scan({ ...processRow, project: '/lab', files: ['A'] })
  const [a, b] = workspaceRows(s)
  assert.equal(memory(a).value, 1024)
  assert.equal(memory(b).value, null)
  assert.equal(b.processes.groups['项目目录'].length, 1)
  assert.equal(observedMemory(s, ['Codex']), 1024)
})
test('persisted scans have no fresh process evidence; age uses scan time', () => {
  const s = { ...scan({ ...processRow, files: ['A'] }), historical: true }
  const [a] = workspaceRows(s)
  assert.equal(memory(a).value, null)
  assert.equal(observedMemory(s, ['Codex']), null)
  assert.equal(days(a, a.scannedAt), 29)
  assert.equal(matchesDrill(a, '已闲置', s.at), false)
  assert.equal(matchesDrill(a, '已闲置', s.at + day), true)
})

test('PID counts once per sample and direct handle evidence wins over cwd', () => {
  const s = scan({ ...processRow, project: '/lab' })
  s.processSample.processes.push(
    ...[1, 2].map(() => ({ ...processRow, files: ['A'] })),
  )
  const [a, b] = workspaceRows(s)
  assert.equal(memory(a).value, 1024)
  assert.equal(a.processes.groups['项目目录'].length, 0)
  assert.equal(b.processes.groups['项目目录'].length, 1)
  assert.equal(observedMemory(s, ['Codex']), 1024)
})

// Render the production components without a WebView. Native effects do not run in SSR.
const { createElement } = require('react')
const { renderToStaticMarkup } = require('react-dom/server')
const ui = { exports: {} }
const bundle = buildSync({
  stdin: {
    resolveDir: process.cwd(),
    contents: `
    export {CleanupSuggestions,matchesSelection,chosen,toggleRows,emptyExclusions} from './src/recommendations'
    export {Overview,Reports,Sessions,Welcome} from './src/workspace-pages'
    export {Scanning} from './src/care'
    export {ProjectCleanup,refreshed} from './src/project-cleanup'
    export {SessionDetail} from './src/session-detail'
  `,
    loader: 'tsx',
  },
  loader: { '.css': 'empty' },
  platform: 'node',
  format: 'cjs',
  bundle: true,
  packages: 'external',
  write: false,
  jsx: 'automatic',
})
new Function(
  'module',
  'exports',
  'require',
  'window',
  bundle.outputFiles[0].text,
)(ui, ui.exports, require, {})
function render(component, props) {
  return renderToStaticMarkup(createElement(ui.exports[component], props))
    .replace(/<[^>]+>/g, ' ')
    .replace(/\s+/g, ' ')
    .trim()
}
const first = {
  ...rows[0],
  path: '/lab/A.jsonl',
  sessionKey: 'Codex/1:1/A',
  projectKey: '1:2',
  bytes: 1024,
}
const snapshot = {
  ...scan(processRow),
  version: 4,
  scope: ['Codex'],
  roots: { Codex: '/lab' },
  rows: [first],
  fixture: null,
}

test('archiving a native session is a single zero delta despite the new path', () => {
  const moved = {
    ...first,
    path: '/lab/archived_sessions/A.jsonl',
    archived: true,
  }
  const next = { ...snapshot, rows: [moved] }
  const report = render('Reports', { scans: [next, snapshot] })
  assert.match(report, /会话贡献 · Codex A 0 B/)
  assert.doesNotMatch(report, /-1 KiB/)
  const list = render('Sessions', { scan: next })
  assert.match(list, /已归档/)
})
test('incomplete coverage never implies that files have been removed', () => {
  const partial = {
    ...snapshot,
    rows: [],
    unverified: [
      { source: 'Codex', path: first.path, reason: '记录损坏', bytes: 1024 },
    ],
  }
  const overview = render('Overview', { scan: partial })
  assert.match(overview, /部分可读/)
  assert.match(overview, /0 \/ 1/)
  assert.match(overview, /记录损坏/)
  assert.match(overview, /1 项待核实/)
  assert.match(render('Sessions', { scan: partial }), /记录损坏 .*A.jsonl/)
  for (const scans of [
    [partial, snapshot],
    [snapshot, partial],
  ]) {
    const report = render('Reports', { scans })
    assert.match(report, /扫描不完整，无法比较/)
    assert.doesNotMatch(report, /1 KiB/)
  }
  const legacy = render('Reports', {
    scans: [snapshot, { ...snapshot, version: 3 }],
  })
  assert.match(legacy, /扫描口径已更改/)
})
test('historical details do not imply a live zero count', () => {
  const row = workspaceRows({ ...snapshot, historical: true })[0]
  const detail = render('SessionDetail', {
    row,
    resources: [],
    platform: 'macos',
  })
  assert.match(detail, /后台服务 未知 · 待重扫/)
  assert.doesNotMatch(detail, /0 个关联进程|本轮未匹配/)
})
test('project selector groups directory aliases and keeps same-name clones separate', () => {
  const other = {
    ...first,
    sessionKey: 'Codex/1:1/B',
    path: '/lab/B.jsonl',
    projectPath: '/lab/.',
  }
  const clone = {
    ...first,
    sessionKey: 'Codex/1:1/C',
    path: '/lab/C.jsonl',
    projectPath: '/copy/lab',
    projectKey: '1:3',
  }
  const scan = { ...snapshot, rows: [first, other, clone] }
  const projects = render('ProjectCleanup', { scan, initialRoot: '/lab' })
  assert.match(projects, /有 2 条记录关联此目录/)
  assert.doesNotMatch(projects, /\/lab\/\./)
  assert.match(projects, /\/copy\/lab/)
  assert.doesNotMatch(
    render('ProjectCleanup', { scan, initialRoot: '/unknown/lab' }),
    /条记录关联此目录/,
  )
})
test('an unverified control makes no running claim', () => {
  const detail = render('SessionDetail', {
    row: {
      source: '隔离样例',
      fixtureSource: 'B',
      name: 'B',
      path: '/lab/B',
      at: null,
      bytes: 0,
    },
    resources: [
      {
        id: 'control',
        source: 'B',
        kind: 'service',
        path: '/lab/B',
        name: '对照服务',
        present: false,
        selectable: false,
        evidence: { verified: false },
      },
    ],
    platform: 'macos',
  })
  assert.match(detail, /原进程未核实/)
  assert.doesNotMatch(detail, /保留运行/)
})

test('real cleanup results do not contradict fixture metrics or offer a stale plan', () => {
  const data = {
    id: 'inv',
    bytes: 1048576,
    projects: 1,
    protected: 2,
    warnings: ['范围受限'],
    items: [
      {
        id: 'a',
        root: '/lab',
        path: 'release/old.dmg',
        bytes: 1048576,
        selectable: true,
      },
    ],
  }
  const view =
    render('CleanupSuggestions', { data }) +
    ' ' +
    render('Overview', { scan: snapshot, snapshot: null })
  assert.match(view, /可以清理 1 MiB .*选中 1 项/)
  assert.match(view, /仅覆盖部分项目/)
  assert.match(view, /会话扫描覆盖/)
  assert.doesNotMatch(
    view,
    /已核实磁盘候选 0 B|暂无已核实的独占候选文件|隔离样例缓存/,
  )
  for (const props of [
    {},
    { data: { ...data, items: [], bytes: 0 } },
    { issue: '已取消' },
  ]) {
    assert.doesNotMatch(
      render('CleanupSuggestions', props),
      /查看并清理|移入废纸篓/,
    )
  }
  const ws = { scans: [], sources: [{ name: '隔离样例', path: '/sample' }] }
  assert.doesNotMatch(
    render('Welcome', { ws, platform: 'macOS' }),
    /扫描后先看建议/,
  )
})

test('scan progress reports real stages and always offers a stop', () => {
  const view = (progress, more) =>
    render('Scanning', { progress, recommendations: true, ...more })
  assert.match(view(), /正在读取 Agent 会话.*停止/)
  const projects = view({
    stage: 'projects',
    sessions: 24,
    project: 'demo',
    checked: 3,
    bytes: 1048576,
  })
  assert.match(projects, /1 MiB 已发现/)
  assert.match(projects, /demo/)
  assert.match(projects, /24 条/)
  assert.match(projects, /已检查 3 个项目/)
  assert.match(view(undefined, { stopping: true }), /正在停止/)
  // A scan without recommendations must not promise a project check.
  assert.doesNotMatch(view(undefined, { recommendations: false }), /安装包/)
})

test('first run on macOS without an agent never preselects the fixture', () => {
  const ws = { scans: [], sources: [{ name: '隔离样例', path: '/sample' }] }
  const text = render('Welcome', { ws, platform: 'macOS' })
  assert.match(text, /没有发现 Codex 或 Claude Code/)
  assert.doesNotMatch(text, /将检查 隔离样例/)
})

test('confirmation requires exact distinct IDs, roots, paths and allocated bytes', () => {
  const a = {
    id: 'a',
    root: '/one/demo',
    path: 'release/a.dmg',
    bytes: 512,
    selectable: true,
  }
  const b = { ...a, id: 'b', root: '/two/demo' }
  const plan = { id: 'plan', bytes: 1024, items: [b, a] }
  const check = ui.exports.matchesSelection
  assert.ok(check(plan, [a, b]))
  for (const invalid of [
    { id: '' },
    { bytes: 512 },
    { items: [a, a] },
    { items: [a] },
    { items: [a, { ...b, root: a.root }] },
    { items: [a, { ...b, path: 'other' }] },
    { items: [a, { ...b, selectable: false }] },
  ]) {
    assert.equal(check({ ...plan, ...invalid }, [a, b]), false)
  }
  assert.equal(check(plan, [b]), false)
  assert.equal(check(plan, [a, a]), false)
})

test('mixed recommendations separate programs and retained files from move targets', () => {
  const data = {
    id: 'current',
    projects: 2,
    bytes: 3072,
    protected: 1,
    warnings: [],
    items: [
      {
        id: 'cache',
        kind: '编译缓存',
        root: '/a/app',
        path: 'tsconfig.tsbuildinfo',
        bytes: 1024,
        selectable: true,
      },
      {
        id: 'release',
        kind: '旧版发布包',
        root: '/b/app',
        path: 'release/app-1.0.0.dmg',
        bytes: 2048,
        selectable: true,
      },
    ],
    retained: [
      {
        root: '/a/app',
        path: 'release/app-2.0.0.dmg',
        kind: '安装包',
        reason: '保留当前版本',
      },
    ],
    observed: [
      {
        root: '/a/app',
        kind: '监听服务',
        name: 'tool',
        pid: 30,
        ports: [5001],
        reason: '保留',
      },
      {
        root: '/a/app',
        kind: '项目副本',
        location: '/other/app',
        reason: '只核对登记',
      },
    ],
  }
  const text = render('CleanupSuggestions', { data })
  for (const expected of [
    '可以清理 3 KiB',
    '选中 2 项',
    '编译缓存 1 KiB',
    '旧安装包 2 KiB',
    '已保留 3 项',
    '端口 5001',
    '/other/app',
    '保留当前版本',
  ])
    assert.ok(text.includes(expected), expected)
  assert.doesNotMatch(text, /停止服务|已释放|已完成任务/)
  assert.equal(
    ui.exports.matchesSelection(
      {
        ...data,
        items: [{ ...data.items[0], kind: '旧版发布包' }, data.items[1]],
      },
      data.items,
    ),
    false,
  )
})

test('macOS has a folder path independent of an installed agent or typed path', () => {
  const ws = { scans: [], sources: [{ name: '隔离样例', path: '/test' }] }
  const text = render('Welcome', { ws, platform: 'macOS', busy: false })
  assert.match(text, /自己选一个项目文件夹/)
  assert.doesNotMatch(text, /自动查找旧安装包/)
  const live = render('Welcome', {
    ws: { ...ws, sources: [{ name: 'Codex', path: '/example' }] },
    platform: 'macOS',
    busy: false,
  })
  assert.match(live, /自动查找旧安装包/)
  assert.match(live, /不保存源码/)
  assert.match(
    render('ProjectCleanup', { chooseFolder: () => null }),
    /选择文件夹/,
  )
})

test('remember skips, never approvals, across refreshed IDs and same-name projects', () => {
  const { chosen, toggleRows, emptyExclusions } = ui.exports
  const a = {
    kind: '旧版发布包',
    path: 'old.dmg',
    id: '1',
    root: '/one/demo',
    selectable: true,
  }
  const b = { ...a, id: '2', root: '/two/demo' }
  const cache = { ...b, id: '3', kind: '编译缓存', path: 'cache' }
  const items = [a, b, cache]
  let skip = toggleRows(items, emptyExclusions(), [a], false, false)
  assert.deepEqual(chosen(items, skip), [b, cache])
  skip = toggleRows(items, skip, [a, b], false, true)
  assert.deepEqual(
    chosen(
      items.map((r) => ({ ...r, id: r.id + 'new' })),
      skip,
    ),
    [{ ...cache, id: '3new' }],
  )
  skip = toggleRows(items, skip, [b], true, false)
  assert.deepEqual(chosen(items, skip), [b, cache])
  skip = toggleRows(items, skip, [a, b], true, true)
  assert.deepEqual(
    chosen([...items, { ...cache, selectable: false }], skip),
    items,
  )
})

test('optional folders need an explicit pick that a rescan forgets', () => {
  const { chosen, toggleRows, emptyExclusions } = ui.exports
  const tree = {
    id: 'w1',
    root: '/lab/.claude/worktrees',
    path: 'fix',
    project: '/lab/app',
    branch: 'claude/fix',
    kind: '闲置工作树',
    reason: '30 天前用过，没有改动，提交都已推送。分支会保留。',
    bytes: 2048,
    selectable: true,
    suggested: false,
  }
  const build = {
    ...tree,
    id: 'b1',
    root: '/lab/app',
    path: '.next',
    kind: '构建产物',
    bytes: 1024,
    suggested: true,
  }
  const items = [tree, build]
  assert.deepEqual(chosen(items, emptyExclusions()), [build])
  const picked = toggleRows(items, emptyExclusions(), [tree], true, true)
  assert.deepEqual(chosen(items, picked), items)
  const rescanned = items.map((r) => ({ ...r, id: r.id + 'new' }))
  assert.deepEqual(chosen(rescanned, picked), [rescanned[1]])
  const data = { id: 'i', projects: 1, protected: 0, warnings: [], bytes: 0 }
  const view = (items) =>
    render('CleanupSuggestions', {
      data: { ...data, items },
      refresh() {},
      invalidate() {},
      manual() {},
    })
  assert.match(view(items), /可以清理 1 KiB.*另有 2 KiB 可自行选择/)
  assert.match(view([tree]), /找到 2 KiB，由你决定是否清理/)
  assert.match(view([tree]), /未选择 1 项/)
  assert.doesNotMatch(view([tree]), /已全部跳过/)
})

test('receipts on screen follow the Trash without adding other batches', () => {
  const { refreshed } = ui.exports
  const row = { id: 'a', status: '已移入废纸篓', canRestore: true }
  const gone = { ...row, status: '已不在废纸篓', canRestore: false }
  const kept = { ...row, id: 'b' }
  assert.deepEqual(
    refreshed([row, kept], [gone, { ...row, id: 'other' }]),
    [gone, kept],
  )
})

test('port observations require same scope, project, complete samples and exact process identity', () => {
  const item = { root: '/one/demo', pid: 7, ports: [5000] }
  const proc = {
    project: item.root,
    pid: 7,
    startedMicros: 10,
    listeningPorts: [5000],
  }
  const base = {
    scope: ['Codex'],
    roots: { Codex: '/lab' },
    rows: [{ projectPath: item.root, projectKey: '1:24' }],
    errors: [],
  }
  const prev = { ...base, processSample: { at: 10, processes: [proc] } }
  const compare = (processes, more = {}) =>
    m.exports
      .listenerNotes(
        [{ ...base, processSample: { at: 11, processes }, ...more }, prev],
        [item],
      )
      .get(item)
  assert.match(compare([proc]), /同一进程/)
  assert.match(compare([{ ...proc, startedMicros: 20 }]), /进程不同/)
  for (const value of [
    compare([proc, { ...proc, pid: 9 }]),
    compare([{ ...proc, startedMicros: undefined }]),
    compare([{ ...proc, project: '/two/demo' }]),
    compare([proc], { rows: [] }),
    compare([proc], { roots: { Codex: '/other' } }),
    compare([proc], { errors: [{}] }),
    compare([proc], { processSample: prev.processSample }),
    compare([proc], { rows: [{ projectPath: item.root, projectKey: '1:99' }] }),
  ])
    assert.match(value, /缺少可对比/)
})

test('a busy file stays excluded when its sibling is reselected during a later scan', () => {
  const { chosen, toggleRows, emptyExclusions } = ui.exports
  const a = {
    id: 'a',
    root: '/a/demo',
    kind: '旧版发布包',
    path: 'x.dmg',
    selectable: true,
  }
  const b = { ...a, id: 'b', root: '/b/demo' }
  const c = { ...a, id: 'c', root: '/c/demo' }
  let skip = toggleRows([a, b, c], emptyExclusions(), [b], false, false)
  skip = toggleRows([a, b, c], skip, [a, b, c], false, true)
  skip = toggleRows([a, c], skip, [a], true, false)
  const refreshed = [a, b, c].map((r) => ({ ...r, id: r.id + '2' }))
  assert.deepEqual(chosen(refreshed, skip), [refreshed[0]])
})
