// Loaded only by the isolated macOS acceptance runner.
(async () => {
  const $ = (selector, root = document) => root.querySelector(selector)
  const text = (element) => element?.textContent.trim() ?? ''
  function check(ok, reason) {
    if (!ok) throw Error(reason)
  }
  async function wait(predicate, reason) {
    const deadline = Date.now() + 60000
    while (Date.now() < deadline) {
      const value = predicate()
      if (value) return value
      await new Promise(resolve => setTimeout(resolve, 100))
    }
    throw Error(reason + ' · ' + (text($('.detail-error, .alert, [role=alert]')) || text($('.sheetfoot'))))
  }
  const enabled = (button) => button && !button.disabled && button
  const button = (root, value) => [...root.querySelectorAll('button')].find(b => text(b) === value)
  const report = message => fetch('/result', {method: 'POST', body: message})
  const dialog = () => $('dialog[open]')
  async function ready() {
    await wait(() => enabled(button(document, '重新只读扫描')), 'workspace still scanning')
  }
  async function sessions() {
    await ready()
    $('aside [aria-label="会话清单"]').click()
    await wait(() => $('.session.gridrow'), 'missing sessions')
  }
  async function inspectRow(row) {
    row.click()
    await wait(() => dialog() && $('.sheetfoot .blackbtn', dialog()), 'missing drawer footer')
    check($('.sheetfoot .blackbtn', dialog()).disabled, 'resources should start unselected')
    const footer = $('.sheetfoot',dialog()).getBoundingClientRect()
    const pane = $('.panel',dialog()).getBoundingClientRect()
    check(Math.abs(footer.bottom - pane.bottom) < 4 && footer.height > 25, 'footer outside panel')
  }
  async function fixtureRow() {
    await sessions()
    const row = [...document.querySelectorAll('.session.gridrow')].find(e => text(e).includes('来源 A'))
    check(row, 'fixture A missing')
    await inspectRow(row)
    const checkbox = await wait(()=>$('.detail-resource input:not(:disabled)',dialog()),'cache checkbox missing')
    checkbox.click()
    await preview()
    check(text($('.detail-receipt',dialog())).includes('/runs/'+fixture.run+'/fixtures/'), 'refusing to operate outside the new run')
    check(text(dialog()).includes('保留'), 'missing retained items')
  }
  async function historyRow() {
    await sessions()
    const rows = [...document.querySelectorAll('.session.gridrow')].filter(r => text(r).includes('Codex'))
    let found = false
    for (const row of rows) {
      await inspectRow(row)
      if (text(dialog()).includes(fixture.root+'/sessions/') && text(dialog()).includes(fixture.thread+'.jsonl')) {
        found = true
        break
      }
      $('[aria-label="关闭详情"]',dialog()).click()
    }
    check(found, 'isolated history missing')
    const history = await wait(()=>$('.detail-resource input:not(:disabled)',dialog()), 'native history not selectable: '+text($('.detail-resource:last-of-type')))
    history.click()
    await preview()
    check(text($('.detail-receipt',dialog())).includes(fixture.thread+'.jsonl'), 'preview identity mismatch')
  }
  async function preview() {
    const next = await wait(()=>enabled($('.sheetfoot .blackbtn',dialog())), 'preview disabled')
    next.click()
    await wait(()=>$('.previewtitle',dialog()) && enabled($('.sheetfoot .blackbtn',dialog())), 'preview not ready')
  }
  async function changeMode(name, index) {
    const control = dialog().querySelectorAll('input[name="'+name+'"]')[index]
    check(control && !control.disabled, 'missing '+name)
    control.click()
    await wait(()=>control.checked && enabled($('.sheetfoot .blackbtn',dialog())), 'method review not ready')
  }
  async function execute(label) {
    const confirm = $('.sheetfoot .blackbtn',dialog())
    check(enabled(confirm), 'unavailable confirmation')
    if (label) check(text(confirm).includes(label), 'confirmation does not identify action')
    confirm.click()
    await wait(()=>!dialog() && $('.receipt-journal'), 'expected receipt report')
    await ready()
  }
  async function receiptAction(label) {
    ;(await wait(()=>enabled(button($('.receipt-journal'),label)), 'missing '+label)).click()
  }
  const badge = label => [...document.querySelectorAll('.receipt-journal .receipt .badge')].some(b=>text(b)===label)
  try {
    const codex = await wait(()=>$('[aria-label="监控 Codex"]'), 'missing isolated Codex source')
    if (!codex.checked) codex.click()
    const sample = $('[aria-label="监控 隔离样例"]')
    if (!sample.checked) sample.click()
    button(document,'开始只读扫描').click()
    await fixtureRow()
    check($('input[name=file-method]',dialog()).checked, 'trash should be the initial method')
    await execute()
    await receiptAction('恢复到原路径')
    await wait(()=>badge('已恢复'), 'recovery failed')
    await fixtureRow()
    await changeMode('file-method',1)
    await execute('永久删除')
    await wait(()=>badge('文件已永久删除'), 'purge receipt missing')
    await historyRow()
    check($('input[name=history-method]',dialog()).checked, 'archive should be the initial method')
    await execute('归档')
    await receiptAction('取消归档并复核')
    await wait(()=>badge('已取消归档'), 'unarchive failed')
    await historyRow()
    await changeMode('history-method',1)
    await execute('永久删除')
    await wait(()=>badge('已删除本地会话历史'), 'history deletion receipt missing')
    await report('PASS')
  } catch (error) {
    await report('FAIL '+String(error)+' · '+text($('.detail-error, .alert, [role=alert]')))
  }
})()
