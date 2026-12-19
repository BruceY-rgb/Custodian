const assert = require('node:assert/strict')
const { test } = require('node:test')
const { buildSync } = require('esbuild')
const { createElement } = require('react')
const { renderToStaticMarkup } = require('react-dom/server')

const { outputFiles } = buildSync({
  stdin: {
    contents: `export { matchesPreview, reviewGroup } from './docker-model'
      export { projectInventory } from './docker-project-model'
      export { DockerCard } from './docker-report'`,
    resolveDir: 'src/simple',
  },
  jsx: 'automatic', external: ['react'], loader: { '.css': 'empty' },
  platform: 'node', bundle: true, write: false, format: 'cjs',
})
const m = { exports: {} }
new Function('module', 'exports', 'require', outputFiles[0].text)(m, m.exports, require)
const { matchesPreview, reviewGroup, projectInventory, DockerCard } = m.exports

// The platform has already verified the graph, classified the records and sorted them.
const cache = (name, bytes, parents = [], state = 'review') => ({
  name, key: 'cache:' + name, bytes, parents: parents.map(id => 'cache:' + id), state,
})
const rows = [
  cache('B', 200, ['A']), cache('A', 100), cache('C', 300, ['A']),
  cache('D', 400, [], 'protected'), cache('E', 500, ['D'], 'protected'),
  cache('F', 600, [], 'protected'), cache('G', 700, [], 'unknown'),
  cache('H', 800, [], 'protected'), cache('I', 900, [], 'protected'),
]
test('keeping either child protects the shared parent and leaves its sibling for review', () => {
  const group = { kind: 'cache', rows }
  for (const [kept, expected, bytes] of [
    [['B'], ['C'], 300], [['C'], ['B'], 200], [['B', 'C'], [], 0],
    [['A'], ['B', 'C'], 500], [[], ['B', 'A', 'C'], 600],
  ]) {
    const result = reviewGroup(group, new Set(kept.map(id => 'cache:' + id)))
    assert.deepEqual(result.review.map(row => row.name), expected)
    assert.equal(result.recordBytes, bytes)
    assert.deepEqual(result.blockedBy.get('cache:A') ?? [], kept.filter(id => id !== 'A'))
  }
})
test('the current snapshot determines dependencies even beyond the first page', () => {
  const rows = Array.from({length: 10000}, (_, i) => cache(String(i), 10, i ? [i - 1] : []))
  const kept = new Set(['cache:9999'])
  assert.equal(reviewGroup({kind: 'cache', rows}, kept).recordBytes, 0)
  rows[9999] = cache('9999', 10, [3])
  assert.equal(reviewGroup({kind: 'cache', rows}, kept).recordBytes, 99950)
  assert.equal(reviewGroup({kind: 'cache', rows}, new Set()).recordBytes, 100000)
})
test('a kept image remains dangling but no longer needs review', () => {
  const group = { kind: 'images', rows: [{ key: 'images:1', dangling: true, state: 'review' }] }
  const result = reviewGroup(group, new Set(['images:1']))
  assert.equal(result.review.length, 0)
  assert.equal(result.dangling, 1)
})

function reportMarkup(groups, diskBytes = null, kept = new Set(), actions) {
  const report = { startedAt: 1, finishedAt: 2, version: '1.56', engineKey: 'private-key', groups, diskBytes }
  return renderToStaticMarkup(createElement(DockerCard, { report, kept, actions }))
}

test('only a verified empty cache is shown as zero records', () => {
  const empty = reportMarkup([{ kind: 'cache', rows: [], bytes: 0, reclaimable: 0 }])
  assert.match(empty, /0 条旧缓存待复核 · 记录大小 0 B/)
  const missing = reportMarkup([{ kind: 'cache', rows: [], warning: '未完整读取明细' }])
  assert.match(missing, /未完整读取明细/)
  assert.match(missing, /无法核实/)
  assert.match(missing, /未提供/)
  assert.doesNotMatch(missing, /0 条|0 项|0 B/)
})

