const query = new URLSearchParams(location.search)
const state = query.get('state')
const unavailable = state === 'unavailable'
const active = state === 'active'
const activeAccount = query.get('from') === 'started' ? 'started' : 'healthy'
const group = (title, details, kind = '') => `<section class="start-group ${kind}"><h2>${title}</h2>${details}</section>`
const list = values => `<dl class="start-values">${values.map(([label,value]) => `<div><dt>${label}</dt><dd>${value}</dd></div>`).join('')}</dl>`
const available = unavailable ? 'Unavailable' : active && activeAccount === 'healthy' ? '₹48,800.00' : '₹50,000.00'

const settings = group('Strategy settings', list([
  ['Preset', 'Example defaults'], ['Fast / slow lookbacks', '2 / 4 candles'],
  ['Evaluation interval', '1 minute'],
]))
const allocation = group('Allocation', list([
  ['Proposed allocation', '<strong class="start-amount">₹10,000.00</strong>'],
  ['Available paper cash', available],
]), 'start-allocation')
const fills = group('Fill rules', list([
  ['Order fills', 'Incoming bids, offers, and trades'],
  ['Open buy orders', 'Reserve cash until fill or confirmed cancellation'],
]))
const feed = `<div class="start-feed ${unavailable ? 'start-feed-blocked' : ''}">
  <strong class="${unavailable ? 'warning' : 'positive'}">${unavailable ? 'Feed unavailable' : 'Feed ready'}</strong>
  <span class="quiet">${unavailable ? 'Connect a market data feed to start.' : 'Last usable tick at 10:42:18 IST'}</span>
</div>`
const action = `<footer class="start-action">
  <p class="${active ? 'warning' : 'quiet'}">${active ? 'This strategy already has an active run.'
    : 'Paper orders use simulated money. The run keeps these starting parameters.'}</p>
  <div class="start-actions">
    <a class="text-link" href="../paper-account/a.html?state=${unavailable ? 'unavailable' : active ? activeAccount : 'empty'}">Back to Paper</a>
    ${active ? `<a class="button primary" href="../paper-account/a.html?state=${activeAccount}#active-runs">Open existing run</a>`
      : `<button type="button" id="start-run" class="primary"${unavailable ? ' disabled' : ''}>Start paper run</button>`}
  </div>
  <p id="start-message" role="status" hidden></p>
</footer>`
const identity = `<div class="start-identity">
  <strong>Moving-average crossover</strong>
  <span class="quiet">Example v1 · INFY · NSE</span>
</div>`
document.querySelector('main').innerHTML = `<header class="page-heading"><h1>Paper start review</h1></header>
  <div class="panel start-review"><div class="start-grid">${identity}${feed}${settings}${allocation}${fills}</div>${action}</div>
  <nav class="preview-tools" aria-label="Paper start preview states">
    <a class="text-link" href="?">Ready</a><a class="text-link" href="?state=unavailable">Feed unavailable</a>
    <a class="text-link" href="?state=active">Existing run</a><a class="text-link" href="?state=error">Start error</a>
  </nav>`
const start = document.querySelector('#start-run')
const message = document.querySelector('#start-message')
start?.addEventListener('click', () => {
  if (unavailable) return
  start.disabled = true
  message.hidden = false
  message.className = 'quiet'
  message.textContent = 'Starting paper run preview…'
  setTimeout(() => {
    if (state === 'error') {
      start.disabled = false
      message.className = 'warning'
      message.textContent = 'The run could not start. The reviewed settings are still available. Try again.'
    } else {
      location.href = '../paper-account/a.html?state=started#active-runs'
    }
  }, 500)
})
