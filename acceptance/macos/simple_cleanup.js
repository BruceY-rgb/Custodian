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
  try {
    await wait('intro', () => button('继续') || button('扫描'))
    if (button('继续')) {
      await wait('logo', () => document.querySelector('.logo-img')?.naturalWidth)
      button('继续').click()
      await wait('sources', () => count('.src button[aria-pressed=true]') === 2)
      button('授权并继续').click()
      ;(await wait('start', () => button('开始使用'))).click()
    }
    // On subsequent launches the home screen can render before sources load.
    await wait('scope-ready', () => count('button.ag.live') === 2)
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
    if (qa.mode === 'resume' || qa.mode === 'build-resume') {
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
    if (['daily', 'daily-changed', 'space', 'space-changed', 'shared', 'shared-changed', 'reuse', 'reuse-changed'].includes(qa.mode)) {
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
