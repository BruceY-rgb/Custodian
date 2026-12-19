// Runs in the isolated Docker QA window. Validate the rendered view directly.
// Only the isolated session may enter file scope. Preview and cancel only. Never confirm cleanup.
;(async () => {
  let stage = 'init'
  const call = request => window.__TAURI_INTERNALS__.invoke('workbench', { request })
  const find = s => document.querySelector(s)
  const button = name => [...document.querySelectorAll('button')].find(b => !b.disabled && b.textContent.trim() === name)
  const check = (name, value) => { stage = name; if (!value) throw Error(name) }
  const pause = ms => new Promise(resolve => setTimeout(resolve, ms))
  async function wait(name, predicate) {
    stage = name
    for (let i = 0; i < 3200; i++) {
      const value = predicate()
      if (value) return value
      await pause(20)
    }
    throw Error(name)
  }
  const send = data => fetch('/' + nonce, { method: 'POST', body: JSON.stringify(data) })
  const timings = []
  const mixedTimings = []
  const retryTimings = []
  const sessionDir = sessionPath.slice(0, sessionPath.lastIndexOf('/'))
  function verifyFixture(section) {
    const rows = [...section.querySelectorAll('.docker-record')]
    check('fixture-count', rows.length === expected.length && !section.querySelector('.docker-preview'))
    for (const [id, type, size, , , parent, mutable] of expected) {
      const matches = rows.filter(row => row.querySelector('b').textContent === id)
      check('fixture-unique', matches.length === 1)
      const row = matches[0]
      check('fixture-type', row.querySelector('small').textContent.includes(type))
      check('fixture-size', row.querySelector('.docker-number').textContent.replace(/\s/g, '') === size)
      check('fixture-mutable', row.dataset.mutable === String(mutable))
      check('fixture-protect', row.dataset.eligible === 'false' && row.querySelector('[data-state=protected]'))
      check('fixture-parent', parent === '-' || row.querySelector('details').textContent.includes(parent))
      check('fixture-children', Number(row.dataset.children) === expected.filter(child => child[5] === id).length)
    }
  }
  const previews = {}
  async function previewOnly(kind, scope) {
    const choices = [...scope.querySelectorAll('.docker-preview')]
    previews[kind] = choices.length
    if (kind.endsWith('volumes')) check('read-only-volumes', !choices.length)
    if (!choices.length) return
    choices[0].click()
    const dialog = await wait('preview-' + kind, () => find('.docker-confirm input')?.closest('dialog'))
    check('not-confirmed', !dialog.querySelector('input').checked && dialog.querySelector('button:last-child').disabled)
    check('target-' + kind, dialog.textContent.includes('无法撤销') && dialog.textContent.includes(
      kind.endsWith('containers') ? '保留镜像、卷' : '本地镜像'))
    const cancel = dialog.querySelector('button:first-child')
    check('only-cancel', cancel.textContent === '取消')
    cancel.click()
    await wait('cancel-preview', () => !find('.docker-confirm') && !find('.docker-outcome'))
  }
  let projectStats
  async function projects() {
    button('按项目复核').click()
    const view = await wait('project-view', () => find('.docker-projects'))
    check('review-only', !view.querySelector('.docker-preview, .docker-confirm') &&
      view.querySelector('[role=status]').textContent.includes('已复核 0 /'))
    const stats = []
    for (const section of view.querySelectorAll('[data-project-group]')) {
      section.querySelector('.docker-toggle').click()
      await wait('project-expand', () => section.querySelector('.docker-rows'))
      const metrics = [...section.querySelectorAll('[data-project-metric]')]
      const counts = metrics.map(v => Number(v.querySelector('small').textContent.split(' · ')[1]))
      check('project-counts', counts.length === 3 && counts.every(Number.isSafeInteger))
      check('project-details', section.querySelectorAll('[data-project-item]').length ===
        Math.min(50, counts.reduce((a, b) => a + b)))
      stats.push([section.dataset.projectGroup, counts, metrics.map(v => v.lastChild.textContent),
        section.querySelectorAll('[data-reference]').length])
    }
    if (!projectStats) {
      projectStats = stats
      check('project-volumes-protected', !view.querySelector('[data-project-item=volumes] .docker-preview'))
      const container = view.querySelector('[data-project-item=containers]')
      if (container) await previewOnly('project-containers', container)
    }
    if (expected) check('project-repeat', JSON.stringify(projectStats) === JSON.stringify(stats))
    const first = view.querySelector('.docker-reviewed')
    if (first) {
      first.click()
      await wait('project-review', () => first.getAttribute('aria-pressed') === 'true' &&
        view.querySelector('[role=status]').textContent.includes('已复核 1 /'))
      const links = view.querySelector('.docker-links')
      if (links) {
        links.querySelector('summary').click()
        check('project-reference', links.open && links.querySelector('[data-reference]'))
      }
    }
    check('project-width', view.scrollWidth <= view.clientWidth + 1)
    button('按资源类型').click()
    await wait('resource-view', () => find('[data-docker-kind=images]'))
  }
  async function sample(name, mixed = false) {
    const scope = mixed ? '["Codex"]' : '[]'
    check('isolated-scope', localStorage.getItem('custodian.simple.sources') === scope)
    const previous = find('.docker-report')
    const start = performance.now()
    const retry = name === '仅重新扫描 Docker'
    button(name).click()
    if (mixed && !retry) await wait('one-scan', () => find('[data-testid=scanning] .agent.docker') &&
      find('[data-testid=scanning] .agent.codex'))
    const next = await wait('report', () => {
      if (find('.err[role=alert]')) throw Error('report')
      const now = find('.docker-report')
      return now !== previous && now
    })
    ;(retry ? retryTimings : mixed ? mixedTimings : timings).push(Math.round(performance.now() - start))
    check('fresh-report', !previous?.isConnected && document.querySelectorAll('.docker-report').length === 1)
    check('no-preview', !find('[data-testid=confirm], .docker-confirm, .docker-outcome'))
    if (!mixed) check('no-clean', !find('.runbtn') && find('[aria-label="空间清理"]').disabled)
    check('no-overflow', next.scrollWidth <= next.clientWidth + 1)
    const totals = {}
    for (const kind of ['images', 'containers', 'volumes', 'cache']) {
      const section = next.querySelector('[data-docker-kind=' + kind + ']')
      const count = Number(section?.querySelector('.docker-count')?.textContent.match(/^(\d+) 项$/)?.[1])
      check('count-' + kind, Number.isSafeInteger(count))
      const sizes = ['total', 'reclaimable', 'safe', 'protected'].map(metric =>
        section.querySelector('.docker-toggle [data-docker-metric=' + metric + ']')?.lastChild.textContent)
      check('units-' + kind, sizes.every(v => /^(?:[0-9,.]+ [kMGT]?B|未提供|未核实)$/.test(v)))
      if (kind !== 'cache' && kind !== 'images' && sizes[2] !== '未核实') {
        check('protected-' + kind, sizes[2] === '0 B' && sizes[3] === (sizes[0] === '未提供' ? '未核实' : sizes[0]))
      }
      section.querySelector('.docker-toggle').click()
      await wait('expand-' + kind, () => section.querySelector('.docker-rows'))
      check('details-' + kind, section.querySelectorAll('.docker-record').length === Math.min(50, count))
      if (expected && kind === 'cache') {
        check('fixture-metrics', count === expected.length && sizes.join('/') === '2.29 MB/2.29 MB/0 B/2.29 MB')
        verifyFixture(section)
      }
      if (kind !== 'cache' && !previous) await previewOnly(kind, section)
      totals[kind] = [count, ...sizes]
    }
    if (mixed) {
      const { scans } = await call({ action: 'workspace' })
      const latest = scans[0]
      check('new-file-scan', scans.length === mixedTimings.length && JSON.stringify(latest.scope) === scope)
      check('synthetic-only', !latest.errors.length && latest.roots.Codex === sessionDir &&
        latest.rows.length === 1 && latest.rows[0].source === 'Codex' && latest.rows[0].path === sessionPath)
    }
    return totals
  }
  try {
    localStorage.setItem('custodian.simple.sources', '[]')
    localStorage.removeItem('custodian.onboarded')
    ;(await wait('intro', () => button('继续'))).click()
    ;(await wait('manual-only', () => button('跳过，稍后选择'))).click()
    check('no-onboard', !find('.agent.docker'))
    ;(await wait('start', () => button('开始使用'))).click()
    await wait('logo-default-off', () => find('[data-testid=docker-scope][aria-pressed=false] img')?.naturalWidth)
    check('only-docker', !button('扫描'))
    const denied = await call({ action: 'scan_docker', scanId: 'test', grant: '' }).then(() => false, () => true)
    check('default-deny', denied)
    button('管理范围').click()
    ;(await wait('manage', () => find('[aria-label="Docker 本地占用"]'))).click()
    await wait('opt-in', () => find('[aria-label="Docker 本地占用"][aria-checked=true]'))
    find('[aria-label="智能扫描"]').click()
    await wait('scan', () => button('扫描'))
    check('no-file-selection', !find('.chip:not([data-testid=docker-scope])[aria-pressed=true]'))
    const totals = await sample('扫描')
    await projects()
    find('[data-docker-kind=' + (expected ? 'cache' : 'images') + '] .docker-toggle').click()
    await wait('reopen', () => find('.docker-rows'))
    const keptKind = expected ? 'cache' : 'images'
    const keep = find('[data-docker-kind=' + keptKind + '] .docker-keep')
    if (keep) {
      keep.click()
      await wait('keep', () => keep.getAttribute('aria-pressed') === 'true')
    }
    for (let i = 0; i < 4; i++) {
      await sample('重新扫描')
      if (keep) {
        await wait('retained', () => find('[data-docker-kind=' + keptKind + '] .docker-keep[aria-pressed=true]'))
      }
    }
    button('完成').click()
    ;(await wait('back', () => find('[data-testid=docker-scope]'))).click()
    await wait('disable', () => find('[data-testid=docker-scope][aria-pressed=false]'))
    const workspace = await call({ action: 'workspace' })
    check('no-workspace', !workspace.scans.length)
    check('report-closed', !find('.docker-report') && !button('扫描'))

    // Select the synthetic session only, never a whole set of real cache subtypes.
    check('isolated-root', workspace.sources.find(s => s.name === 'Codex')?.path === sessionDir)
    button('管理范围').click()
    await wait('manage-mixed', () => find('[aria-label="Docker 本地占用"]'))
    const product = [...document.querySelectorAll('.product-row')].find(row => row.querySelector('.m b').textContent === 'Codex')
    if (product.querySelector('details')) {
      product.querySelector('summary').click()
      const source = [...product.querySelectorAll('label')].find(label => label.title === sessionDir)
      check('session-source', source?.textContent === '项目与会话')
      source.querySelector('input').click()
    } else product.querySelector('button.row').click()
    await wait('session-selected', () => localStorage.getItem('custodian.simple.sources') === '["Codex"]')
    find('[aria-label="Docker 本地占用"]').click()
    await wait('mixed-opt-in', () => find('[aria-label="Docker 本地占用"][aria-checked=true]'))
    find('[aria-label="智能扫描"]').click()
    await wait('mixed-scan', () => button('扫描') && find('[data-testid=docker-scope][aria-pressed=true]'))
    const mixedTotals = [await sample('扫描', true), await sample('重新扫描', true)]
    await projects()
    if (expected) {
      find('[aria-label="守护"]').click()
      await wait('away', () => !find('.docker-report'))
      find('[aria-label="智能扫描"]').click()
      ;(await wait('return', () => button('按项目复核'))).click()
      await wait('retained-progress', () => find('.docker-projects [role=status]')?.textContent.includes('已复核 1 /'))
    }
    const retryTotals = await sample('仅重新扫描 Docker', true)
    if (expected) check('stable-inventory', [retryTotals, ...mixedTotals].every(v => JSON.stringify(v) === JSON.stringify(totals)))
    await projects()
    find('[aria-label="守护"]').click()
    ;(await wait('revoke', () => find('[aria-label="Docker 本地占用"][aria-checked=true]'))).click()
    await wait('revoked', () => find('[aria-label="Docker 本地占用"][aria-checked=false]'))
    find('[aria-label="智能扫描"]').click()
    await wait('mixed-closed', () => find('[data-testid=docker-scope][aria-pressed=false]'))
    check('no-stale-report', !find('.docker-report'))
    check('no-receipts', !(await call({ action: 'project_receipts' })).length)
    await send({ ok: true, totals, timings, mixedTotals, mixedTimings, retryTimings, projectStats, previews, fixture: !!expected })
  } catch {
    await send({ ok: false, stage, timings, mixedTimings, retryTimings })
  }
})()
