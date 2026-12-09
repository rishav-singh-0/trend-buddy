const main = document.querySelector('main')
const query = new URLSearchParams(location.search)
const requested = query.get('state')
const states = {
  running: ['Running', 'Feed healthy', 'Last usable tick at 10:42:18 IST.'],
  paused: ['Paused', 'Feed healthy', 'Existing orders can still fill. New strategy orders are paused.'],
  reconciling: ['Reconciliation required', 'Feed recovering', 'Review affected orders and recovered fills before resuming.'],
  closing: ['Closing', 'Feed healthy', 'Waiting for the open buy cancellation before selling shares.'],
  retained: ['Soft-closed', 'Feed healthy', 'The run stopped with 5 shares retained.'],
  flat: ['Closed · Flat', 'Feed healthy', 'All 5 shares were sold. No positions or reservations remain.'],
  stale: ['Paused during feed gap', 'Feed stale', 'Last usable tick and valuation at 10:41:00 IST.'],
}
const state = Object.hasOwn(states, requested) ? requested : 'running'
const [runStatus, feedStatus, statusCopy] = states[state]
const justStarted = query.get('from') === 'started'
const hasBuy = !justStarted && !['retained','flat'].includes(state)
const retainedRun = state === 'retained'
const closeFill = !justStarted && query.get('fill') === '2'
const received = justStarted ? 0 : 5 + (closeFill ? 2 : 0)
const held = state === 'flat' ? 0 : received
const valuation = ['stale','reconciling'].includes(state) ? '10:41:00 IST' : '10:42:18 IST'
const slowTrend = query.get('origin') === 'retained' || retainedRun && query.get('origin') !== 'opening'
const name = slowTrend ? 'Slow trend confirmation' : 'INFY opening trend'
const openState = state === 'closing' ? 'Pending cancellation' : state === 'reconciling' ? 'Reconciliation pending' : 'Open'
const cashText = hasBuy ? closeFill ? '₹960.00' : '₹1,200.00' : '₹0.00'
const panel = (title, content, className = '') => `<section class="panel run-panel ${className}"><div class="panel-heading"><h2>${title}</h2></div>${content}</section>`
const money = amount => amount ? '+₹10.00' : '₹0.00'

const balances = `<dl class="panel run-balances">
  <div><dt>Unrealized P&amp;L</dt><dd>${money(held)}</dd></div>
  <div><dt>Realized P&amp;L</dt><dd>${money(state === 'flat' && received > 0)}</dd></div>
  <div><dt>Open buy reservation</dt><dd>${cashText}</dd></div>
  <div><dt>Valuation as of</dt><dd>${valuation}</dd></div>
</dl>`
const orders = panel('Orders', hasBuy ? `<div class="empty run-line"><div><h3>Buy ${closeFill ? '8 remaining' : '10'} INFY at ₹120.00</h3><p class="quiet">Limit · Placed at 10:39 IST · ${cashText} reserved</p></div><span class="label ${state === 'running' ? 'positive' : 'warning'}">${openState}</span></div>`
  : '<p class="empty quiet">No open orders.</p>')
const fills = panel('Fills', justStarted ? '<p class="empty quiet">No fills yet.</p>' : `
  <div class="empty run-line"><div><h3>Buy 5 INFY at ₹118.00</h3><p class="quiet">10:36 IST · ₹0.00 charges</p></div><span class="label positive">Filled</span></div>
  ${closeFill ? '<div class="empty run-line"><div><h3>Buy 2 INFY at ₹120.00</h3><p class="quiet">Filled before cancellation · ₹0.00 charges</p></div><span class="label positive">Filled</span></div>' : ''}
  ${state === 'flat' ? `<div class="empty run-line"><div><h3>Sell ${received} INFY at ₹120.00</h3><p class="quiet">10:42 IST · ₹0.00 charges</p></div><span class="label positive">Filled</span></div>` : ''}`)
