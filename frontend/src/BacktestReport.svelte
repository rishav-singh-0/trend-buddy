<script lang="ts">
  import Chart from './BacktestStatsChart.svelte'
  import { backtestAnalytics, rollingWindow } from './backtest-analytics'
  import { inr, type Run } from './backtests'

  let { run, result }: { run: Run; result: NonNullable<Run['result']> } = $props()
  const stats = $derived(backtestAnalytics(result, run.inputs.startingCashPaise, run.inputs.from))
  const currency = new Intl.NumberFormat('en-IN', { style: 'currency', currency: 'INR', maximumFractionDigits: 0 })
  const signedCurrency = new Intl.NumberFormat('en-IN', { style: 'currency', currency: 'INR', maximumFractionDigits: 0, signDisplay: 'exceptZero' })
  const day = new Intl.DateTimeFormat('en-IN', { day: 'numeric', month: 'short', timeZone: 'Asia/Kolkata' })
  const date = (time: number) => day.format(time * 1000)
  const pct = (value: number | null | undefined) => value == null ? '—' : `${(value * 100).toFixed(2)}%`
  const signed = (value: number | null | undefined) => (value != null && value > 0 ? '+' : '') + pct(value)
  const ratio = (value: number | null | undefined) => value?.toFixed(2) ?? '—'
  const tone = (value: number | null) => value === null ? '' : value < 0 ? 'stats-loss' : value > 0 ? 'positive' : ''
  const benchmarkLabel = $derived(run.inputs.stocks.length > 1 ? 'Equal-weight basket' : 'Buy and hold')
  const total = $derived(result.strategy.returnPct / 100)
  const benchmarkTotal = $derived(result.benchmark ? result.benchmark.returnPct / 100 : null)
  const metrics = { sharpe: 'Sharpe ratio', volatility: 'Annualised volatility', positive: 'Positive sessions' }
  let metric = $state<keyof typeof metrics>('sharpe')
  let showBenchmark = $state(true)
  const rollingValues = $derived(stats.rolling.map(point => point.stats?.[metric] ?? null))
  const drawdown = $derived(result.equity.length ? stats.risk.episodes[0]?.depth ?? 0 : null)
  const kpis = $derived([
    ['Net P&L', signedCurrency.format(result.strategy.pnlPaise / 100), tone(result.strategy.pnlPaise)],
    ['Total return', signed(total), tone(total)],
    ['Max drawdown', pct(drawdown), tone(drawdown)],
    ['Sharpe ratio', ratio(stats.summary?.sharpe), ''],
    ['Trades closed', result.tradesClosed ?? result.wins?.allClosed ?? '—', ''],
  ])
  const facts = $derived([
    ['Starting capital', inr(run.inputs.startingCashPaise)], ['Ending equity', inr(result.strategy.finalEquityPaise)],
    ['Benchmark return', signed(benchmarkTotal)], ['Excess return', result.benchmark ? `${(result.strategy.returnPct - result.benchmark.returnPct).toFixed(2)} pp` : '—'],
    ['Annualised volatility', pct(stats.summary?.volatility)], ['Positive sessions', pct(stats.summary?.positive)],
    ['Best session', signed(stats.best)], ['Worst session', pct(stats.worst)],
    ['Longest losing streak', stats.longest === null ? '—' : `${stats.longest} sessions`],
    ['5% session VaR', pct(stats.valueAtRisk)], ['5% expected shortfall', pct(stats.expectedShortfall)],
  ])
</script>

