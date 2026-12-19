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

test('tool files require the selected scope, a fresh manual choice and the exact tool preview', () => {
  const { Preferences, validateInventory, exactPreview } = review.exports
  const p = new Preferences()
  const path = 'Library/Caches/Codex/Default/Cache/Cache_Data/0123456789abcdef_0'
  const tool = { ...caches(0)[0], path, suggested:false, kind:'工具缓存与日志', tool:'Codex 缓存', provenance:'tool-cache-v1' }
  const list = inventory([tool])
  assert.throws(() => p.adopt(['Codex'], list))
  assert.equal(p.adopt([tool.tool], list).size, 0)
  p.remember(new Set([tool.id]))
  assert.equal(p.adopt([tool.tool], list).size, 0)
  assert.ok(exactPreview(list,[tool]))
  for (const change of [
    {suggested:true}, {kind:'编译缓存'}, {tool:'Cursor 缓存'}, {provenance:''},
    {path:path.replace('Default','..')}, {path:path.replace('Cache_Data','Cookies')},
    {path:'Library/Caches/Codex/Default/Cache'}, {path:'.codex/auth.json'},
    {tool:'Claude Code 日志',path:'.claude/projects/lab/session.jsonl'},
    {tool:'MCP 缓存',path:'Library/Caches/ms-playwright-mcp/mcp-lab/Default/Local Storage/0123456789abcdef_0'},
  ]) {
    const invalid = inventory([{ ...tool, ...change }])
    assert.throws(() => validateInventory(invalid))
    assert.equal(exactPreview(invalid, [tool]), false)
  }
  assert.equal(exactPreview(inventory([{ ...tool, fingerprint:'replaced' }]), [tool]), false)
})

test('session and cache icons resolve to local product marks without a Claude fallback', () => {
  const mod = { exports:{} }
  const src = buildSync({
    entryPoints:['src/simple/agent.tsx'], platform:'node', bundle:true, write:false,
    format:'cjs', jsx:'automatic', external:['react'],
  }).outputFiles[0].text
  new Function('module', 'exports', 'require', src)(mod, mod.exports, require)
  const { Agent } = mod.exports
  const { renderToStaticMarkup } = require('react-dom/server')
  const render = name => renderToStaticMarkup(Agent({ name }))
  const expected = new Map([
    ['Claude Code','claude.svg'], ['Codex','codex.png'], ['Gemini CLI','gemini.png'],
    ['Codex 缓存','codex.png'], ['Claude Code 日志','claude.svg'], ['Claude 桌面日志','claude.svg'],
    ['Claude 桌面缓存','claude.svg'], ['Codex 桌面缓存','codex.png'], ['Cursor 扩展与日志','cursor.svg'],
    ['Cursor 缓存','cursor.svg'], ['MCP 缓存','mcp.svg'], ['VS Code 缓存','vscode.png'],
    ['Gemini 浏览器缓存','gemini.png'], ['Codex 插件目录缓存','codex.png'], ['Codex 组件缓存','codex.png'],
    ['Codex 图形缓存','codex.png'], ['VS Code 图形缓存','vscode.png'], ['Cursor 图形缓存','cursor.svg'], ['Claude 图形缓存','claude.svg'],
  ])
  for (const [name, file] of expected) {
    assert.ok(render(name).includes('src="/agents/'+file+'"'), name)
    assert.ok(require('node:fs').statSync('public/agents/'+file).size > 0)
  }
  assert.doesNotMatch(render('Unknown'), /claude|<img/)

})

const products = { exports:{} }
new Function('module', 'exports', buildSync({
  entryPoints:['src/simple/products.ts'], platform:'node', bundle:true, write:false, format:'cjs',
}).outputFiles[0].text)(products,products.exports)

test('one product includes all available scopes and preserves historical partial grants', () => {
  const { productScopes, toggleProduct, distinctMarks } = products.exports
  const names = ['Claude Code','Codex','Claude Code 日志','Claude 桌面缓存','Codex 缓存','Cursor 缓存','Cursor 扩展与日志','VS Code 缓存','Gemini CLI','MCP 缓存']
  const saved = ['Claude Code','Codex 缓存']
  const groups = productScopes(names,saved)
  assert.deepEqual(distinctMarks(names), ['Claude','Codex','Cursor','VS Code','Gemini CLI','MCP'])
  assert.deepEqual(groups.map(g => g.state),['mixed','mixed',false,false,false,false])
  const all = toggleProduct(saved,groups[0])
  assert.deepEqual(all,['Claude Code','Codex 缓存','Claude Code 日志','Claude 桌面缓存'])
  assert.deepEqual(toggleProduct(all,productScopes(names,all)[0]),['Codex 缓存'])
  assert.deepEqual(saved,['Claude Code','Codex 缓存'])
})

