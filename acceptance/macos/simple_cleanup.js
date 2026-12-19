// Runs only in the temporary native QA profile. The Python harness checks
// the selected files, retained controls and restored hashes at each stage.
;(async () => {
  let stage = 'init'
  const report = async (body) => {
    const response = await fetch('/' + qa.nonce, { method: 'POST', body })
    if (!response.ok) throw Error('fixture check')
  }
  const button = (text) =>
    [...document.querySelectorAll('button')].find(
      (b) => !b.disabled && (b.textContent.trim() === text || b.firstChild?.nodeValue === text),
    )
  const count = (query) => document.querySelectorAll(query).length
  async function wait(name, check) {
    stage = name
    await report('stage-wait-' + name)
    for (let i = 0; i < 200 * qa.waitFactor; i++) {
      const value = check()
      if (value) return value
      await new Promise((resolve) => setTimeout(resolve, 75))
    }
    throw Error('timeout')
  }
  const tools = qa.mode.startsWith('tools')
  const toolCount = qa.mode === 'tools' ? 6 : 5
  const singleEditor = qa.mode === 'tools-cursor' ? 'Cursor' :
    ['tools-changed','tools-unmark','tools-bulk'].includes(qa.mode) ? 'VS Code' : null
  try {
    await wait('intro', () => button('继续') || button('扫描'))
    const fresh = !!button('继续')
    if (fresh) {
      await wait('logo', () => document.querySelector('.logo-img')?.naturalWidth)
      button('继续').click()
      await wait('sources', () => count('.src button[aria-pressed=true]') === (tools ? toolCount : 2))
      button('授权并继续').click()
      ;(await wait('start', () => button('开始使用'))).click()
    }
    // On subsequent launches the home screen can render before sources load.
    if (tools) {
      const chips = () => [...document.querySelectorAll('button.chip')]
      await wait('scope-ready', () => chips().length === toolCount)
      // An existing user must explicitly add the newly discovered tool scopes.
      if (qa.mode === 'tools' && !fresh && count('button.chip[aria-pressed=mixed]') !== 2)
        throw Error('saved scope expanded')
      const want = chip => !singleEditor || chip.textContent.trim() === singleEditor
      for (const chip of chips()) {
        if (chip.getAttribute('aria-pressed') === String(want(chip))) continue
        chip.click()
        await wait('toggle', () => chip.getAttribute('aria-pressed') === String(want(chip)))
      }
      await wait('selected sources', () => count('button.chip[aria-pressed=true]') === (singleEditor ? 1 : toolCount))
    } else {
      await wait('scope-ready', () => count('button.chip[aria-pressed=true]') === 2)
    }
    const click = async text => (await wait(text, () => button(text))).click()
    const rows = () => [...document.querySelectorAll('button.item')]
    const selected = () => rows().filter(r => r.getAttribute('aria-pressed') === 'true')
    const confirm = async paths => {
      const at = performance.now()
      await click('核对清单')
      await wait('confirm', () => button('移入废纸篓'))
      await report('stage-preview-ms-' + Math.round(performance.now()-at))
      const shown = [...document.querySelectorAll('[data-testid=confirm] .item b')].map(r => r.textContent)
      if (shown.length !== paths.length || paths.some(p => !shown.includes(p))) throw Error('plan')
    }
    if (qa.mode === 'resume' || qa.mode === 'build-resume' || qa.mode === 'tools-resume') {
      document.querySelector('button[aria-label=项目]').click()
      const history = await wait('history', () => document.querySelector('[data-testid=projects] summary'))
      history.click()
      await click('恢复')
      await wait('collision', () => document.body.textContent.includes('原路径已被占用'))
      await report('stage-conflict')
      await click('恢复')
      await wait('recovered', () => history.parentElement.textContent.includes('已恢复') && !button('恢复'))
      await report('restored')
      return
    }
    const start = performance.now()
    await click('扫描')
    await wait('results', () => button('全部查看'))
    await report('stage-scan-ms-' + Math.round(performance.now()-start))
    if (!tools) await click('按类型')
    if (qa.mode === 'build' || qa.mode === 'build-changed') {
      await click('全部查看')
      await wait('build list', () => selected().length === 1 && selected()[0].textContent.includes('target'))
      await confirm(qa.targets)
      if (qa.mode === 'build-changed') await report('stage-inject')
      await click('移入废纸篓')
      if (qa.mode === 'build') {
        await wait('moved', () => button('撤销'))
        await report('moved')
      } else {
        await wait('skipped', () => document.querySelector('[data-testid=done]')?.textContent.includes('已跳过') && !button('撤销'))
        await report('skipped')
      }
      return
    }
    if (qa.mode === 'preferences') {
      const find = name => rows().find(r => r.textContent.includes('/'+name+'/Example'))
      const list = async n => {
        await wait('rescan', () => button('全部查看'))
        await click('按类型')
        await click('全部查看')
        await wait('caches', () => rows().length === n && find('A'))
      }
      await list(3)
      if (selected().length !== 3) throw Error('selection')
      find('B').click()
      await wait('exclude-B', () => selected().length === 2)
      await click('排除此类')
      await wait('none', () => !selected().length)
      await report('stage-hold')
      await click('返回概览')
      await click('重新扫描')
      await list(2)
      if (find('B') || selected().length) throw Error('busy')
      find('A').click()
      await confirm([qa.targets[0]])
      await click('返回修改')
      await report('stage-release')
      await click('返回概览')
      await click('重新扫描')
      await list(3)
      if (selected().length !== 1 || selected()[0] !== find('A')) throw Error('revived')
      await confirm([qa.targets[0]])
      await click('移入废纸篓')
      await wait('undo', () => button('撤销'))
      await report('stage-only-A')
      await report('moved-A')
      return
    }
    const automatic = qa.mode === 'auto'
    let paths
    if (tools) {
      const expand = async () => {
        await wait('cache groups', () => count('.cache-open'))
        for (const b of document.querySelectorAll('.cache-open[aria-expanded=false]')) {
          b.click()
          await wait('expanded', () => b.getAttribute('aria-expanded') === 'true')
        }
      }
      const cards = [...document.querySelectorAll('button.card')]
      if (cards.length !== (singleEditor ? 1 : toolCount) ||
          !cards.find(c => c.querySelector('h2')?.textContent === (singleEditor || 'VS Code'))) throw Error('product cards')
      if (qa.mode === 'tools-editors') {
        const notice = () => document.querySelector('[data-testid=editor-notice]')
        for (const name of ['VS Code','Cursor']) {
          if (!notice()?.textContent.includes(name+' 正在运行')) throw Error('missing '+name+' warning')
          const product = [...document.querySelectorAll('button.card')].find(c => c.querySelector('h2')?.textContent === name)
          product.click()
          await wait('editor detail', () => button('返回概览') && notice()?.textContent.includes('完全退出 '+name+' 后重新扫描'))
          await expand()
          if (rows().some(r=>r.textContent.includes('/Application Support/') || r.textContent.includes('/extensions/')))
            throw Error('busy editor still selectable')
          await click('返回概览')
        }
        await report('stage-exit-editors')
        await click('重新扫描')
        await wait('editor rescan', () => button('全部查看') && !notice())
        await click('按类型')
        const cache = await wait('tools after rescan',()=> [...document.querySelectorAll('button.card')].find(c=>c.textContent.includes('工具缓存与日志')))
        cache.click()
        await expand()
        await wait('editor files after rescan',()=>rows().length===16 && !selected().length)
        await report('rescanned')
        return
      }
      if (qa.mode === 'tools-bulk') {
        cards[0].click()
        const web = await wait('web group', () => document.querySelector('.cache-group[data-kind="网页缓存"]'))
        const toggle = web.querySelector('.cache-toggle')
        if (rows().length || toggle.getAttribute('aria-checked') !== 'false') throw Error('unexpected default')
        toggle.click()
        const n = qa.targets.length
        await wait('full group', () => web.textContent.includes(n+'/'+n))
        web.querySelector('.cache-open').click()
        await wait('paged', () => selected().length === 50)
        await click('下一页')
        await wait('second page', () => web.textContent.includes('2 / 41'))
        selected()[0].click()
        await wait('partial selection', () => web.textContent.includes((n-1)+'/'+n))
        toggle.click()
        await wait('all pages', () => web.textContent.includes(n+'/'+n))
        await click('核对清单')
        await wait('large preview', () => button('移入废纸篓'))
        const confirmed = new Set()
        for(let i=1;i<=41;i++){
          await wait('preview '+i, () => document.querySelector('.file-pages')?.textContent.includes(i+' / 41'))
          for(const entry of document.querySelectorAll('[data-testid=confirm] .item b')) confirmed.add(entry.textContent)
          if(i<41) await click('下一页')
        }
        if(confirmed.size !== n || qa.targets.some(p => !confirmed.has(p))) throw Error('incomplete bulk preview')
        await click('返回修改')
        await wait('aborted preview', () => button('核对清单'))
        await report('previewed')
        return
      }
      if (qa.mode === 'tools') {
        const product = cards.find(c => c.querySelector('h2')?.textContent === 'Claude')
        product.click()
        await expand()
        await wait('project plus logs', () => rows().some(r => r.textContent.includes('.dmg')) &&
          rows().some(r => r.textContent.includes('.jsonl')) && rows().some(r => r.textContent.includes('main1.log')) && rows().some(r => r.textContent.includes('Cache.noindex')))
        await click('返回概览')
      }
      if (qa.mode === 'tools-cursor') {
        cards[0].click()
        await expand()
        const obsolete = document.querySelector('.cache-group[data-kind="过期扩展"]')
        if (!obsolete || !obsolete.textContent.includes(qa.targets[0]) || selected().length)
          throw Error('missing Cursor extension or unexpected default')
        obsolete.querySelector('.cache-toggle').click()
        await wait('select Cursor extension', () => selected().length === 1)
        obsolete.querySelector('.cache-toggle').click()
        await wait('deselect Cursor extension', () => selected().length === 0)
        await click('返回概览')
      }
      await click('按类型')
      const card = await wait('categories', () => [...document.querySelectorAll('button.card')].find(r => r.textContent.includes('工具缓存与日志')))
      if (!card || button('核对清单')) throw Error('unexpected default')
      card.click()
      await expand()
      await wait('tool files', () => rows().length === (singleEditor === 'Cursor' ? 4 : singleEditor ? 5 : qa.mode === 'tools' ? 26 : 16))
      if (selected().length) throw Error('preselected tool file')
      if (qa.mode === 'tools') {
        const toggle = document.querySelector('.cache-group[data-kind="网页缓存"] .cache-toggle')
        toggle.click()
        await wait('group select', () => selected().length === 6 && toggle.getAttribute('aria-checked') === 'true')
        selected()[0].click()
        await wait('group mixed', () => selected().length === 5 && toggle.getAttribute('aria-checked') === 'mixed')
        toggle.click()
        await wait('group reset', () => selected().length === 6)
        toggle.click()
        await wait('group clear', () => selected().length === 0)
      }
      for (const path of qa.targets) {
        const n = selected().length
        rows().find(r => r.textContent.includes(path)).click()
        await wait('tool choice', () => selected().length === n + 1)
      }
      await confirm(qa.targets)
      if (singleEditor) {
        await report('stage-inject')
        await click('移入废纸篓')
        await wait('tool skipped', () => document.querySelector('[data-testid=done]')?.textContent.includes('已跳过') && !button('撤销'))
        await report('skipped')
        return
      }
      if (qa.mode === 'tools-move') {
        await click('移入废纸篓')
        await wait('tool moved', () => button('撤销'))
        await report('moved')
        return
      }
    } else if (['daily', 'daily-changed', 'space', 'space-changed', 'shared', 'shared-changed', 'reuse', 'reuse-changed'].includes(qa.mode)) {
      if (qa.mode.startsWith('shared') &&
          [...document.querySelectorAll('details.note p')].filter(p => p.textContent.includes('本次核实 2 个项目')).length !== 1)
        throw Error('unexpected shared references')
      await click('全部查看')
      await wait('automatic files', () => selected().length === qa.targets.length)
      await confirm(qa.targets)
      if (qa.mode.endsWith('-changed')) {
        await report('stage-tamper')
        await click('移入废纸篓')
        await wait('proof changed', () => document.querySelector('[data-testid=done]')?.textContent.includes('已跳过') && !button('撤销'))
        await report('skipped')
        return
      }
    } else if (automatic) {
      // Accept the suggested cache without having to open every category.
      paths = qa.targets.filter(p => p.endsWith('.tsbuildinfo'))
      if (paths.length !== 1 || !document.body.textContent.includes('tsconfig.notes.tsbuildinfo')) throw Error('control')
      await confirm(paths)
    } else {
      await click('全部查看')
      await wait('manual', () => rows().length === qa.targets.length)
      if (selected().length || button('核对清单')) throw Error('preselected DMG')
      for (const row of rows()) {
        const n = selected().length
        row.click()
        await wait('opt-in', () => selected().length === n+1)
      }
      await confirm(qa.targets)
      if (qa.mode === 'partial') {
        await report('stage-change')
      } else {
        await click('返回修改')
        await wait('back', () => rows().length)
        const excluded = () => rows().find(b => b.textContent.includes('lab-0.9.0.dmg'))
        excluded().click()
        await wait('exclude', () => selected().length === 2)
        await click('返回概览')
        await report('stage-cancelled')
        await click('全部查看')
        await wait('remember', () => excluded()?.getAttribute('aria-pressed') === 'false')
        paths = qa.targets.filter(p => !p.endsWith('lab-0.9.0.dmg'))
        await confirm(paths)
      }
    }
    await report('stage-before')
    const moving = performance.now()
    await click('移入废纸篓')
    await wait('undo', () => button('撤销'))
    await report('stage-execute-ms-' + Math.round(performance.now()-moving))
    if (qa.mode === 'partial') {
      const details = document.querySelector('[data-testid=done] details')
      if (!details.open || !details.textContent.includes('已跳过') || count('details .item button') !== 2)
        throw Error('partial result')
    }
    await report('stage-executed')
    await click('撤销')
    if (qa.mode === 'partial') {
      await wait('partial-undo', () => !button('撤销') && count('details .item button') === 0)
      await click('完成')
    }
    await wait('restored', () => button('扫描'))
    await report('recovered')
  } catch {
    await report('failed-' + stage)
  }
})()