test('displayed estimates stay separate from host blocks and review bytes', () => {
  const group = { kind: 'cache', rows, bytes: null, reclaimable: 1026598435 }
  const markup = reportMarkup([group], 12 * 2 ** 30, new Set(['cache:B']))
  assert.match(markup, /12.00 GiB/)
  assert.match(markup, /1\.03 GB/)
  assert.match(markup, /1 条旧缓存待复核 · 记录大小 300 B/)
  assert.match(markup, /未提供/)
  assert.doesNotMatch(markup, /private-key|cache:B|checkbox/)
})

const leaf = { ...cache('leaf', 100, ['parent']), mutable: false, eligible: true }
const parent = { ...cache('parent', 200), mutable: false, eligible: true }
test('preview requires a backend grant, an immutable unkept leaf and an intact cache report', () => {
  const group = { kind: 'cache', rows: [parent, leaf] }
  assert.deepEqual([...reviewGroup(group, new Set()).eligible], [leaf])
  const kept = reviewGroup(group, new Set([leaf.key]))
  assert.equal(kept.eligible.size, 0)
  assert.deepEqual(kept.blockedBy.get(parent.key), [leaf.name])
  for (const kind of ['images', 'containers', 'volumes']) {
    assert.equal(reviewGroup({ ...group, kind }, new Set()).eligible.size, 0)
  }
  assert.equal(reviewGroup({ ...group, warning: '未完整读取' }, new Set()).eligible.size, 0)
  for (const change of [
    { mutable: true }, { mutable: null }, { mutable: undefined }, { state: 'protected' }, { state: 'unknown' },
    { eligible: false }, { eligible: undefined }, { bytes: null }, { bytes: 0 }, { bytes: Number.MAX_SAFE_INTEGER + 1 },
  ]) {
    assert.equal(reviewGroup({ ...group, rows: [parent, { ...leaf, ...change }] }, new Set()).eligible.size, 0)
  }
})

test('a protected child blocks every ancestor across a merge and leaves its sibling alone', () => {
  const child = { ...cache('protected', 100, ['parent', 'other'], 'protected'), mutable: true }
  const sibling = { ...leaf, parents: ['cache:other'] }
  const chain = [cache('root', 100), cache('parent', 100, ['root']), cache('other', 100, ['root'])]
  const result = reviewGroup({ kind: 'cache', rows: [...chain, child, sibling] }, new Set())
  assert.deepEqual([...result.eligible], [sibling])
  assert.deepEqual(result.blockedBy.get('cache:root'), ['parent', 'other'])
  assert.deepEqual(result.blockedBy.get('cache:parent'), ['protected'])
})

test('preview identity and byte count have to match the selected row', () => {
  const plan = { key: leaf.key, bytes: leaf.bytes, id: 'ticket' }
  assert.equal(matchesPreview(leaf, plan), true)
  for (const change of [{ id: '' }, { id: 1 }, { bytes: 99 }, { key: parent.key }, { ttlSeconds: 0 }]) {
    assert.equal(matchesPreview(leaf, { ...plan, ...change }), false)
  }
})

test('rendering eligible rows alone never requests a preview or prechecks a confirmation', () => {
  const actions = { preview: assert.fail, lock: assert.fail, execute: assert.fail, cancel: assert.fail, rescan: assert.fail }
  const groups = [{ kind: 'cache', rows: [parent, leaf] }]
  const markup = reportMarkup(groups, null, new Set(), actions)
  assert.match(markup, /1 条可单独核对清理/)
  assert.match(markup, /无法撤销/)
  assert.doesNotMatch(markup, /checkbox|<dialog|cache:leaf|private-key/)
  for (const readonly of [reportMarkup(groups), reportMarkup(groups, null, new Set([leaf.key]), actions)]) {
    assert.match(readonly, /只读/)
    assert.doesNotMatch(readonly, /可单独核对清理|checkbox|<dialog/)
  }
})

