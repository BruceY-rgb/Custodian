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
      (b) => !b.disabled && b.textContent.trim() === text,
    )
  const count = (query) => document.querySelectorAll(query).length
  async function wait(name, check) {
    stage = name
    await report('stage-wait-' + name)
    for (let i = 0; i < 200; i++) {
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
    ;(await wait('scan', () => button('扫描'))).click()
    ;(await wait('review', () => button('全部查看'))).click()
    await wait('items', () => count('button.item[aria-pressed=true]') === qa.targets.length)
    if (qa.mode === 'exclude') {
      const excluded = () => [...document.querySelectorAll('button.item')].find(
        (b) => b.textContent.includes('lab-0.9.0.dmg'),
      )
      const kept = () => excluded()?.getAttribute('aria-pressed') === 'false'
      excluded().click()
      await wait('exclude', kept)
      button('返回概览').click()
      await wait('back', () => button('全部查看'))
      await report('stage-cancelled')
      button('全部查看').click()
      await wait('remember', kept)
    }
    await report('stage-before')
    ;(await wait('trash', () => button('移入废纸篓'))).click()
    await wait('undo', () => button('撤销'))
    await report('stage-executed')
    button('撤销').click()
    await wait('restored', () => button('扫描'))
    await report('recovered')
  } catch {
    await report('failed-' + stage)
  }
})()
