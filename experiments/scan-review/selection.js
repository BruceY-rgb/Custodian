// One review per fixed source scope. A preference is never an execution ticket.
function createReview() {
  const key = r => JSON.stringify([r.project, r.kind, r.path, r.fingerprint, r.decision, r.size])
  const verified = r => [r.project, r.kind, r.path, r.fingerprint, r.id]
    .every(x => typeof x === 'string' && x.length > 0)
  const eligible = r => verified(r) && r.ready === true &&
    (r.decision === '建议' || r.decision === '需确认')
  let rows = [], keep, pending
  const selected = () => rows.filter(r => keep.has(key(r)))
  function unique(list) {
    const location = r => JSON.stringify([r.project, r.path])
    return [location, r => r.id].every(f => new Set(list.map(f)).size === list.length)
  }
  return {
    scan(next) {
      pending = null
      rows = unique(next) ? next.filter(eligible).map(r => Object.freeze({...r})) : []
      keep = new Set(rows.filter(r => r.decision === '建议' && (!keep || keep.has(key(r)))).map(key))
      return selected().map(r => r.id)
    },
    pick(ids, on) {
      pending = null
      for (const row of rows) {
        if (!ids.includes(row.id)) continue
        if (on) keep.add(key(row))
        else keep.delete(key(row))
      }
      return selected().map(r => r.id)
    },
    preview() {
      pending = selected().length ? Object.freeze(selected()) : null
      return pending
    },
    cancel() { pending = null },
    check(ticket, live) {
      if (!pending || pending !== ticket) return null
      pending = null
      if (!unique(live)) return null
      return ticket.filter(r => live.some(x => eligible(x) && x.id === r.id &&
        key(x) === key(r) && x.size === r.size && x.decision === r.decision)).map(r => r.id)
    },
  }
}
