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

test('production bundles only the current workbench and its tray window', async () => {
  const { build } = await import('vite')
  const result = await build({ build: { write: false }, logLevel: 'silent' })
  const chunks = result.output.filter((f) => f.type === 'chunk')
  const modules = chunks.flatMap((chunk) => Object.keys(chunk.modules))
    .map((path) => path.replaceAll('\\', '/'))
  for (const entry of ['main', 'popover']) {
    assert.ok(modules.some((path) => path.endsWith('/src/simple/' + entry + '.tsx')))
  }
  assert.deepEqual(modules.filter((path) =>
    /\/src\/[^/]+\.(tsx|css)$/.test(path) && !path.endsWith('/src/entry.tsx')), [])
  assert.ok(!modules.some((path) => path.includes('custodian-prototype.css')))
  assert.ok(!chunks.some((chunk) => chunk.code.includes('#legacy')))
})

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

test('archive moves preserve the native session identity and source total', () => {
  const moved = { ...first, path: '/lab/archived_sessions/A.jsonl', archived: true }
  const next = { ...snapshot, rows: [moved] }
  assert.equal(m.exports.sessionIdentity(first), m.exports.sessionIdentity(moved))
  assert.equal(m.exports.sourceBytes(next, 'Codex'), m.exports.sourceBytes(snapshot, 'Codex'))
})

test('incomplete coverage never implies that files have been removed', () => {
  const empty = { ...snapshot, rows: [] }
  assert.equal(m.exports.sourceBytes(empty, 'Codex'), 0)
  for (const missing of [{ scope: [] }, { errors: [{ source: 'Codex' }] }, { unverified: [{ source: 'Codex' }] }]) {
    assert.equal(m.exports.sourceBytes({ ...empty, ...missing }, 'Codex'), null)
  }
})

test('project identity groups directory aliases and keeps same-name clones separate', () => {
  const { projectIdentity } = m.exports
  const alias = { ...first, projectPath: '/lab/.' }
  const clone = { ...first, projectPath: '/copy/lab', projectKey: '1:3' }
  assert.equal(projectIdentity(first), projectIdentity(alias))
  assert.notEqual(projectIdentity(first), projectIdentity(clone))
})

// Exercise the current native API adapter with an isolated, in-memory bridge.
function workbench(bridge = {}) {
  const api = { exports: {} }
  const { outputFiles } = buildSync({
    entryPoints: ['src/simple/api.ts'], platform: 'node', external: ['../bridge'],
    bundle: true, write: false, format: 'cjs',
  })
  new Function('module', 'exports', 'require', outputFiles[0].text)(api, api.exports, (path) => {
    assert.equal(path, '../bridge')
    return { native: true, ...bridge }
  })
  return api.exports
}

test('an empty first run never preselects fixture data', () => {
  const { scopeOf } = workbench()
  const fixture = { name: '隔离样例', path: '/sample' }
  assert.deepEqual(scopeOf(undefined), [])
  assert.deepEqual(scopeOf({ sources: [fixture] }), [])
  assert.deepEqual(scopeOf({ sources: [fixture, { name: 'Codex' }] }), ['Codex'])
})

test('the default scan requests recommendations and isolates progress and cancellation by scan ID', async () => {
  const calls = []
  const events = []
  let off = false
  const { api } = workbench({
    onScanProgress: async (progress) => {
      progress({ scanId: 'previous', stage: 'projects' })
      progress({ scanId: 'active', stage: 'sessions' })
      return () => { off = true }
    },
    command: async (request) => { calls.push(request) },
  })
  await api.scan(['Codex'], 'active', (event) => events.push(event))
  assert.equal(off, true)
  await api.stop('active')
  assert.deepEqual(events, [{ scanId: 'active', stage: 'sessions' }])
  assert.deepEqual(calls, [
    { action: 'scan_workspace', scope: ['Codex'], scanId: 'active', recommendations: true },
    { action: 'cancel_inventory', scanId: 'active' },
  ])
})