test('safe and protected bytes count only available cache leaves, recomputing on keep', () => {
  const group = { kind: 'cache', rows: [parent, leaf], bytes: 300, reclaimable: 300 }
  const first = reviewGroup(group, new Set())
  assert.equal(first.recordBytes, 300)
  assert.equal(first.safeBytes, 100)
  assert.equal(first.protectedBytes, 200)
  const marked = reviewGroup(group, new Set([leaf.key]))
  assert.equal(marked.safeBytes, 0)
  assert.equal(marked.protectedBytes, 300)
  assert.equal(reviewGroup(group, new Set()).safeBytes, 100)
  const mutable = { ...leaf, mutable: true, eligible: false, state: 'protected' }
  const protectedGroup = { ...group, rows: [parent, mutable] }
  const markup = reportMarkup([protectedGroup])
  assert.match(markup, /data-docker-metric="total"><small>占用<\/small>300 B/)
  assert.match(markup, /data-docker-metric="reclaimable"><small>Docker 估计可回收<\/small>300 B/)
  assert.match(markup, /data-docker-metric="safe"><small>安全可清理<\/small>0 B/)
  assert.match(markup, /data-docker-metric="protected"><small>受保护空间<\/small>300 B/)
})

test('read-only categories use the aggregate, never the sum of shared layers or the reclaim estimate', () => {
  for (const kind of ['images', 'containers', 'volumes']) {
    const group = { kind, bytes: 240, reclaimable: 123, rows: [parent, leaf] }
    const model = reviewGroup(group, new Set())
    assert.equal(model.safeBytes, 0)
    assert.equal(model.protectedBytes, 240)
    assert.equal(reviewGroup({ ...group, bytes: null }, new Set()).protectedBytes, null)
  }
})

test('uncertain amounts are not presented as verified zero or derived from missing data', () => {
  for (const change of [
    { warning: '缓存明细未核实' }, { bytes: 299 }, { bytes: -1 },
    { rows: [{ ...leaf, state: 'unknown' }] }, { rows: [{ ...leaf, mutable: null }] },
    { rows: [{ ...leaf, bytes: null }] }, { rows: [{ ...leaf, bytes: -1 }] },
    { bytes: null, rows: [parent, { ...leaf, bytes: Number.MAX_SAFE_INTEGER }] },
  ]) {
    const group = { kind: 'cache', rows: [parent, leaf], bytes: 300, ...change }
    const model = reviewGroup(group, new Set())
    assert.equal(model.safeBytes, null)
    assert.equal(model.protectedBytes, null)
    assert.equal(reportMarkup([group]).match(/未核实<\/span>/g).length, 2)
  }
  assert.equal(reviewGroup({ kind: 'cache', rows: [leaf], bytes: 101 }, new Set()).eligible.size, 0)
  const legacy = reviewGroup({ kind: 'cache', rows: [parent, leaf], bytes: null }, new Set())
  assert.equal(legacy.safeBytes, 100)
  assert.equal(legacy.protectedBytes, null)
})

test('the report conveys a scoped scan notice without exposing backend identifiers', () => {
  const report = {
    startedAt: 1, finishedAt: 2, version: '1.56', engineKey: 'private-key', groups: [],
    notice: 'Docker 未完整响应，请稍后重新扫描。',
  }
  const markup = renderToStaticMarkup(createElement(DockerCard, { report, kept: new Set() }))
  assert.match(markup, /role="status">Docker 未完整响应，请稍后重新扫描。/)
  assert.doesNotMatch(markup, /private-key/)
})

test('project review assigns each object once, retaining active consumers only as evidence', () => {
  const named = { projectNames: ['unknown'], projectEvidence: 'label', state: 'protected', refKeys: [] }
  const groups = [
    { kind: 'containers', rows: [
      { ...named, key: 'containers:c', containerState: 'exited', bytes: 4, refKeys: ['images:i'] },
      { ...named, key: 'containers:running', containerState: 'running', bytes: 99, refKeys: ['images:i'] },
    ] },
    { kind: 'images', rows: [
      { key: 'images:i', bytes: 200, uniqueBytes: 30, projectNames: ['other', 'unknown'],
        projectEvidence: 'shared', refKeys: ['containers:c', 'containers:running'] },
      { ...named, key: 'images:b', bytes: 120, uniqueBytes: 40, projectEvidence: 'reference' },
    ] },
    { kind: 'volumes', rows: [{ key: 'volumes:db', project: 'unknown / db', bytes: 22, refKeys: [] }] },
    { kind: 'cache', rows: [leaf], warning: 'unrelated' },
  ]
  const result = projectInventory(groups)
  assert.equal(result.total, 4)
  assert.equal(result.otherContainers, 1)
  assert.equal(result.incomplete, false)
  assert.equal(result.byKey.get('containers:running').row.containerState, 'running')
  assert.deepEqual(result.sections.map(s => [s.id, ...s.stats.map(v => v.bytes)]), [
    ['project:unknown', 40, 4, 0], ['shared', 30, 0, 0], ['unknown', 0, 0, 22],
  ])
})