test('one project appears in both products without changing the inventory or authorizing duplicates', () => {
  const { productItems } = products.exports
  const common = caches(0)[0]
  const log = { ...common, id:'log', tool:'Claude Code 日志' }
  const items = [common,log]
  const sources = ['Claude Code','Claude Code','Codex'].map(source=>({source,projectPath:common.root}))
  const grouped = productItems(items, sources)
  assert.deepEqual(grouped.map(g=>[g.name, g.rows.map(i=>i.id)]),[['Claude',[common.id,'log']],['Codex',[common.id]]])
  assert.equal(items.length,2)
  assert.equal(grouped[0].rows[0],grouped[1].rows[0])
})

test('editor artifacts must match their own product, verified kind and exact path', () => {
  const { validateInventory, Preferences }=review.exports
  const tool = 'VS Code 缓存'
  const prefix = 'Library/Application Support/Code/'
  const item = {...caches(0)[0], kind:'工具缓存与日志', provenance:'tool-cache-v1', suggested:false, tool}
  for (const relative of ['Cache/Cache_Data/1234567890abcdef_0','CachedExtensionVSIXs/sample.ext-1.2.3',
    'logs/20260113T130000/window1/exthost/sample.ext/test.log','CachedData/'+'a'.repeat(40)+'/chrome/js/0123456789abcdef_0']) {
    const list = inventory([{...item,path:prefix+relative}])
    assert.equal(new Preferences().adopt([tool],list).size,0)
    assert.throws(()=>new Preferences().adopt(['Cursor 缓存'],list))
    assert.throws(()=>validateInventory(inventory([{...list.items[0],tool:'Cursor 扩展与日志'}])))
  }
  for (const path of ['User/settings.json', 'WebStorage/2/CacheStorage/a/1234567890abcdef_0',
    'logs/../notes.log','CachedExtensionVSIXs/random.zip','CachedData/123/chrome/js/0123456789abcdef_0'])
    assert.throws(()=>validateInventory(inventory([{...item,path:prefix+path}])))
})


test('retained editor data remains visible without becoming selectable', () => {
  const notes = ['Cursor 缓存','Cursor 扩展与日志','VS Code 缓存','关联程序'].map(kind=>({kind,root:'/demo'}))
  const groups = products.exports.productItems([],[],notes)
  assert.deepEqual(groups.map(g=>[g.name,g.rows.length,g.held.length]),[['Cursor',0,2],['VS Code',0,1]])
})

test('editor notices distinguish running, occupied and unknown, with one rescan action', () => {
  const mod = { exports:{} }
  const src = buildSync({
    entryPoints:['src/simple/cache-list.tsx'], platform:'node', bundle:true, write:false,
    format:'cjs', jsx:'automatic', external:['react'],
  }).outputFiles[0].text
  new Function('module','exports','require',src)(mod,mod.exports,require)
  const { renderToStaticMarkup } = require('react-dom/server')
  const render = (notices,busy=false) => renderToStaticMarkup(mod.exports.EditorNoticeBar({ notices,busy,rescan:()=>{} }))
  assert.equal(render([]),'')
  const running = render(['VS Code','Cursor'].map(editor=>({editor,state:'running'})))
  for (const editor of ['VS Code','Cursor']) {
    assert.ok(running.includes(editor+' 正在运行'))
    assert.ok(running.includes('退出 '+editor+' 后重新扫描'))
  }
  assert.equal(running.match(/<button/g).length,1)
  assert.match(render([{editor:'Cursor',state:'busy'}]),/Cursor 目录被占用/)
  const unknown = render([{editor:'VS Code',state:'unknown'}],true)
  assert.doesNotMatch(unknown,/正在运行|目录被占用/)
  assert.match(unknown,/无法确认.*VS Code/)
  assert.match(unknown,/<button disabled/)
})