{#snippet heatmap(cells: { key: string; label: string; value: number | null }[])}
  {#if cells.length}
    <dl class="stats-heatmap">
      {#each cells as cell (cell.key)}
        <div class={tone(cell.value)} style:--heat={`${Math.min(30, 7 + Math.abs(cell.value ?? 0) * 580)}%`}>
          <dt>{cell.label}</dt><dd>{signed(cell.value)}</dd>
        </div>
      {/each}
    </dl>
  {:else}
    <p class="stats-subtitle">No session returns recorded.</p>
  {/if}
{/snippet}

<p class="stats-disclaimer">Simulated execution · Risk analytics use recorded session-end equity.</p>
<nav class="stats-nav" aria-label="Report sections">
  <a href="#performance">Performance</a><a href="#risk">Risk</a><a href="#seasonality">Seasonality</a>
  <a href="#distribution">Distribution</a><a href="#metrics">Metrics</a>
</nav>
<dl class="stats-kpis">
  {#each kpis as [label, value, cls] (label)}
    <div><dt>{label}</dt><dd class={cls}>{value}</dd></div>
  {/each}
</dl>

<section class="card stats-card" id="performance">
  <h2>Equity curve</h2>
  {#if result.equity.length}
    <div class="stats-chart-tools">
      <span class="stats-key">Strategy</span>
      {#if result.benchmark}<label class="stats-key benchmark"><input type="checkbox" bind:checked={showBenchmark} /> {benchmarkLabel} benchmark</label>{/if}
    </div>
    <Chart id="equity-chart" label={`Strategy equity ends at ${inr(result.strategy.finalEquityPaise)}.`}
      times={stats.equity.map(point => point.time)} format={value => currency.format(value / 100)}
      lines={[
        { values: stats.equity.map(point => point.value), color: '--accent', fill: true },
        ...(result.benchmark && showBenchmark ? [{ values: stats.benchmark.map(point => point.value), color: '--blue-text', dashed: true }] : []),
      ]} />
  {:else}
    <p class="stats-subtitle">No session-end equity points were recorded.</p>
  {/if}
</section>

<div class="stats-pair">
  <section class="card stats-card" id="risk">
    <h2>Drawdown</h2>
    <p>Change from the prior session-end equity peak.</p>
    {#if result.equity.length}
      <Chart id="drawdown-chart" label={`Maximum session-end drawdown: ${pct(stats.risk.episodes[0]?.depth ?? 0)}.`}
        times={stats.risk.points.map(point => point.time)} format={pct} includeZero
        lines={[{ values: stats.risk.points.map(point => point.value), color: '--alert-text', fill: true }]} />
    {/if}
    <h3>Worst drawdown episodes</h3>
    {#if stats.risk.episodes.length}
      <!-- svelte-ignore a11y_no_noninteractive_tabindex (Keyboard scrolling for the table.) -->
      <div class="stats-table-wrap" role="region" tabindex="0" aria-label="Worst drawdown episodes">
        <table><thead><tr><th scope="col">Peak</th><th scope="col">Trough</th><th scope="col">Depth</th><th scope="col">Recovered</th></tr></thead>
          <tbody>{#each stats.risk.episodes.slice(0, 4) as episode (episode.peak)}
            <tr><td>{date(episode.peak)}</td><td>{date(episode.trough)}</td><td class="stats-loss">{pct(episode.depth)}</td><td>{episode.recovered ? date(episode.recovered) : 'Open at end'}</td></tr>
          {/each}</tbody>
        </table>
      </div>
    {:else}
      <p class="stats-subtitle">{result.equity.length ? 'No session-end drawdowns.' : 'No session-end equity was recorded.'}</p>
    {/if}
  </section>
  <section class="card stats-card" id="rolling">
    <h2>Rolling performance</h2>
    <label class="stats-select">{rollingWindow}-session window <select bind:value={metric}>
      {#each Object.entries(metrics) as [key, label] (key)}<option value={key}>{label}</option>{/each}
    </select></label>
    {#if rollingValues.some(value => value !== null)}
      <Chart id="rolling-chart" label={`Rolling ${metrics[metric]}. Latest window: ${metric === 'sharpe' ? ratio(rollingValues.at(-1)) : pct(rollingValues.at(-1))}.`}
        times={stats.rolling.map(point => point.time)} format={metric === 'sharpe' ? ratio : pct}
        lines={[{ values: rollingValues, color: '--accent' }]} />
    {:else}
      <p class="stats-rolling-empty stats-subtitle">{stats.rolling.length ? 'This metric is unavailable for the recorded windows.' : `At least ${rollingWindow} sessions are required.`}</p>
    {/if}
    <h3>Return and risk by horizon</h3>
    <!-- svelte-ignore a11y_no_noninteractive_tabindex (Keyboard scrolling for the table.) -->
    <div class="stats-table-wrap" role="region" tabindex="0" aria-label="Return and risk by horizon">
      <table><thead><tr><th scope="col">Horizon</th><th scope="col">Return</th><th scope="col">Max drawdown</th><th scope="col">Ann. volatility</th></tr></thead>
        <tbody>{#each stats.horizons as row (row.label)}
          <tr><th scope="row">{row.label}</th>
            {#if 'depth' in row}
              <td class={tone(row.change ?? null)}>{signed(row.change)}</td><td class="stats-loss">{pct(row.depth)}</td><td>{pct(row.volatility)}</td>
            {:else}<td colspan="3">Not enough history</td>{/if}
          </tr>
        {/each}</tbody>
      </table>
    </div>
  </section>
</div>

<section class="card stats-card" id="seasonality">
  <h2>Seasonality</h2>
  <div class="stats-season">
    <div><h3>Monthly returns</h3>{@render heatmap(stats.monthly)}</div>
    <div><h3>Weekly returns <small>Week starting · latest 12</small></h3>{@render heatmap(stats.weekly)}</div>
    {#if result.benchmark}<div><h3>Benchmark comparison <small>Full run</small></h3>
      {@render heatmap([{ key: 'strategy', label: 'Strategy', value: total }, { key: 'benchmark', label: benchmarkLabel, value: benchmarkTotal }])}
    </div>{:else if run.inputs.costs.broker}<p class="stats-subtitle">A buy-and-hold benchmark and win rates are unavailable for broker tariff runs.</p>{/if}
    {#if result.volumeControl}
      <div><h3>Volume filter comparison <small>Full run</small></h3>
        {@render heatmap([{ key: 'strategy', label: 'With volume filter', value: total }, { key: 'control', label: 'Without volume filter', value: result.volumeControl.returnPct / 100 }])}
      </div>
      {#if result.openUnits}<p class="stats-subtitle">{result.openUnits} shares remain open: a flatten order could not execute before the run ended.</p>{/if}
    {/if}
    {#if result.calendarControl}
      <div><h3>Calendar control <small>Full run</small></h3>
        {@render heatmap([{ key: 'strategy', label: 'Month-end entry', value: total }, { key: 'control', label: '10th session entry', value: result.calendarControl.returnPct / 100 }])}
      </div>
      <p class="stats-subtitle">ETF exposure: {result.exposureMinutes?.toLocaleString()} market minutes. Units still held at the end: {result.openUnits?.toLocaleString()}. Distribution cash and receivables are included in equity, not attributed to individual trades.</p>
    {/if}
  </div>
</section>

<div class="stats-pair">
  <section class="card stats-card" id="distribution">
    <h2>Return distribution</h2>
    {#if stats.histogram.length}
      <p>Sessions by return. Mean session return: {signed(stats.summary?.average)}.</p>
      {@const tallest = Math.max(...stats.histogram.map(bin => bin.count))}
      <div class="stats-histogram" role="list" aria-label="Session return distribution">
        {#each stats.histogram as bin (bin.low)}
          <div class="stats-bin" role="listitem" aria-label={`${pct(bin.low)} to ${pct(bin.high)}: ${bin.count} sessions`} title={`${pct(bin.low)} to ${pct(bin.high)}: ${bin.count} sessions`}>
            <span class="stats-bin-count">{bin.count}</span>
            <span class={`stats-bar ${tone((bin.low + bin.high) / 2)}`} style:--bar={`${100 * bin.count / tallest}%`}></span>
            <small>{pct((bin.low + bin.high) / 2)}</small>
          </div>
        {/each}
      </div>
    {:else}
      <p class="stats-subtitle">No complete session-return series is available.</p>
    {/if}
  </section>
  <section class="card stats-card" id="metrics">
    <h2>Full-period metrics</h2>
    <dl class="allocation stats-metrics">
      {#each facts as [label, value] (label)}<div><dt>{label}</dt><dd>{value}</dd></div>{/each}
    </dl>
    <p>Sharpe assumes a zero risk-free rate. Volatility and Sharpe use 252 sessions per year. Drawdowns here use session closes. Candle-close drawdowns are listed in the execution trace.</p>
  </section>
</div>

<style>
  .stats-rolling-empty { min-height: 224px; display: grid; place-items: center; text-align: center; }
</style>
