<script lang="ts">
  const filters = ['All runs', 'Running', 'Completed', 'Ready']
  const params = new URLSearchParams(location.search)
  const report = location.pathname.replace(/\/$/, '') === '/backtests/stats'
  const trades = params.get('view') === 'trades'
  const run = params.get('run')
  const reportLink = (view: string) => '/backtests/stats?' + new URLSearchParams({ ...(run ? { run } : {}), view })
  let status = $state(filters[0])
  const sections = [
    { id: 'performance', name: 'Equity curve', message: 'Strategy equity and benchmark data are unavailable.' },
    { id: 'risk', name: 'Drawdown', message: 'Drawdown and recovery episodes are unavailable.' },
    { id: 'rolling', name: 'Rolling performance', message: 'Return and risk by horizon are unavailable.' },
    { id: 'seasonality', name: 'Seasonality', message: 'Monthly returns, weekly returns, and benchmark comparison are unavailable.' },
    { id: 'distribution', name: 'Return distribution', message: 'Session returns are unavailable.' },
    { id: 'metrics', name: 'Full-period metrics', message: 'Full-period metrics are unavailable.' },
  ]
</script>

{#if report}
  <div class="stats" class:explorer={trades}>
    <a class="text-action stats-back" href="/backtests">← Back to Backtests</a>
    <header class="stats-heading"><div><p class="stats-context">Backtest{run ? ' #' + run : ''} · Simulated execution</p><h1>{trades ? 'Trade explorer' : 'Backtest stats'}</h1></div>
      <a class="action" href={reportLink(trades ? 'stats' : 'trades')}>{trades ? 'View stats' : 'View trades'}</a>
    </header>
    <section class="card stats-card">
      <h2>{trades ? 'Trade history unavailable' : 'Saved result unavailable'}</h2>
      <p>This deployment does not provide independent backtest results.</p>
    </section>
    {#if trades}
      <section class="card explorer-activity">
        <header class="explorer-header"><h2>Fill activity</h2>
          <label class="explorer-picker">Session <select disabled><option>No sessions available</option></select></label>
        </header>
        <p>No saved fill activity is available.</p>
      </section>
      <div class="explorer-workspace">
        <section class="card explorer-fills"><h2>Session fills</h2><p>Session fills are unavailable.</p></section>
        <section class="card explorer-price">
          <header class="explorer-header"><h2>Price &amp; fills</h2>
            <label class="explorer-picker">Symbol <select disabled><option>No symbols available</option></select></label>
          </header>
          <p>Price and fill data are unavailable.</p>
        </section>
      </div>
    {:else}
      <nav class="stats-nav" aria-label="Report sections">
        {#each [['performance', 'Performance'], ['risk', 'Risk'], ['seasonality', 'Seasonality'], ['distribution', 'Distribution'], ['metrics', 'Metrics']] as [id, label]}
          <a href={'#' + id}>{label}</a>
        {/each}
      </nav>
      <dl class="stats-kpis">
        {#each ['Net P&L', 'Total return', 'Max drawdown', 'Sharpe ratio', 'Trades'] as name}
          <div><dt>{name}</dt><dd aria-label="Unavailable">—</dd></div>
        {/each}
      </dl>
      {#each sections as section (section.id)}
        <section class="card stats-card" id={section.id}>
          <h2>{section.name}</h2><p>{section.message}</p>
          {#if section.id === 'performance'}
            <label class="stats-key benchmark"><input type="checkbox" disabled /> Show benchmark</label>
          {:else if section.id === 'rolling'}
            <label class="stats-select">20-session window <select disabled>
              <option>Sharpe ratio</option><option>Annualised volatility</option><option>Positive sessions</option>
            </select></label>
          {/if}
        </section>
      {/each}
      <button class="action" type="button" disabled>Print report</button>
    {/if}
  </div>
{:else}
  <div id="backtest-prototype">
    <header class="bt-heading"><h1>Backtests</h1><a class="action primary" href="/strategies">+ New backtest</a></header>
    <div class="bt-metrics" aria-label="Run counts">
      {#each filters as filter (filter)}
        <button class="bt-metric" type="button" aria-pressed={status === filter} onclick={() => { status = filter }}>
          <span>{filter}</span><strong aria-label="Unavailable">—</strong>
        </button>
      {/each}
    </div>
    <section class="bt-panel" aria-labelledby="ledger-title">
      <div class="bt-toolbar">
        <h2 id="ledger-title">Run history</h2>
        <label class="bt-search"><span class="bt-sr">Search backtests</span><span aria-hidden="true">⌕</span><input type="search" placeholder="Search strategy, symbol, or run ID" disabled /></label>
      </div>
      <div class="bt-table-scroll">
        <table class="bt-table">
          <thead><tr><th scope="col">Strategy</th><th scope="col">Market data</th><th scope="col">Status</th><th scope="col">Net P&amp;L</th><th scope="col">Run details</th></tr></thead>
          <tbody><tr><td colspan="5"><p class="bt-empty" role="status">Independent backtest history is unavailable on this deployment.</p></td></tr></tbody>
        </table>
      </div>
    </section>
  </div>
{/if}
