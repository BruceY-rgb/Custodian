const {test} = require('node:test')
const assert = require('node:assert/strict')
const createReview = new Function(require('node:fs').readFileSync(require.resolve('./selection.js'), 'utf8') + '\nreturn createReview')()
const batch = n => ['A','B','C'].map(project=>({
  id:project+n, project, kind:'编译缓存', path:'x.tsbuildinfo', fingerprint:'v1',
  ready:true, decision:'建议', size:20,
}))
test('B is busy after category exclusion, reselecting A does not revive B or C',()=>{
  const r=createReview()
  assert.deepEqual(r.scan(batch(1)),['A1','B1','C1'])
  assert.deepEqual(r.pick(['B1'],false),['A1','C1'])
  assert.deepEqual(r.pick(['A1','B1','C1'],false),[])
  const busy=batch(2)
  busy[1].ready=false
  assert.deepEqual(r.scan(busy),[])
  assert.deepEqual(r.pick(['A2','B2'],true),['A2'])
  const old=r.preview()
  assert.deepEqual(r.scan(batch(3)),['A3'])
  const fresh=r.preview()
  assert.equal(r.check(old,batch(3)),null)
  assert.deepEqual(r.check(fresh,batch(3)),['A3'])
  assert.equal(r.check(fresh,batch(3)),null)
})
test('changed, unknown, missing, duplicated or manually opted in items cannot inherit approval',()=>{
  for(const patch of [{project:'other'},{fingerprint:''},{fingerprint:'new'},{decision:'需确认'},
      {ready:false},{decision:'unknown'}]){
    const r=createReview()
    r.scan(batch(1))
    const live=batch(1)
    Object.assign(live[0],patch)
    assert.deepEqual(r.check(r.preview(),live),['B1','C1'])
    assert.deepEqual(r.scan(live),['B1','C1'])
    assert.deepEqual(r.scan(batch(2)),['B2','C2'])
  }
  const r=createReview(), first=batch(1)
  first[0].decision='需确认'
  r.scan(first)
  r.pick(['A1'],true)
  const ticket=r.preview()
  r.cancel()
  assert.equal(r.check(ticket,first),null)
  assert.deepEqual(r.scan(first),['B1','C1'])
  assert.deepEqual(r.scan([...first,first[1]]),[])
  assert.equal(r.preview(),null)
})
test('conflicting evidence about a single path blocks both selection and live check',()=>{
  const r=createReview()
  const first=batch(1)
  const conflict=[...first,{...first[0],id:'extra',ready:false,decision:'保留'}]
  assert.deepEqual(r.scan(conflict),[])
  const fresh=createReview()
  fresh.scan(first)
  assert.equal(fresh.check(fresh.preview(),conflict),null)
})
