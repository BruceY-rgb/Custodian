;(async () => {
  const $ = (q) => document.querySelector(q)
  const test = (id) => $('[data-testid="project-' + id + '"]')
  let step = 'boot'
  const report = (body) => fetch('/' + qa.nonce, { method: 'POST', body })
  async function wait(name, fn) {
    step = name
    if (['watch', 'revoke', 'service', 'cancel', 'recheck'].includes(qa.mode))
      await report('stage-' + name)
    for (let i = 0; i < (name === 'service-result' ? 750 : 250); i++) {
      const value = fn()
      if (value) return value
      if (qa.mode === 'recheck' && i === 35) {
        const labels = [
          '已跳过',
          '存在变基记录',
          '缺少可对比的采样',
          '两次扫描都观察到同一进程',
          '两次扫描观察到的进程不同',
          '正在扫描',
        ]
        const text = document.body.textContent
        await report(
          'stage-indicators-' +
            labels.map((x) => Number(text.includes(x))).join(''),
        )
      }
      await new Promise((r) => setTimeout(r, 60))
    }
    throw Error()
  }
  // Measure a static copy at the minimum supported viewport. No second
  // application, IPC connection or scan is started inside this frame.
  async function checkCompact(action, selector) {
    if (qa.mode !== 'recommend') return
    const frame = document.createElement('iframe')
    frame.width = '650'
    frame.height = '540'
    frame.style.cssText =
      'position:fixed;left:0;top:0;border:none;opacity:0;pointer-events:none'
    document.body.append(frame)
    try {
      const doc = frame.contentDocument
      doc.open()
      doc.write(
        '<!doctype html><html lang="zh-CN"><head></head><body></body></html>',
      )
      doc.close()
      const css = $('link[rel="stylesheet"]').cloneNode()
      css.href = $('link[rel="stylesheet"]').href
      doc.head.append(css)
      doc.body.append($('#root').cloneNode(true))
      await wait(
        'compact-css-' + action,
        () =>
          css.sheet &&
          doc.defaultView.getComputedStyle(doc.querySelector(selector))
            .borderRadius !== '0px',
      )
      step = 'compact-' + action
      const rect = doc.querySelector(selector).getBoundingClientRect()
      if (doc.documentElement.scrollWidth > 650) {
        const first = [...doc.querySelectorAll('#root *')].find(
          (el) => el.getBoundingClientRect().right > 650,
        )
        await report(
          'stage-overflow-' + first?.tagName + '-' + first?.classList[0],
        )
      }
      await report(
        'stage-compact-' +
          action +
          '-' +
          [
            rect.left,
            rect.top,
            rect.right,
            rect.bottom,
            doc.documentElement.scrollWidth,
            doc.defaultView.innerWidth,
            doc.defaultView.innerHeight,
          ]
            .map(Math.ceil)
            .join('-'),
      )
      if (
        !rect.width ||
        !rect.height ||
        rect.left < 0 ||
        rect.top < 0 ||
        rect.right > 650 ||
        rect.bottom > 540 ||
        doc.documentElement.scrollWidth > 650
      )
        throw Error()
    } finally {
      frame.remove()
    }
  }
  async function recommendations() {
    const controls = (name) => [
      ...document.querySelectorAll('[data-testid="recommend-' + name + '"]'),
    ]
    const ready = (name) => controls(name).find((el) => !el.disabled)
    const checkFiles = async (stage) => {
      if (!(await report('stage-' + stage)).ok) throw Error()
    }
    const exclude = qa.mode === 'exclude'
    const category = qa.mode === 'category'
    const mixed = ['mixed', 'category', 'cache-changed', 'recheck'].includes(
      qa.mode,
    )
    let clicks = 0
    const click = (node) => {
      clicks++
      node.click()
    }
    await checkCompact('scan', '.welcome-form .blackbtn')
    const start = performance.now()
    $('.welcome-form .blackbtn').click()
    await wait('recommendations', () => ready('review'))
    const scanned = performance.now()
    await checkCompact('review', '[data-testid="recommend-review"]')
    await wait('source-icons', () => {
      const icons = [...document.querySelectorAll('#agent-list img')]
      return icons.length === 2 && icons.every((icon) => icon.naturalWidth > 0)
    })
    if (mixed) {
      await wait('retained', () => {
        const text = ready('retained')?.textContent || ''
        return (
          [
            'dist',
            'node_modules',
            'tsconfig.notes.tsbuildinfo',
            'tsconfig.tsbuildinfo',
            'worktree-placeholder',
            '存在变基记录',
            '端口 ' + qa.ports[0],
          ].every((name) => text.includes(name)) &&
          !text.includes('端口 ' + qa.ports[1])
        )
      })
    }
    if (qa.mode === 'recheck') {
      const option = (name) =>
        controls('choice').find((box) =>
          box.closest('label')?.textContent.includes(name),
        )
      const readyOnlyCache = () =>
        ready('review') &&
        option('旧安装包')?.checked === false &&
        option('编译缓存')?.checked
      click(option('旧安装包'))
      await wait('only-cache', readyOnlyCache)
      click(option('编译缓存'))
      await wait(
        'all-skipped',
        () =>
          !ready('review') &&
          $('.rec-summary').textContent.includes('已全部跳过'),
      )
      click(option('编译缓存'))
      await wait('reselect', readyOnlyCache)
      click(ready('review'))
      await wait(
        'one-choice',
        () =>
          ready('execute') &&
          controls('include').filter((box) => box.checked).length === 1,
      )
      click(ready('cancel'))
      await wait('back-to-summary', () => !$('.rec-dialog') && readyOnlyCache())
      const rescan = () => click($('.listfoot button'))
      rescan()
      await wait(
        'stable',
        () =>
          readyOnlyCache() &&
          ready('retained')?.textContent.includes('两次扫描都观察到同一进程'),
      )
      await checkFiles('replace')
      rescan()
      await wait(
        'replacement',
        () =>
          readyOnlyCache() &&
          ready('retained')?.textContent.includes('两次扫描观察到的进程不同'),
      )
      if (ready('execute') || ready('result')) throw Error()
      await report('rechecked')
      return
    }
    if (qa.mode === 'changed' || qa.mode === 'cache-changed') {
      await checkFiles('change')
      click(ready('review'))
      await wait('changed', () =>
        $('.rec-dialog .pc-alert')?.textContent.includes('文件属性已变化'),
      )
      if (ready('execute')) throw Error()
      click(ready('refresh'))
      await wait('refreshed', () => !$('.rec-dialog') && ready('review'))
      if (ready('execute') || ready('result')) throw Error()
      await report('invalidated')
      return
    }
    async function review() {
      click(ready('review'))
      await wait('review', () => ready('execute') && $('.pc-preview'))
      const modal = $('.pc-preview').textContent
      const boxes = controls('include')
      if (
        boxes.length !== qa.targets.length ||
        boxes.some((box) => !box.checked || box.disabled) ||
        qa.targets.some((path) => !modal.includes(path))
      )
        throw Error()
      return boxes
    }
    if (exclude) {
      await review()
      click(ready('cancel'))
      await wait('cancelled', () => !$('.pc-preview') && ready('review'))
      await checkFiles('cancelled')
    }
    const at = performance.now()
    const boxes = await review()
    const reviewed = performance.now()
    if (mixed) {
      const groups = controls('category')
      const byName = (name) =>
        groups.find((box) => box.closest('label')?.textContent.includes(name))
      if (
        groups.length !== 2 ||
        groups.some((box) => !box.checked || box.disabled) ||
        !byName('旧安装包') ||
        !byName('编译缓存')
      )
        throw Error()
      if (category) {
        click(byName('旧安装包'))
        await wait('exclude-category', () => {
          const selected = controls('include').filter((box) => box.checked)
          return (
            selected.length === 1 &&
            selected[0]
              .closest('label')
              ?.textContent.includes('tsconfig.tsbuildinfo') &&
            ready('execute')
          )
        })
      }
    }
    if (exclude) {
      const skip = boxes.find((box) =>
        box.closest('label')?.textContent.includes('lab-0.9.0.dmg'),
      )
      click(skip)
      await wait(
        'exclude',
        () =>
          controls('include').filter((box) => box.checked).length === 2 &&
          ready('execute'),
      )
    }
    await checkFiles('before')
    const confirmed = performance.now()
    click(ready('execute'))
    const count = category ? 1 : qa.targets.length - Number(exclude)
    await wait(
      'result',
      () => ready('result') && controls('restore').length === count,
    )
    const finished = performance.now()
    await checkFiles('executed')
    if (category && !ready('outcome')?.textContent.includes('按选择保留 3 项'))
      throw Error()
    if (qa.mode === 'mixed') {
      ;(await wait('restore-all', () => ready('restore-all'))).click()
      await wait('all-restored', () => controls('restore').length === 0)
    } else {
      for (let n = count; n > 0; n--) {
        ;(await wait('restore', () => ready('restore'))).click()
        await wait('restored', () => controls('restore').length === n - 1)
      }
    }
    if (clicks !== (exclude ? 5 : category ? 3 : 2)) throw Error()
    await report(
      'stage-' +
        qa.mode +
        '-clicks-after-scan-' +
        clicks +
        '-scan-ms-' +
        Math.round(scanned - start) +
        '-preview-ms-' +
        Math.round(reviewed - at) +
        '-execute-ms-' +
        Math.round(finished - confirmed),
    )
    await report('recovered')
  }
  try {
    const project = () => $('aside [aria-label="项目清理"]')
    if (qa.mode === 'cancel') {
      // The main scan reports native progress and stops without an error.
      ;(await wait('care-start', () => $('[data-testid="care-start"] .care-go'))).click()
      const halt = await wait(
        'scan-progress',
        () =>
          $('.care-steps')?.textContent.includes('已检查') &&
          $('[data-testid="scan-stop"]:not(:disabled)'),
      )
      const began = performance.now()
      halt.click()
      await wait('scan-stopped', () =>
        $('.care-notice')?.textContent.includes('已停止扫描'),
      )
      if ($('.workspace-error') || $('[data-testid="recommend-review"]'))
        throw Error()
      await report(
        'stage-scan-stop-ms-' + Math.round(performance.now() - began),
      )
      ;(
        await wait('sessions', () => $('aside [aria-label="会话清单"]'))
      ).click()
      ;(await wait('open', () => $('.grouphead .softbtn'))).click()
      await wait('root', () => test('root')?.value === qa.root)
      test('scan').click()
      const stop = await wait('cancel', () =>
        [...document.querySelectorAll('button')].find(
          (b) => b.textContent.trim() === '取消扫描',
        ),
      )
      const at = performance.now()
      stop.click()
      await wait(
        'cancelled',
        () =>
          $('.pc-alert')?.textContent.includes('已取消扫描') && !test('select'),
      )
      await report('stage-cancel-ms-' + Math.round(performance.now() - at))
      await report('cancelled')
    } else if (qa.mode === 'service') {
      const button = (text) =>
        [...document.querySelectorAll('button')].find(
          (b) => b.textContent.trim() === text && !b.disabled,
        )
      ;(await wait('scope', () => button('监控范围'))).click()
      await wait('sample', () => $('[aria-label="监控 隔离样例"]'))
      for (const box of document.querySelectorAll('.source-option input')) {
        if (box.checked !== box.getAttribute('aria-label').includes('隔离样例'))
          box.click()
      }
      button('开始扫描').click()
      ;(await wait('prefs', () => $('aside [aria-label="监控设置"]'))).click()
      ;(await wait('service-panel', () => button('打开运行服务'))).click()
      ;(await wait('start', () => button('启动隔离目标与对照服务'))).click()
      const input = await wait('service-target', () =>
        $('.resourceRow input:not(:disabled)'),
      )
      if (
        input.checked ||
        !input.closest('label').textContent.includes('目标服务') ||
        !$('.resourceRow input:disabled')
      )
        throw Error()
      input.click()
      ;(await wait('service-preview', () => button('预览停止'))).click()
      const confirm = await wait('service-confirm', () => button('确认执行'))
      if (
        !$('.previewItem').textContent.includes(
          '/runs/' + qa.run + '/fixtures/',
        ) ||
        !$('.native-ops').textContent.includes('对照服务')
      )
        throw Error()
      await report('stage-stopping')
      confirm.click()
      await wait(
        'service-result',
        () => $('.receipt .badge')?.textContent === '原进程已退出',
      )
      await report('stopped')
    } else if (['watch', 'revoke'].includes(qa.mode)) {
      const button = (text) =>
        [...document.querySelectorAll('button')].find(
          (b) => b.textContent.trim() === text && !b.disabled,
        )
      ;(
        await wait('settings', () => $('aside [aria-label="监控设置"]'))
      ).click()
      const field = await wait('watch', () => $('.watch-panel input'))
      if (qa.mode === 'revoke') {
        await wait('report', () =>
          $('.watch-panel').textContent.includes('登记后有变化'),
        )
        button('撤销监控').click()
        await wait(
          'revoked',
          () => !$('.watch-panel code') && !button('撤销监控'),
        )
        await report('revoked')
        return
      }
      Object.getOwnPropertyDescriptor(
        HTMLInputElement.prototype,
        'value',
      ).set.call(field, qa.root)
      field.dispatchEvent(new Event('input', { bubbles: true }))
      ;(await wait('register', () => button('添加监控'))).click()
      ;(await wait('pause', () => button('暂停监控'))).click()
      ;(await wait('resume', () => button('恢复监控'))).click()
      await wait('active', () => button('暂停监控'))
      const toggle = await wait('background', () =>
        $('[aria-label="关窗后继续运行"]:not(:disabled)'),
      )
      if (toggle.getAttribute('aria-checked') !== 'true') toggle.click()
      const close = await wait('close', () => button('关闭窗口，保留后台'))
      await report('closing')
      close.click()
    } else if (
      [
        'move',
        'recommend',
        'exclude',
        'changed',
        'mixed',
        'category',
        'cache-changed',
        'recheck',
      ].includes(qa.mode)
    ) {
      await wait('welcome', () => $('.welcome-form'))
      for (const box of document.querySelectorAll('.source-option input')) {
        if (box.checked === box.getAttribute('aria-label').includes('隔离样例'))
          box.click()
      }
      if (qa.mode !== 'move') {
        await wait(
          'auto',
          () => $('[data-testid="scan-recommendations"]')?.checked,
        )
        return await recommendations()
      }
      $('.welcome-form .blackbtn').click()
      await wait('sessions', () => project())
      $('aside [aria-label="会话清单"]').click()
      await wait(
        'four',
        () => document.querySelectorAll('.session.gridrow').length === 4,
      )
      const open = await wait('group', () => $('.grouphead .softbtn'))
      open.click()
      await wait('scope', () => test('root')?.value === qa.root)
      test('scan').click()
      const kind = await wait('kind', () => $('[aria-label="资源类型"]'))
      kind.value = '发布包'
      kind.dispatchEvent(new Event('change', { bubbles: true }))
      await wait(
        'filtered',
        () =>
          kind.value === '发布包' &&
          document.querySelectorAll('.pc-row').length === 2 &&
          [...document.querySelectorAll('.pc-row')].every((r) =>
            r.textContent.includes('.dmg'),
          ),
      )
      const box = await wait(
        'select',
        () => test('select') && !test('select').disabled && test('select'),
      )
      if (
        box.checked ||
        !box.closest('label').textContent.includes('lab-1.0.0.dmg')
      )
        throw Error()
      box.click()
      test('preview').click()
      await wait(
        'preview',
        () => test('execute') && $('.pc-preview').textContent.includes(qa.root),
      )
      test('execute').click()
      await wait('trash', () => test('restore'))
      await report('moved')
    } else {
      ;(await wait('reopen', project)).click()
      const restore = await wait('receipt', () => test('restore'))
      if (
        !restore
          .closest('.pc-receipt')
          .textContent.includes(qa.root + '/release/lab-1.0.0.dmg')
      )
        throw Error()
      restore.click()
      if (qa.mode === 'conflict') {
        await wait('conflict', () =>
          $('.pc-alert')?.textContent.includes('占用'),
        )
        await report('blocked')
      } else {
        await wait(
          'restore',
          () =>
            $('#pc-result')?.textContent.includes('已恢复') && !test('restore'),
        )
        await report('restored')
      }
    }
  } catch {
    const issue =
      $('.pc-alert,.pc-result .pc-receipt p,.native-ops .alert,.receipt .badge')
        ?.textContent || 'no result'
    await report(
      'failed-' +
        step +
        ' ' +
        issue.replaceAll(qa.root, '[fixture]').slice(0, 65),
    )
  }
})()