test('a failed native scan still detaches the progress listener', async () => {
  let off = false
  const { api } = workbench({
    onScanProgress: async () => () => { off = true },
    command: async () => { throw new Error('interrupted') },
  })
  await assert.rejects(api.scan(['Codex'], 'active', () => {}), /interrupted/)
  assert.equal(off, true)
})

test('preview, cancellation, execution and restore use opaque backend IDs', async () => {
  const calls = []
  const { api } = workbench({
    command: async (request) => {
      calls.push(request)
      return { receipts: [] }
    },
  })
  await api.preview('inventory', ['row'])
  await api.cancelPreview('old-preview')
  await api.execute('confirmed-preview', caches(1))
  await api.restore('receipt')
  assert.deepEqual(calls, [
    { action: 'preview_project', inventoryId: 'inventory', ids: ['row'] },
    { action: 'cancel_project_preview', previewId: 'old-preview' },
    { action: 'execute_project', previewId: 'confirmed-preview' },
    { action: 'restore_project', receiptId: 'receipt' },
  ])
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

const review = { exports: {} }
new Function('module', 'exports', buildSync({
  entryPoints: ['src/simple/review.ts'], platform: 'node',
  bundle: true, write: false, format: 'cjs',
}).outputFiles[0].text)(review, review.exports)
const caches = epoch => ['A', 'B', 'C'].map(name => ({
  id: name + epoch, fingerprint: 'identity-' + name, root: '/' + name + '/Example',
  path: 'tsconfig.tsbuildinfo', kind: '编译缓存', selectable: true, suggested: true, bytes: 10,
}))
const inventory = items => ({ id:'inventory', items, bytes:items.reduce((n,i) => n+i.bytes,0) })

test('a busy file stays excluded when its sibling is reselected during a later scan', () => {
  const p = new review.exports.Preferences()
  const scope = ['Codex']
  p.adopt(scope, inventory(caches(1)))
  p.remember(new Set())
  const [a, busy, c] = caches(2)
  const plan = { ...inventory([a, c]), retained: [busy] }
  assert.deepEqual([...p.adopt(scope, plan)], [])
  p.remember(new Set([a.id]))
  assert.deepEqual([...p.adopt(scope, inventory(caches(3)))], ['A3'])
})

test('optional folders need an explicit pick that a rescan forgets', () => {
  const p = new review.exports.Preferences()
  const folder = { ...caches(1)[0], kind: '闲置工作树', path: '.codex/worktrees/topic', suggested: false }
  assert.deepEqual([...p.adopt(['Codex'], inventory([folder]))], [])
  p.remember(new Set([folder.id]))
  assert.deepEqual([...p.adopt(['Codex'], inventory([{ ...folder, id: 'new' }]))], [])
})

test('default review remembers only continuously eligible cache identities in a completed scope', () => {
  const p = new review.exports.Preferences()
  const scope = ['Claude Code','Codex']
  const dm = { ...caches(1)[0], kind:'旧版发布包', path:'release/out.dmg', suggested:false, id:'old' }
  assert.deepEqual([...p.adopt(scope,inventory([...caches(1),dm]))], ['A1','B1','C1'])
  p.remember(new Set(['A1','C1','old']))
  p.remember(new Set(['old']))
  assert.deepEqual([...p.adopt(scope,inventory([caches(2)[0],caches(2)[2],dm]))], [])
  p.remember(new Set(['A2']))
  assert.throws(() => p.adopt(['Codex'],inventory([caches(2)[0],caches(2)[0]])))
  assert.deepEqual([...p.adopt([...scope].reverse(),inventory(caches(3)))],['A3'])
  const changed = caches(4)
  changed[0].fingerprint = 'replacement'
  assert.deepEqual([...p.adopt(scope,inventory(changed))],[])
})

test('unsafe or ambiguous evidence cannot enter a default review', () => {
  const { validateInventory } = review.exports
  const a = caches(1)[0]
  for (const change of [{kind:'未知'}, {kind:'构建产物'}, {kind:'旧版发布包'}, {suggested:undefined},
    {selectable:false}, {fingerprint:''}, {bytes:-1}, {bytes:NaN}]) {
    assert.throws(() => validateInventory(inventory([{...a,...change}])))
  }
  assert.throws(() => validateInventory({...inventory([a]),retained:[{root:a.root,path:a.path}]}))
  assert.throws(() => validateInventory({...inventory([a]),observed:[{root:a.root,path:a.path}]}))
  assert.throws(() => validateInventory(inventory([a,{...a,id:'other'}])))
  assert.throws(() => validateInventory({...inventory([a]),bytes:1}))
})

test('default confirmation requires a bijection even when totals and names match', () => {
  const {exactPreview} = review.exports
  const rows = caches(1)
  for (const change of [{ id: '' }, { bytes: 0 }, { items: rows.slice(1) }]) {
    assert.equal(exactPreview({ ...inventory(rows), ...change }, rows), false)
  }
  assert.equal(exactPreview(inventory(rows), [rows[0], rows[0], rows[2]]), false)
  assert.equal(exactPreview(inventory([...rows].reverse()),rows), true)
  assert.equal(exactPreview(inventory([rows[0],rows[0],rows[2]]),rows),false)
  for (const change of [{id:'stale'}, {project:'/wrong'}, {reason:'different'}, {root:'/other'}, {bytes:11}, {fingerprint:'new'}, {path:'y'}]) {
    assert.equal(exactPreview(inventory([{...rows[0],...change}, ...rows.slice(1)]),rows),false)
  }
})

test('default action results preserve skips, missing rows and non-successful restores', async () => {
  const {reconcile,restoreOne,fullPath} = review.exports
  const items = caches(1)
  const moved = { id:'move', canRestore:true, path:fullPath(items[0]), status:'已移入废纸篓', bytes:10 }
  const skip = { ...moved, id:'skip', canRestore:false, path:fullPath(items[1]), status:'已跳过' }
  assert.deepEqual(reconcile(items,[skip,moved]).map(r => r.status),['已移入废纸篓','已跳过','待核实'])
  assert.ok(reconcile(items,[moved,moved]).every(r => !r.canRestore))
  await assert.rejects(restoreOne(moved,async () => ({ ...moved, id:'other' })))
  await assert.rejects(restoreOne(moved,async () => ({...moved,status:'已恢复',canRestore:undefined})))
  const incomplete = { ...moved, canRestore:false, status:'内容不完整' }
  assert.equal(await restoreOne(moved,async () => incomplete),incomplete)
  assert.equal(await restoreOne(skip,async () => assert.fail('must not retry')),skip)
  assert.equal(fullPath({root:'C:\\Projects\\Example',path:'x.tsbuildinfo'}),'C:\\Projects\\Example\\x.tsbuildinfo')
})

test('only a complete, non-overlapping Cargo record can enter default selection', () => {
  const { validateInventory, exactPreview } = review.exports
  const item = {...caches(1)[0],kind:'构建产物',path:'target',project:'/A/Example',provenance:'cargo-check-frozen-twice-v1'}
  validateInventory(inventory([item]))
  for (const change of [{provenance:undefined},{provenance:'unknown'},{kind:'编译缓存',provenance:undefined},
    {path:'other/target'},{project:'/other'},{suggested:false}]) {
    const altered = inventory([{...item,...change}])
    assert.throws(() => validateInventory(altered))
    assert.equal(exactPreview(altered,[item]),false)
  }
  const child = {...caches(2)[0],path:'target/note.tsbuildinfo'}
  assert.throws(() => validateInventory({...inventory([item]),retained:[child]}))
  assert.throws(() => validateInventory(inventory([item,child])))
})

test('automatic caches require matching path, kind and evidence for the entire preview', () => {
  const { validateInventory, exactPreview } = review.exports
  const rust = 'target/release/deps/libkit-0123456789abcdef.rmeta'
  const node = 'node_modules/.package-lock.json'
  for (const [path,provenance] of [[rust,'cargo-rlib-v1'],[node,'npm-lock-v3'],
    ['dist/tsconfig.lib.tsbuildinfo'],['node_modules/.cache/tsconfig.client.tsbuildinfo']]) {
    const item = {...caches(1)[0],path,provenance}
    validateInventory(inventory([item]))
    for (const change of [{path:'../'+path},{path:'target'},{path:'node_modules'},{path:'package-lock.json'},
      {provenance:'unverified'},{path: path === rust ? node : rust,provenance:undefined},{suggested:false}]) {
      const invalid = inventory([{...item,...change}])
      assert.throws(() => validateInventory(invalid))
      assert.equal(exactPreview(invalid,[item]),false)
    }
  }
})

test('only project-local sha512 content paths with a tarball proof enter the workbench', () => {
  const { validateInventory, exactPreview } = review.exports
  const item = { ...caches(1)[0], path: '.npm/_cacache/content-v2/sha512/01/ab/'+'c'.repeat(124),
    provenance: 'npm-local-tarball-v1', bytes: 9*1024*1024 }
  validateInventory(inventory([item]))
  validateInventory(inventory([{...item, path:item.path.replace('.npm/', '.npm-cache/')}]))
  for (const patch of [{provenance:'npm-lock-v3'}, {provenance:undefined}, {path:item.path+'/note'},
    {path:'../'+item.path}, {path:item.path.slice(0,-1)}, {path:item.path+':stream'},
    {path:item.path.replace('/ab/', '/../')}, {path:'package.tgz'}, {suggested:false}]) {
    const changed = inventory([{...item,...patch}])
    assert.throws(() => validateInventory(changed))
    assert.equal(exactPreview(changed,[item]),false)
  }
})

test('registry copy proof permits only a canonical project content path and exact preview', () => {
  const { validateInventory, exactPreview } = review.exports
  const item = {...caches(1)[0], path: '.npm-cache/_cacache/content-v2/sha512/af/00/'+'e'.repeat(124),
    provenance:'npm-registry-copy-v1',bytes:4194304}
  validateInventory(inventory([item]))
  for (const path of ['../'+item.path, 'C:/'+item.path, item.path+':data', item.path.replace('content-v2','index-v5')]) {
    assert.throws(() => validateInventory(inventory([{...item,path}])))
  }
  assert.equal(exactPreview(inventory([{...item,provenance:'npm-local-tarball-v1'}]),[item]),false)
})

test('store copies and incremental objects require their own evidence and exact local path', () => {
  const { validateInventory, exactPreview } = review.exports
  const hash = 'a'.repeat(25)
  for (const [path, provenance] of [
    ['.yarn/cache/kit-npm-1.0.0-0123456789-aaaaaaaaaa.zip', 'yarn-archive-v1'],
    ['.pnpm-store/v10/files/12/'+'e'.repeat(126), 'pnpm-store-file-v1'],
    ['target/debug/incremental/kit-0123456789abc/s-0123456789-abcdefg-'+hash+'/'+hash+'.o','cargo-incremental-object-v1']
  ]) {
    const item = {...caches(1)[0], path, provenance, bytes:1048576}
    validateInventory(inventory([item]))
    for (const invalid of ['../'+path, 'C:/'+path, path+':data', path.slice(1), path.replaceAll('/', '\\')]) {
      assert.throws(() => validateInventory(inventory([{...item,path:invalid}])))
    }
    assert.equal(exactPreview(inventory([{...item,provenance:'npm-registry-copy-v1'}]),[item]),false)
  }
})
