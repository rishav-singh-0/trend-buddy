const main = document.querySelector('main')
const states = {
  stale: ['Feed stale', 'Last usable tick at 10:41 IST. Review affected runs before resuming.'],
  reconnecting: ['Reconnecting', 'Waiting for recovered ticks. Affected runs remain paused.'],
  healthy: ['Feed healthy', 'Last usable tick at 10:42:18 IST.'],
  empty: ['Feed healthy', 'Last usable tick at 10:42:18 IST. No runs have started.'],
  unavailable: ['Paper feed unavailable', 'Configure an incoming market data feed before starting a paper run.'],
  started: ['Feed healthy', 'Last usable tick at 10:42:18 IST.'],
  partial: ['Feed healthy', 'Last usable tick at 10:42:18 IST.'],
}
const requested = new URLSearchParams(location.search).get('state')
const state = Object.hasOwn(states, requested) ? requested : 'stale'
const [feedTitle, feedMessage] = states[state]
const started = state === 'started'
const connected = ['healthy','empty','partial','started'].includes(state)
const hasRuns = !['empty','unavailable'].includes(state)
const needsReview = state === 'stale' || state === 'reconnecting'
const money = new Intl.NumberFormat('en-IN', { style: 'currency', currency: 'INR' })
const settled = state === 'unavailable' ? null : 50000
const reserved = hasRuns && !started ? 1200 : 0
const available = settled === null ? null : settled - reserved
const values = [
  ['Settled cash', settled], ['Reserved for open buys', settled === null ? null : reserved], ['Available to trade', available],
]

const feed = `<section class="panel paper-feed">
  <div class="panel-heading"><h2>Market feed</h2><span class="label ${connected ? 'positive' : 'warning'}">${feedTitle}</span></div>
  <div class="row">
    <p>${feedMessage}</p>
    ${connected ? `<a class="button" href="../paper-start/a.html${hasRuns ? '?state=active' : ''}${started ? '&amp;from=started' : ''}">Review paper start</a>` : ''}
  </div>
</section>`
const cash = `<section class="panel paper-balances">
  <div class="panel-heading"><h2>Shared paper account</h2></div>
  <dl class="empty balances">${values.map(([label,value]) => `<div><dt>${label}</dt><dd>${value === null ? 'Unavailable' : money.format(value)}</dd></div>`).join('')}</dl>
</section>`
const runs = `<section class="panel paper-runs" id="active-runs">
  <div class="panel-heading"><h2>Active runs</h2>${hasRuns && connected ? '<button id="pause-all">Pause all</button>' : ''}</div>
  ${started ? `<div class="row"><div><h3>INFY opening trend</h3><p class="quiet">Example v1 · INFY · ₹10,000.00 allocated · No open orders</p><a class="text-link" href="../paper-run/a.html?from=started">Open run</a></div><span class="positive" id="primary-run">Running</span></div>` : hasRuns ? `
    <div class="row">
      <div><h3>INFY opening trend</h3><p class="quiet">Example v1 · INFY · 1 open buy · ₹1,200.00 reserved</p>
        <a class="text-link" href="../paper-run/a.html?state=${needsReview ? 'reconciling' : state === 'partial' ? 'paused' : 'running'}">Open run</a>
      </div>
      <span id="primary-run" class="${needsReview ? 'warning' : state === 'partial' ? 'quiet' : 'positive'}">${needsReview ? 'Reconciliation required' : state === 'partial' ? 'Paused' : 'Running'}</span>
    </div>
    <div class="row">
      <div><h3>TCS volume breakout</h3><p class="quiet">Breakout v2 · TCS · No open orders</p></div>
      <span id="secondary-run" class="${needsReview || state === 'partial' ? 'warning' : 'positive'}">${needsReview ? 'Paused during feed gap' : state === 'partial' ? 'Pause pending' : 'Running'}</span>
    </div>`
    : '<p class="empty quiet">No active paper runs.</p>'}
  <p class="empty warning" id="pause-note" role="status"${state === 'partial' ? '' : ' hidden'}>One run paused. The other has not confirmed pause. Its latest confirmed state was running.</p>
</section>`
const positions = `<section class="panel paper-positions">
  <div class="panel-heading"><h2>Retained positions</h2></div>
  ${hasRuns && !started ? '<div class="row"><div><h3>Slow trend confirmation</h3><p class="quiet">Soft-closed · INFY · 5 shares retained</p><a class="text-link" href="../paper-run/a.html?state=retained">Open run</a></div></div>'
    : '<p class="empty quiet">No retained positions.</p>'}
</section>`
main.innerHTML = `<header class="page-heading"><div><h1>Paper account</h1><p class="quiet">Simulated account · NSE cash equities</p></div></header>
  <div class="paper-layout">${feed}${cash}${runs}${positions}</div>
  <dialog class="panel pause-review" aria-labelledby="pause-title">
    <form method="dialog" class="empty">
      <h2 id="pause-title">Pause all paper runs?</h2>
      <p>Pausing stops new strategy orders. Existing orders can still fill and retain their cash reservations.</p>
      <div><button value="cancel" autofocus>Cancel</button> <button value="pause" id="confirm-pause" class="primary">Pause all</button></div>
    </form>
  </dialog>
  <nav class="preview-tools" aria-label="Paper account preview states">
    <a class="text-link" href="?state=unavailable">Feed unavailable</a>
    <a class="text-link" href="?state=empty">No runs</a>
    <a class="text-link" href="?state=healthy">Healthy</a>
    <a class="text-link" href="?state=stale">Stale feed</a>
    <a class="text-link" href="?state=reconnecting">Reconnecting</a>
    <a class="text-link" href="?state=partial">Partial pause</a>
  </nav>`
const pauseAll = document.querySelector('#pause-all')
if (pauseAll) {
  const dialog = document.querySelector('.pause-review')
  pauseAll.addEventListener('click', () => {
    dialog.returnValue = 'cancel'
    dialog.showModal()
  })
  dialog.addEventListener('close', () => {
    if (dialog.returnValue !== 'pause') return
    for (const selector of ['#primary-run','#secondary-run']) {
      const run = document.querySelector(selector)
      if (run) {
        run.textContent = 'Paused'
        run.className = 'quiet'
        const detail = run.closest('.row').querySelector('a')
        if (detail) detail.href = '../paper-run/a.html?state=paused' + (started ? '&from=started' : '')
      }
    }
    const note = document.querySelector('#pause-note')
    note.textContent = started ? 'The paper run paused. There are no open orders.' : 'Both runs paused. The open buy still reserves ₹1,200.00.'
    note.className = 'empty quiet'
    note.hidden = false
    pauseAll.disabled = true
  })
}