const positions = panel('Positions', held ? `<div class="empty run-line"><div><h3>INFY · ${held} shares</h3><p class="quiet">Average cost ${closeFill ? '₹118.57' : '₹118.00'} · Mark ₹120.00</p></div><span class="positive">+₹10.00</span></div>`
  : '<p class="empty quiet">No shares held.</p>')
const settings = panel('Effective settings', `<dl class="empty run-settings">
  <div><dt>Compiled version</dt><dd>Example v1</dd></div>
  <div><dt>Fast / slow</dt><dd>${slowTrend ? '20 / 50' : justStarted ? '2 / 4' : '5 / 13'} candles</dd></div>
  <div><dt>Allocation</dt><dd id="run-allocation">₹10,000.00</dd></div>
  <div><dt>Stock pool</dt><dd>INFY · NSE</dd></div>
</dl>`)
const canPause = state === 'running'
const canResume = state === 'paused'
const status = `<section class="panel run-status">
  <div class="run-line"><strong class="${['running','paused','retained','flat'].includes(state) ? 'positive' : 'warning'}">${runStatus}</strong><span class="quiet">${feedStatus}</span></div>
  <p class="quiet">${state === 'retained' ? 'The run stopped with ' + held + ' shares retained.' : state === 'flat' ? 'No shares or open reservations remain.' : statusCopy}</p>
  ${state === 'reconciling' ? '<details class="detail"><summary>Review feed gap</summary><p>Gap began at 10:41 IST. One open buy was affected. Its ₹1,200.00 reservation stays in place. No recovered fills are confirmed yet.</p></details>' : ''}
</section>`
const actions = `<div class="run-actions">
  ${canPause ? `<a class="button primary" href="?state=paused${justStarted ? '&amp;from=started' : ''}">Pause run</a>`
    : canResume ? `<a class="button primary" href="?state=running${justStarted ? '&amp;from=started' : ''}">Resume run</a>` : ''}
  ${canPause || canResume ? `<details class="detail">
    <summary>Change allocation</summary>
    <form id="allocation-preview"><label>Allocation (₹)
      <input name="allocation" type="number" min="${Math.max(1, held * 118 + (hasBuy ? 1200 : 0))}" max="50000" value="10000" required>
    </label><button>Apply</button><p class="quiet" id="allocation-status" role="status"></p></form>
  </details>` : ''}
  ${['running','paused','retained','reconciling','stale'].includes(state) ? `<a class="text-link" href="../close-review/a.html?from=${state}${justStarted ? '&amp;sample=started' : ''}${retainedRun && !slowTrend ? '&amp;origin=opening' : ''}${closeFill ? '&amp;fill=2' : ''}">Review close</a>` : ''}
</div>`
const account = justStarted ? 'started' : ['stale','reconciling'].includes(state) ? 'stale' : 'healthy'
main.innerHTML = `<header class="page-heading"><div><a class="text-link" href="../paper-account/a.html?state=${account}#active-runs">Paper account</a><h1>${name}</h1><p class="quiet">Paper run · INFY · Example v1</p></div>${actions}</header>
  <div class="run-layout">${status}${balances}<div class="run-columns"><div>${orders}${fills}</div><div>${positions}${settings}</div></div></div>
  <nav class="preview-tools" aria-label="Paper run preview states">${Object.keys(states).map(key => `<a class="text-link" href="?state=${key}"${key === state ? ' aria-current="true"' : ''}>${states[key][0]}</a>`).join('')}</nav>`
document.querySelector('#allocation-preview')?.addEventListener('submit', event => {
  event.preventDefault()
  const amount = event.currentTarget.elements.allocation.valueAsNumber
  document.querySelector('#run-allocation').textContent = new Intl.NumberFormat('en-IN', {style:'currency', currency:'INR'}).format(amount)
  document.querySelector('#allocation-status').textContent = 'Allocation updated in this preview.'
})
