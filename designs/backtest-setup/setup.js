const query = new URLSearchParams(location.search)
const state = query.get('state')
const main = document.querySelector('main')
const startLabel = 'Start backtest'
const section = (key, title, html) => `<section class="panel setup-${key}"><div class="panel-heading"><h2>${title}</h2></div><div class="empty setup-fields">${html}</div></section>`
const number = (name, label, value, min, step = 1) => `<label>${label}<input name="${name}" type="number" min="${min}" step="${step}" value="${value}" required></label>`
const sections = {
  strategy: section('strategy', 'Strategy and parameters', `
    <p class="quiet">Moving-average crossover · Example v1</p>
    <div class="field-pair">${number('fast','Fast average (candles)',2,1)}${number('slow','Slow average (candles)',4,2)}</div>`),
  data: section('data', 'Market data and coverage', `
    <label>Stock pool<input value="INFY · NSE" readonly></label>
    <label>Candle snapshot<select name="snapshot" required><option value="">Choose a snapshot</option><option value="infy" selected>INFY · 27 Nov 2026 · Revision 1</option></select></label>
    <p id="coverage" class="warning">1-minute snapshot · 362 of 375 candles. 15:16 to 15:28 IST is missing.</p>
    <button type="submit" value="market" formnovalidate>Open Market Data</button>`),
  cash: section('cash', 'Cash and fill assumptions', `
    <div class="field-pair">${number('cash','Starting cash (₹)',50000,1,0.01)}${number('allocation','Strategy allocation (₹)',50000,1,0.01)}</div>
    <div class="field-pair">${number('charges','Charges per fill (₹)',0,0,0.01)}${number('slippage','Slippage (%)',0,0,0.01)}</div>
    <p class="quiet">Market orders fill at the next scheduled open if that candle is present.</p>`),
  review: section('review', 'Effective settings', `
    <dl id="effective" aria-live="polite"></dl>
    <p class="quiet">This preview opens the Infosys sample replay.</p>
    <p id="start-status" role="status" hidden></p>
    <button id="start" class="button primary" value="start">${startLabel}</button>`),
}
main.innerHTML = `<header class="page-heading"><div><a class="text-link" href="../strategies/a-configuration-first.html">Strategy detail</a><h1>Backtest setup</h1></div></header>
  <form class="setup-grid"><div>${sections.strategy}${sections.data}${sections.cash}</div><div>${sections.review}</div></form>
  <nav class="preview-tools" aria-label="Preview states">
    <a class="text-link" href="?">Defaults</a><a class="text-link" href="?state=rerun&fast=3&slow=6">Prefilled rerun</a>
    <a class="text-link" href="?state=missing">Missing snapshot</a><a class="text-link" href="?state=error">Start error</a>
  </nav>`
const form = main.querySelector('form')
const fields = form.elements
const keys = ['fast','slow','snapshot','cash','allocation','charges','slippage']
for (const key of keys) {
  if (query.has(key)) fields[key].value = query.get(key)
}
if (state === 'missing' && !query.has('snapshot')) fields.snapshot.value = ''
const review = document.querySelector('#effective')
const coverage = document.querySelector('#coverage')
const status = document.querySelector('#start-status')
const start = document.querySelector('#start')

function updateReview() {
  const entries = [
    ['Moving averages', [fields.fast.value, fields.slow.value].map(value => value || '—').join(' / ') + ' candles'],
    ['Snapshot', fields.snapshot.value ? 'INFY · Revision 1 · 1 minute' : 'No snapshot selected'],
    ['Starting cash / allocation', '₹' + (fields.cash.value || '—') + ' / ₹' + (fields.allocation.value || '—')],
    ['Charges / slippage', '₹' + (fields.charges.value || '—') + ' / ' + (fields.slippage.value || '—') + '%'],
  ]
  review.replaceChildren(...entries.flatMap(([label, value]) => {
    const term = document.createElement('dt')
    const description = document.createElement('dd')
    term.textContent = label
    description.textContent = value
    return [term, description]
  }))
  coverage.textContent = fields.snapshot.value ? '1-minute snapshot · 362 of 375 candles. 15:16 to 15:28 IST is missing.' : 'Choose a snapshot to check coverage.'
}
updateReview()
form.addEventListener('input', () => {
  fields.slow.setCustomValidity('')
  fields.allocation.setCustomValidity('')
  status.hidden = true
  updateReview()
})
form.addEventListener('submit', event => {
  event.preventDefault()
  if (event.submitter?.value === 'market') {
    const draft = new URLSearchParams(new FormData(form))
    draft.set('setup', 'a')
    location.href = '../final/market-data.html?' + draft
    return
  }
  if (Number(fields.fast.value) >= Number(fields.slow.value)) {
    fields.slow.setCustomValidity('The slow average must use more candles than the fast average.')
    fields.slow.reportValidity()
    return
  }
  if (Number(fields.allocation.value) > Number(fields.cash.value)) {
    fields.allocation.setCustomValidity('The allocation cannot exceed starting cash.')
    fields.allocation.reportValidity()
    return
  }
  start.disabled = true
  status.hidden = false
  status.classList.remove('warning')
  status.textContent = 'Starting backtest preview…'
  setTimeout(() => {
    if (state === 'error') {
      start.disabled = false
      status.classList.add('warning')
      status.textContent = 'The preview could not start. Your setup is still available. Try again or change your settings.'
    } else {
      location.href = '../final/replay.html'
    }
  }, 500)
})
