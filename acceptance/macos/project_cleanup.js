// Native regression suite for capabilities outside the workbench's default flow.
// Only the Python harness supplies targets and changes the fixture at checkpoints.
// simple_cleanup.js independently exercises the actual workbench controls.
;(async () => {
  let step = 'boot'
  const scope = ['Codex', 'Claude Code']
  const ipc = window.__TAURI_INTERNALS__
  const command = (action, args = {}) =>
    ipc.invoke('workbench', { request: { action, ...args } })
  const check = (ok, reason) => {
    if (!ok) throw Error(reason)
  }
  const report = async (body) => {
    const response = await fetch('/' + qa.nonce, { method: 'POST', body })
    check(response.ok, 'checkpoint rejected')
  }
  const rejected = async (request, reason) => {
    try {
      await request
    } catch (error) {
      if (String(error).includes(reason)) return
      throw error
    }
    throw Error('expected rejection ' + reason)
  }
  const scan = (recommendations) =>
    command('scan_workspace', {
      scope,
      recommendations,
      scanId: crypto.randomUUID(),
    })

  const path = (row) => (row.root ?? qa.root) + '/' + row.path
  function exact(actual, expected) {
    check(
      actual.length === expected.length &&
        new Set(actual).size === actual.length &&
        expected.every((value) => actual.includes(value)),
      'unexpected selection',
    )
  }
  async function preview(inventory, rows) {
    step = 'preview'
    check(
      rows.length &&
        rows.every((row) => row.selectable && qa.targets.includes(path(row))),
      'unsafe selection',
    )
    const ids = rows.map((row) => row.id)
    const plan = await command('preview_project', {
      inventoryId: inventory.id,
      ids,
    })
    exact(plan.items.map(path), rows.map(path))
    exact(
      plan.items.map((row) => row.id),
      ids,
    )
    check(
      plan.bytes > 0 &&
        plan.bytes === rows.reduce((sum, row) => sum + row.bytes, 0),
      'preview size',
    )
    return plan
  }
  async function move(plan) {
    step = 'move'
    const { receipts } = await command('execute_project', {
      previewId: plan.id,
    })
    exact(
      receipts.map((row) => row.path),
      plan.items.map(path),
    )
    check(
      receipts.every((row) => row.canRestore && row.status === '已移入废纸篓'),
      'move receipts',
    )
    return receipts
  }
  async function restore(row) {
    step = 'restore'
    const result = await command('restore_project', { receiptId: row.id })
    check(
      result.path === row.path &&
        result.status === '已恢复' &&
        !result.canRestore,
      'restore receipt',
    )
  }

  async function recommendations() {
    step = 'recommendations'
    const workspace = await scan(true)
    const plan = workspace.recommendations
    check(
      plan && plan.projects === 2,
      workspace.recommendationError || 'project count',
    )
    exact(plan.items.map(path), qa.targets)
    for (const item of plan.items) {
      const cache = item.kind === '编译缓存'
      check(
        item.selectable &&
          item.suggested === cache &&
          cache === item.path.endsWith('.tsbuildinfo'),
        'unsafe defaults',
      )
    }
    let identity
    if (qa.ports.length) {
      step = 'retained'
      const evidence = JSON.stringify([plan.retained, plan.observed])
      for (const name of [
        'dist',
        'node_modules',
        'tsconfig.notes.tsbuildinfo',
        'tsconfig.tsbuildinfo',
        'worktree-placeholder',
        '存在变基记录',
      ])
        check(evidence.includes(name), 'missing ' + name)
      const listener = plan.observed.find((item) =>
        item.ports?.includes(qa.ports[0]),
      )
      check(
        listener?.root === qa.root &&
          !plan.observed.some((item) => item.ports?.includes(qa.ports[1])),
        'listener scope',
      )
      const sample = workspace.scans[0].processSample.processes.find(
        (p) => p.pid === listener.pid,
      )
      check(
        Number.isSafeInteger(sample.startedMicros) && sample.startedMicros > 0,
        'process identity',
      )
      identity = sample.pid + '/' + sample.startedMicros
    }
    return { plan, identity }
  }

  async function review() {
    const { plan, identity } = await recommendations()
    if (['changed', 'cache-changed'].includes(qa.mode)) {
      await report('stage-change')
      await rejected(preview(plan, plan.items), '文件属性已变化')
      await recommendations()
      return report('invalidated')
    }
    const selected = ['category', 'recheck'].includes(qa.mode)
      ? plan.items.filter((row) => row.suggested)
      : plan.items
    let batch = await preview(plan, selected)
    if (['exclude', 'recheck'].includes(qa.mode)) {
      await command('cancel_project_preview', { previewId: batch.id })
      if (qa.mode === 'recheck') {
        check(
          (await recommendations()).identity === identity,
          'unstable listener',
        )
        await report('stage-replace')
        check(
          (await recommendations()).identity !== identity,
          'missed replacement',
        )
        return report('rechecked')
      }
      await report('stage-cancelled')
      const included = selected.filter(
        (row) => !row.path.endsWith('/lab-0.9.0.dmg'),
      )
      check(included.length === selected.length - 1, 'excluded count')
      batch = await preview(plan, included)
    }
    await report('stage-before')
    const receipts = await move(batch)
    await report('stage-executed')
    for (const row of receipts) await restore(row)
    await report('recovered')
  }

  async function manual() {
    step = 'inventory'
    const { rows } = (await scan(false)).scans[0]
    check(
      rows.length === 4 && rows.every((row) => row.projectPath === qa.root),
      'session scope',
    )
    const inventory = await command('project_inventory', {
      root: qa.root,
      scanId: crypto.randomUUID(),
    })
    check(inventory.root === qa.root, 'inventory root')
    const packages = inventory.items.filter((row) => row.kind === '发布包')
    check(
      packages.length === 2 &&
        packages.every((row) => row.path.endsWith('.dmg')),
      'release scope',
    )
    const selected = packages.filter((row) => row.selectable)
    exact(selected.map(path), qa.targets)
    await move(await preview(inventory, selected))
    await report('moved')
  }

  async function resume() {
    step = 'receipts'
    const rows = (await command('project_receipts')).filter(
      (row) => row.canRestore,
    )
    exact(
      rows.map((row) => row.path),
      qa.targets,
    )
    if (qa.mode === 'conflict') {
      await rejected(
        command('restore_project', { receiptId: rows[0].id }),
        '占用',
      )
      return report('blocked')
    }
    await restore(rows[0])
    await report('restored')
  }

  async function cancel() {
    // Wait for real scan progress. The separate project inventory has no event.
    step = 'scan-stop'
    const scanId = crypto.randomUUID()
    let started
    const handler = ipc.transformCallback(({ payload }) => {
      if (
        payload.scanId === scanId &&
        payload.stage === 'projects' &&
        started === undefined
      ) {
        started = performance.now()
        command('cancel_inventory', { scanId })
      }
    })
    await ipc.invoke('plugin:event|listen', {
      event: 'scan-progress',
      target: { kind: 'Any' },
      handler,
    })
    const job = command('scan_workspace', {
      scope,
      scanId,
      recommendations: true,
    })
    await rejected(
      job.then((workspace) => {
        if (workspace.recommendationError)
          throw Error(workspace.recommendationError)
      }),
      '已取消扫描',
    )
    check(started !== undefined, 'missing progress')
    await report(
      'stage-scan-stop-ms-' + Math.round(performance.now() - started),
    )

    step = 'cancel'
    const id = crypto.randomUUID()
    const pending = command('project_inventory', { root: qa.root, scanId: id })
    const at = performance.now()
    const timer = setInterval(
      () => command('cancel_inventory', { scanId: id }),
      10,
    )
    try {
      await rejected(pending, '已取消扫描')
    } finally {
      clearInterval(timer)
    }
    await report('stage-cancel-ms-' + Math.round(performance.now() - at))
    await report('cancelled')
  }

  async function watch() {
    step = qa.mode
    if (qa.mode === 'revoke') {
      const { projects } = (await command('snapshot')).watches
      check(
        projects.length === 1 &&
          projects[0].root === qa.root &&
          projects[0].changed,
        'watch evidence',
      )
      const result = await command('revoke_watch', { watchId: projects[0].id })
      check(!result.projects.length, 'watch still registered')
      return report('revoked')
    }
    const list = await command('watch_project', { root: qa.root })
    check(
      list.projects.length === 1 && list.projects[0].root === qa.root,
      'watch registration',
    )
    for (const paused of [true, false])
      check(
        (await command('pause_watches', { paused })).paused === paused,
        'pause status',
      )
    check(
      (await command('set_background', { enabled: true })).background,
      'background disabled',
    )
    await report('closing')
    await command('close_window')
  }

  async function service() {
    step = 'service'
    await command('scan_workspace', {
      scope: ['隔离样例'],
      scanId: crypto.randomUUID(),
    })
    const fixture = await command('start_services')
    const services = fixture.resources.filter((row) => row.kind === 'service')
    exact(
      services.map((row) => row.id),
      ['target', 'control'],
    )
    check(
      services.every(
        (row) => row.present && row.selectable === (row.id === 'target'),
      ),
      'service selection',
    )
    const plan = await command('preview', { ids: ['target'] })
    const [row] = plan.items
    check(
      plan.items.length === 1 &&
        row.id === 'target' &&
        row.action === 'stop' &&
        row.path.includes('/runs/' + qa.run + '/fixtures/'),
      'service preview',
    )
    await report('stage-stopping')
    const result = await command('execute', { previewId: plan.id })
    check(
      result.receipts.some(
        (r) =>
          r.previewId === plan.id &&
          r.resourceId === 'target' &&
          r.status === 'stopped',
      ),
      'stop receipt',
    )
    await report('stopped')
  }

  try {
    if (qa.mode === 'move') await manual()
    else if (['conflict', 'restore'].includes(qa.mode)) await resume()
    else if (qa.mode === 'cancel') await cancel()
    else if (['watch', 'revoke'].includes(qa.mode)) await watch()
    else if (qa.mode === 'service') await service()
    else if (
      [
        'recommend',
        'exclude',
        'mixed',
        'category',
        'changed',
        'cache-changed',
        'recheck',
      ].includes(qa.mode)
    )
      await review()
    else throw Error('unknown mode')
  } catch (error) {
    await report(
      'failed-' +
        step +
        '-' +
        String(error).replaceAll(qa.root, '[fixture]').slice(0, 65),
    )
  }
})()