test('new cache grants stay separate and require an exact tool, location and provenance', () => {
  const { Preferences, isTool, validateInventory, exactPreview } = review.exports
  const { productScopes, cacheGroups } = products.exports
  const gemini = '.gemini/antigravity-browser-profile/'
  const apps = 'Library/Application Support/'
  const stream = '0123456789abcdef_0'
  const hash = 'a'.repeat(64)
  const graphics = 'graphics-cache-v1'
  const toolCache = 'tool-cache-v1'
  const prior = ['Gemini CLI','Codex 缓存','Codex 桌面缓存','Claude 桌面缓存','Cursor 缓存','VS Code 缓存']
  const specs = [
    ['Gemini 浏览器缓存',gemini+'Default/Cache/Cache_Data/'+stream,'网页缓存'],
    ['Gemini 浏览器缓存',gemini+'Default/Code Cache/js/'+stream,'代码缓存'],
    ['Gemini 浏览器缓存',gemini+'component_crx_cache/'+hash,'组件缓存'],
    ['Gemini 浏览器缓存',gemini+'extensions_crx_cache/'+hash,'组件缓存'],
    ['Gemini 浏览器缓存',gemini+'Default/DawnWebGPUCache','图形缓存'],
    ['Gemini 浏览器缓存',gemini+'GraphiteDawnCache','图形缓存'],
    ['Codex 插件目录缓存','.codex/cache/remote_plugin_catalog/0123456789abcdef.json','插件目录缓存'],
    ['Codex 组件缓存',apps+'Codex/component_crx_cache/'+hash,'组件缓存'],
    ['Codex 组件缓存',apps+'Codex/extensions_crx_cache/'+hash,'组件缓存'],
    ['Codex 图形缓存',apps+'Codex/GPUPersistentCache','图形缓存'],
    ['Claude 图形缓存',apps+'Claude/GraphiteDawnCache','图形缓存'],
    ['VS Code 图形缓存',apps+'Code/DawnGraphiteCache','图形缓存'],
    ['Cursor 图形缓存',apps+'Cursor/GPUCache','图形缓存'],
  ]
  const grants = [...new Set(specs.map(([tool]) => tool))]
  const groups = productScopes([...prior,...grants],prior)
  assert.deepEqual(groups.map(g=>g.name),['Gemini CLI','Codex','Claude','Cursor','VS Code'])
  assert.ok(groups.every(g=>g.state==='mixed'))
  for (const [tool,path,label] of specs) {
    const provenance = label === '图形缓存' ? graphics : toolCache
    const item = { ...caches(0)[0], tool, path, provenance, kind:'工具缓存与日志', suggested:false }
    const inv = inventory([item])
    assert.equal(isTool(tool),true)
    assert.equal(new Preferences().adopt([tool],inv).size,0)
    assert.throws(()=>new Preferences().adopt(prior,inv))
    assert.equal(cacheGroups([item],[])[0].label,label)
    assert.equal(cacheGroups([],[{kind:tool,path}])[0].label,label)
    for (const wrong of grants.filter(g=>g!==tool)) assert.throws(()=>validateInventory(inventory([{...item,tool:wrong}])))
    for (const change of [{suggested:true}, {path:path+'/index'}, {path:path+'/../x'}, {provenance:provenance===graphics ? toolCache : graphics}])
      assert.equal(exactPreview(inventory([{...item,...change}]),[item]),false)
    if (provenance===graphics)
      assert.throws(()=>validateInventory({...inv,retained:[{ root:item.root, path:path+'/notes.txt' }]}))
  }
  for (const [tool,path,provenance=toolCache] of [
    ['Gemini 浏览器缓存','.gemini/tmp/Cache/'+stream],
    ['Gemini 浏览器缓存',gemini+'Default/Local Storage/'+stream],
    ['Gemini 浏览器缓存',gemini+'Default/GraphiteDawnCache',graphics],
    ['Gemini 浏览器缓存',gemini+'GPUCache',graphics],
    ['Codex 插件目录缓存','.codex/cache/remote_plugin_catalog/notes.json'],
    ['Codex 组件缓存',apps+'Codex/component_crx_cache/'+hash.toUpperCase()],
    ['Codex 组件缓存',apps+'Codex/component_crx_cache/metadata.json'],
    ['Codex 图形缓存',apps+'Codex/GPUCache/index',graphics],
    ['VS Code 图形缓存',apps+'Code/User/GPUCache',graphics],
  ]) assert.throws(()=>validateInventory(inventory([{...caches(0)[0],kind:'工具缓存与日志',suggested:false,tool,path,provenance}])))
})

