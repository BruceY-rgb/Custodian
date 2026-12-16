// Loaded only in the opt-in macOS fixture WebView with three independently
// created caches. The host verifies file identities, contents and controls.
;(async () => {
  const post = async body => {
    const r = await fetch('/' + qa.nonce, {method:'POST',body})
    if (!r.ok) throw Error('checkpoint')
  }
  let stage='boot'
  try {
    const command = (action, args={})=>window.__TAURI_INTERNALS__.invoke('workbench',{request:{action,...args}})
    const check = ok=>{if(!ok)throw Error(stage)}
    const review = createReview()
    const seen = new Set()
    let rows, inventory
    async function scan(indices) {
      const w = await command('scan_workspace',{scope:['Codex','Claude Code'],
        recommendations:true,scanId:crypto.randomUUID()})
      inventory=w.recommendations
      rows=indices.map(i=>{
        const matches=inventory.items.filter(r=>r.root+'/'+r.path===qa.targets[i])
        check(matches.length===1)
        const r=matches[0]
        check(r.selectable && r.kind==='编译缓存' && !seen.has(r.id))
        seen.add(r.id)
        return {...r,project:r.root,fingerprint:qa.proofs[i],decision:'建议',ready:true,size:r.bytes}
      })
      check(inventory.items.filter(r=>qa.targets.includes(r.root+'/'+r.path)).length===indices.length)
      return review.scan(rows)
    }
    const preview=async ids=>{
      const p=await command('preview_project',{inventoryId:inventory.id,ids})
      check(p.items.length===1 && p.items[0].id===rows[0].id &&
        p.items[0].root+'/'+p.items[0].path===qa.targets[0] && p.bytes===rows[0].bytes)
      return p
    }
    stage='first'
    check((await scan([0,1,2])).length===3)
    check(review.pick([rows[1].id],false).length===2)
    check(review.pick(rows.map(r=>r.id),false).length===0)
    stage='busy'
    await post('stage-hold')
    check(!(await scan([0,2])).length)
    const a = review.pick([rows[0].id],true)
    const old = await preview(a)
    const ticket = review.preview()
    stage='rescan'
    await post('stage-release')
    const next=await scan([0,1,2])
    check(next.length===1 && next[0]===rows[0].id && review.check(ticket,rows)===null)
    stage='expired'
    const refused=await command('execute_project',{previewId:old.id}).then(()=>false,()=>true)
    check(refused)
    stage='move'
    const fresh=await preview(next)
    check(review.check(review.preview(),rows)?.[0]===next[0])
    const {receipts}=await command('execute_project',{previewId:fresh.id})
    check(receipts.length===1 && receipts[0].canRestore && receipts[0].path===qa.targets[0])
    await post('stage-only-A')
    stage='undo'
    const result=await command('restore_project',{receiptId:receipts[0].id})
    check(result.status==='已恢复')
    await post('recovered')
  } catch {
    await post('failed-'+stage)
  }
})()
