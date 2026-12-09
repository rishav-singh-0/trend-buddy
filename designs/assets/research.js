const main = document.querySelector('main')
const query = new URLSearchParams(location.search)
const state = query.get('state')
const { screen } = document.documentElement.dataset

function previewNav(states) {
  return '<nav class="preview-tools" aria-label="Preview states"><span class="quiet">Preview state</span>' +
    Object.entries(states).map(([key, label]) => `<a class="text-link" href="${key === 'default' ? '?' : '?state=' + key}"${(state ?? 'default') === key ? ' aria-current="true"' : ''}>${label}</a>`).join('') + '</nav>'

}

if (screen === 'backtests') {
  const history = {
    empty: '<div class="empty"><h3>No saved backtests</h3><p class="quiet">Choose a strategy to configure your first backtest.</p></div>',
    loading: '<p class="empty quiet" role="status">Loading backtests…</p>',
    error: '<div class="row"><p class="warning">Backtests could not load.</p><a class="button" href="?">Retry</a></div>',
  }
  const result = `<div class="workspace-runs">
    <table aria-label="Saved backtests">
      <thead><tr><th scope="col">Backtest</th><th scope="col">Version</th><th scope="col">Stock pool</th><th scope="col">Sample date</th><th scope="col">Status</th><th scope="col">Net P&amp;L</th><th scope="col">Result</th></tr></thead>
      <tbody><tr><td>Moving-average crossover</td><td>Example v1</td><td>INFY</td><td>27 Nov 2026</td><td>Completed</td><td class="positive">+₹11.00</td><td><a class="text-link" href="replay.html?preview=saved-result">Open result</a></td></tr></tbody>
    </table>
  </div>`
  main.innerHTML = `<header class="page-heading"><h1>Backtests</h1><a class="button" href="../strategies/index.html">Choose a strategy</a></header>
    <section class="panel"><div class="panel-heading"><h2>Saved backtests</h2>${Object.hasOwn(history, state) ? '' : '<a class="text-link" href="../backtest-comparison/a.html">Compare sample runs</a>'}</div>
      ${Object.hasOwn(history, state) ? history[state] : result}
    </section>` + previewNav({default:'Saved result',empty:'Empty',loading:'Loading',error:'Load error'})
} else {
  const notice = {
    empty: '<p class="quiet">Import candles to check the available dates and find gaps before setting up a backtest.</p>',
    validating: '<p class="quiet" role="status">Checking candle timestamps and prices…</p>',
    invalid: '<p class="warning" role="status">Import blocked. The price data has duplicate timestamps. Fix the file and try again.</p>',
    duplicate: '<p class="warning" role="status">This data matches snapshot revision 1. Open the existing snapshot below.</p>',
    saved: '<p class="positive" role="status">Snapshot revision 1 saved. Review the coverage before using it in a backtest.</p>',
  }
  const snapshot = `<section class="panel" aria-labelledby="snapshot">
    <div class="panel-heading"><h2 id="snapshot">INFY · 27 Nov 2026</h2><span class="label quiet">Revision 1</span></div>
    <dl class="snapshot-meta empty">
      <div><dt>Source</dt><dd>Historical sample</dd></div>
      <div><dt>Interval</dt><dd>1 minute</dd></div>
      <div><dt>Coverage in IST</dt><dd>09:15 to 15:29</dd></div>
      <div><dt>Candles present</dt><dd>362 of 375</dd></div>
    </dl>
    <details class="coverage"><summary class="warning">1 gap · 13 missing candles</summary>
      <p>15:16 through 15:28 IST. Review the gap when choosing the backtest range.</p>
    </details>
  </section>`
  main.innerHTML = `<header class="page-heading"><h1>Market Data</h1></header>
    <section class="panel"><div class="panel-heading"><h2>Import candles</h2></div>
      <div class="empty">
        ${Object.hasOwn(notice, state) ? notice[state] : '<p class="quiet">Review the import flow using the INFY sample.</p>'}
        <a class="button primary" href="?state=validating">Preview sample import</a>
        ${state === 'validating' ? '<a class="button" href="?state=saved">View validation result</a>' : ''}
      </div>
    </section>
    ${['empty', 'validating', 'invalid'].includes(state) ? '' : snapshot}` +
    previewNav({default:'Snapshot',empty:'Empty',validating:'Validating',invalid:'Invalid file',duplicate:'Duplicate revision',saved:'Saved'})
  const setup = query.get('setup')
  if (setup === 'a') {
    const draft = new URLSearchParams(query)
    draft.delete('setup')
    draft.delete('state')
    if (state === 'saved') draft.set('snapshot', 'infy')
    const returnLink = document.createElement('a')
    returnLink.className = 'button'
    returnLink.textContent = 'Return to backtest setup'
    returnLink.href = '../backtest-setup/a.html?' + draft
    main.querySelector('.page-heading').append(returnLink)
    for (const link of main.querySelectorAll('a[href^="?"]')) {
      const target = new URLSearchParams(query)
      target.delete('state')
      const previewState = new URLSearchParams(link.getAttribute('href')).get('state')
      if (previewState) target.set('state', previewState)
      link.href = '?' + target
    }
  }
}