test('only known Claude desktop log filenames use the dedicated log grant', () => {
  const { Preferences } = review.exports
  const tool = 'Claude 桌面日志'
  const row = {...caches(0)[0], kind:'工具缓存与日志', provenance:'tool-cache-v1', suggested:false, tool}
  const list = path => inventory([{...row,path:'Library/Logs/Claude/'+path}])
  assert.equal(new Preferences().adopt([tool],list('main1.log')).size,0)
  assert.throws(()=>new Preferences().adopt(['Claude Code 日志'],list('main1.log')))
  assert.throws(()=>new Preferences().adopt([tool],list('notes.log')))
})

for (const [product, prefix, other] of [['VS Code','vscode','cursor'],['Cursor','cursor','vscode']]) {
  test(product + ' obsolete versions require their own grant, exact directory and provenance', () => {
    const { Preferences, validateInventory } = review.exports
    const tool = product + ' 过期扩展'
    const base = '.' + prefix + '/extensions'
    const entry = { ...caches(0)[0], kind:'工具缓存与日志', tool, provenance:prefix+'-obsolete-v1',
      path:base+'/demo.sample-2.3.4-darwin-arm64', suggested:false }
    assert.equal(new Preferences().adopt([tool],inventory([entry])).size,0)
    const grants = ['VS Code 缓存','Cursor 缓存','Cursor 扩展与日志', (product === 'Cursor' ? 'VS Code' : 'Cursor')+' 过期扩展']
    assert.throws(()=>new Preferences().adopt(grants,inventory([entry])))
    for (const change of [{path:base}, {path:entry.path+'/package.json'}, {path:entry.path+'.vsix'},
      {path:entry.path.replace(prefix,other)}, {provenance:other+'-obsolete-v1'},
      {path:base+'/../unsafe.demo-1.2.3'}, {provenance:'tool-cache-v1'}, {suggested:true}])
      assert.throws(()=>validateInventory(inventory([{...entry,...change}])))
    const groups = products.exports.productScopes([...grants, tool],grants)
    assert.equal(groups.length,2)
    assert.equal(groups.find(g=>g.name===product).state,'mixed')
    assert.equal(products.exports.cacheGroups([entry],[])[0].label,'过期扩展')
  })
}

test('cache type accounting covers the entire inventory, including retained data, independently of pages', () => {
  const { cacheGroups } = products.exports
  const base = { ...caches(0)[0], tool:'VS Code 缓存', kind:'工具缓存与日志', provenance:'tool-cache-v1', suggested:false }
  const entries = Array.from({length:10001},(_,i)=>({...base, id:String(i), bytes:4096,
    path:'Library/Application Support/Code/Cache/'+i.toString(16).padStart(16,'0')+'_0'}))
  const held = [{kind:base.tool,path:'Library/Application Support/Code/Cache/index',bytes:4096},
    {kind:base.tool,path:'Library/Application Support/Code/WebStorage/1',bytes:128},
    {kind:'VS Code 过期扩展',path:'.vscode/extensions/demo.old-1.2.3',bytes:null}]
  const groups = cacheGroups(entries,held)
  assert.deepEqual(groups.map(g=>[g.label,g.eligible,g.occupied,g.unknown]),[
    ['网页缓存',10001*4096,10002*4096,false],['离线缓存',0,128,false],['过期扩展',0,0,true]])
  const { Preferences, exactPreview }=review.exports
  const pref = new Preferences()
  assert.equal(pref.adopt([base.tool],inventory(entries)).size,0)
  const selected = pref.remember(new Set(groups[0].files.map(f=>f.id)))
  assert.equal(selected.size,10001)
  selected.delete('88')
  const partial = entries.filter(i=>selected.has(i.id))
  assert.equal(exactPreview(inventory(partial),partial),true)
  assert.equal(exactPreview(inventory(entries),partial),false)
})
