const state = new URLSearchParams(location.search).get('state')
const differentScope = state === 'scope'
const baseline = {
  name: 'Infosys example', version: 'Example v1', date: '27 Nov 2026',
  capital: '₹50,000', averages: '2 / 4 candles', revision: 'Revision 1',
  trades: '1', charges: '₹0.00', net: '+₹11.00', drawdown: 'Unavailable',
}
const rerun = {
  name: 'Slower crossover', version: 'Example v1', date: differentScope ? '30 Nov 2026' : baseline.date,
  capital: differentScope ? '₹60,000' : baseline.capital, averages: '3 / 6 candles',
  revision: differentScope ? 'Revision 1' : 'Revision 2',
  trades: '2', charges: '₹2.00', net: '+₹7.00', drawdown: '₹2.50',
}
const settings = [
  ['averages', 'Moving averages'], ['revision', 'Snapshot revision'], ['date', 'Sample date'],
  ['capital', 'Starting cash'], ['version', 'Compiled version'],
]
const outcomes = [
  ['trades', 'Closed trades'], ['charges', 'Charges'], ['net', 'Net P&L'], ['drawdown', 'Max drawdown'],
]
const changeText = `<p class="scope-note ${differentScope ? 'warning' : 'quiet'}">${differentScope
  ? 'Sample dates and starting cash differ. Use those differences when interpreting the results.'
  : 'Sample date and starting cash match. The lookbacks and snapshot revision changed.'}</p>`

function table(title, rows) {
  return `<section class="panel">
    <div class="panel-heading"><h2>${title}</h2></div>
    <div class="workspace-runs"><table aria-label="${title}">
      <thead><tr><th scope="col">Field</th><th scope="col">${baseline.name}</th><th scope="col">${rerun.name}</th></tr></thead>
      <tbody>${rows.map(([key,label]) => `<tr${baseline[key] !== rerun[key] ? ' class="changed"' : ''}>
        <th scope="row">${label}</th><td>${baseline[key]}</td><td>${rerun[key]}</td>
      </tr>`).join('')}</tbody>
    </table></div>
  </section>`
}

function info(title, run, link) {
  return `<section class="panel run-summary">
    <div class="panel-heading"><h2>${title}</h2></div>
    <div class="empty"><h3>${run.name}</h3><p class="quiet">INFY · ${run.version} · Completed</p>${link}</div>
  </section>`
}

const baselineLink = '<a class="text-link" href="../final/replay.html?preview=saved-result">Open original replay</a>'
const rerunLink = `<details class="detail">
  <summary>View rerun record</summary>
  <p>Illustrative run. Three- and six-candle lookbacks, ${rerun.revision.toLowerCase()}, ${rerun.trades} closed trades, and ${rerun.charges} in charges.</p>
</details>`
const runHeaders = `<div class="comparison-pair">${info('Original run', baseline, baselineLink)}${info('Rerun', rerun, rerunLink)}</div>`
const body = state === 'loading' ? '<p class="panel empty quiet" role="status">Loading saved backtests…</p>'
  : state === 'error' ? '<div class="panel row"><p class="warning">The comparison could not load.</p><a class="button" href="?">Retry</a></div>'
  : changeText + runHeaders + table('Effective settings and results', [...settings, ...outcomes])
document.querySelector('main').innerHTML = `<header class="page-heading"><div>
  <a class="text-link" href="../final/backtests.html">Backtest history</a><h1>Compare backtests</h1>
  </div></header><p class="quiet">Illustrative results · INFY</p><div class="comparison-body">${body}</div>
  <nav class="preview-tools" aria-label="Comparison preview states">
    <a class="text-link" href="?">Two saved runs</a><a class="text-link" href="?state=scope">Different dates and cash</a>
    <a class="text-link" href="?state=loading">Loading</a><a class="text-link" href="?state=error">Load error</a>
  </nav>`