test('incomplete project evidence never implies a zero size or a verified exit', () => {
  const groups = [
    { kind: 'images', rows: [{ key: 'images:i', bytes: 500, uniqueBytes: null, refKeys: null }] },
    { kind: 'containers', rows: [{ key: 'containers:c', detail: '已退出', containerState: null }] },
    { kind: 'volumes', rows: [{ key: 'volumes:v', bytes: null }, { key: 'volumes:v', bytes: 300 }] },
  ]
  const result = projectInventory(groups)
  assert.equal(result.incomplete, true)
  assert.equal(result.total, 2)
  assert.deepEqual(result.sections[0].stats.map(s => s.bytes), [null, 0, null])
})

test('project subtotals cover every page even with more than 50 items', () => {
  const rows = Array.from({ length: 1200 }, (_, i) => ({
    key: 'volumes:' + i, bytes: i, name: 'unrelated', projectEvidence: 'unknown', refKeys: [],
  }))
  const { sections } = projectInventory([{ kind: 'volumes', rows }])
  assert.equal(sections.length, 1)
  assert.equal(sections[0].stats[2].bytes, 1199 * 600)
  assert.equal(sections[0].items[0].row.bytes, 1199)
})

test('only verified dangling unique bytes count as safe, never manual images or writable layers', () => {
  const auto = { key:'images:1', name:'unused', deletion:'recommended', state:'review',
    bytes:90, uniqueBytes:40, refs:0, unreferenced:true, refKeys:[], dangling:true, multiPlatform:false, aliases:[] }
  const manual = { ...auto, key:'images:2', name:'demo:v1', state:'protected', deletion:'manual',
    aliases:['demo:v1'], tagged:true, dangling:false }
  const group = {kind:'images', bytes:140, rows:[auto,manual]}
  const result = reviewGroup(group,new Set())
  assert.deepEqual([...result.eligible],[auto])
  assert.deepEqual([...result.manual],[manual])
  assert.equal(result.safeBytes,40)
  assert.equal(result.protectedBytes,100)
  const held=reviewGroup(group,new Set([manual.key,auto.key]))
  assert.equal(held.manual.size + held.eligible.size + held.safeBytes,0)
  for (const change of [{ refs:1 }, {refKeys:null}, {state:'unknown'}, {deletion:undefined}]) {
    const r=reviewGroup({...group,rows:group.rows.map(row=>({...row,...change}))}, new Set())
    assert.equal(r.manual.size+r.eligible.size,0)
  }
  const exited = {key:'containers:1',state:'protected',bytes:80,deletion:'manual',containerState:'exited',at:1,refKeys:[auto.key]}
  const c = {kind:'containers',bytes:80,rows:[exited]}
  assert.equal(reviewGroup(c,new Set()).manual.size,1)
  assert.equal(reviewGroup(c,new Set()).safeBytes,0)
  for (const g of [{...c,kind:'volumes'},{...c,warning:'missing'},{...c,rows:[{...exited,containerState:'running'}]}])
    assert.equal(reviewGroup(g,new Set()).manual.size,0)
  const markup=reportMarkup([group,c],null,new Set(),{})
  assert.match(markup,/推荐清理 1 项/)
  assert.match(markup,/仅手动删除 2 项/)
  assert.doesNotMatch(markup,/<dialog|checkbox/)
})
