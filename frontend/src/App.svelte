<script lang="ts">
  import { onMount, tick } from 'svelte'
  import { candles, candleTime, date, entry, instrument, rupees, strategy, version } from './sample'
  import './app.css'

  const pages = [
    { id: 'dashboard', label: 'Dashboard', description: 'Review strategy balances and explore the sample backtest.', path: 'M3 3h7v7H3z M14 3h7v7h-7z M3 14h7v7H3z M14 14h7v7h-7z' },
    { id: 'strategies', label: 'Strategies', description: 'Open the moving-average example and its sample backtest.', path: 'M4 19v-7 M12 19V5 M20 19v-9 M2 19h20' },
    { id: 'backtests', label: 'Backtests', description: 'Inspect the sample replay and the decision behind its order.', path: 'M3 12a9 9 0 1 1 2 5.5 M3 6v6h6 M12 7v5l3 2' },
    { id: 'market-data', label: 'Market Data', description: 'Inspect sample candle prices, volume, and historical coverage.', path: 'M6 3v5m0 8v5 M3 8h6v8H3z M18 3v2m0 9v7 M15 5h6v9h-6z' },
  ]

  const trace = [
    { label: 'Decision', title: 'Buy at candle close', text: 'The fast average crossed above the slow average.' },
    { label: 'Order', title: 'Market buy', text: `${entry.quantity} share queued for the next candle open.` },
    { label: 'Fill', title: rupees.format(entry.price), text: 'Simulated fill at the next open with zero slippage.' },
  ]

  let route = $state(window.location.hash.slice(1))
  let page = $derived(pages.find(({ id }) => id === route.split('/')[0]) ?? pages[0])
  let showingRun = $derived(route === 'backtests/sample')
  let selected = $state(entry.signalCandle)
  let candle = $derived(candles.find(({ time }) => time === selected) ?? candles[0])
  let signalSelected = $derived(selected === entry.signalCandle)
  let relatedTime = $derived(signalSelected ? entry.executionCandle : entry.signalCandle)
  let status = $state('Checking database…')
  let heading = $state<HTMLHeadingElement>()

  async function navigate() {
    route = window.location.hash.slice(1)
    await tick()
    heading?.focus({ preventScroll: true })
    window.scrollTo(0, 0)
  }

  async function checkHealth() {
    status = 'Checking database…'
    try {
      const response = await fetch('/api/health', { cache: 'no-store', signal: AbortSignal.timeout(5000) })
      const { database } = await response.json()
      if (response.ok && database === 'ready') status = 'Database connected'
      else if (response.status === 503 && database === 'unavailable') status = 'Database unavailable'
      else status = 'API unavailable'
    } catch {
      status = 'API unavailable'
    }
  }

  onMount(() => { void checkHealth() })
</script>

<svelte:window onhashchange={navigate} />
<svelte:head><title>{page.label} | Trend Buddy</title></svelte:head>

<div class="workspace">
  <aside class="sidebar">
    <a class="brand" href="#dashboard">
      <span class="brand-mark" aria-hidden="true">
        <svg viewBox="0 0 24 24" fill="none"><path d="m4 17 5-6 4 3 7-8m-5 0h5v5" /></svg>
      </span>
      Trend Buddy
    </a>
    <nav aria-label="Workspace">
      {#each pages as item}
        <a href={'#' + item.id} aria-current={page.id === item.id ? 'page' : undefined}>
          <svg aria-hidden="true" viewBox="0 0 24 24" fill="none"><path d={item.path} /></svg>
          {item.label}
        </a>
      {/each}
    </nav>
    <button class="health" onclick={checkHealth} disabled={status === 'Checking database…'} aria-label={status + '. Check connection'}>
      <span class:ready={status === 'Database connected'} class="status-dot"></span>
      <span role="status">{status}</span>
    </button>
  </aside>

  <main>
    {#if showingRun}
      <a class="back-link" href="#backtests">← Backtests</a>
      <header class="page-heading">
        <h1 tabindex="-1" bind:this={heading}>{strategy}</h1>
        <p>Sample backtest · {instrument} (NSE) · 1-minute candles · {date}</p>
      </header>
      <div class="notice">Illustrative prices, quantities and trade events. This sample traces an entry and ends before any exit.</div>
    {:else}
      <header class="page-heading">
        <h1 tabindex="-1" bind:this={heading}>{page.label}</h1>
        <p>{page.description}</p>
      </header>
    {/if}

    {#if page.id === 'dashboard'}
      <section class="feature" aria-labelledby="sample-heading">
        <div class="feature-intro">
          <span class="badge">Sample backtest</span>
          <h2 id="sample-heading">Follow a buy from signal to fill</h2>
          <p>Inspect the moving-average crossover and the next candle’s simulated fill.</p>
          <a class="action" href="#backtests/sample">Inspect sample <span aria-hidden="true">→</span></a>
        </div>
        <ol class="featured-trace">
          {#each trace as step}
            <li><span class="trace-dot" aria-hidden="true"></span><span>{step.label}</span><strong>{step.title}</strong></li>
          {/each}
        </ol>
      </section>
    {/if}

    {#if page.id === 'dashboard' || page.id === 'strategies'}
      <section class="panel" aria-labelledby="strategies-title">
        <div class="panel-heading">
          <h2 id="strategies-title">{page.id === 'dashboard' ? 'Strategy overview' : 'Example strategy'}</h2>
          {#if page.id === 'dashboard'}<a href="#strategies">View strategies</a>{/if}
        </div>
        <!-- svelte-ignore a11y_no_noninteractive_tabindex (Keyboard users need to scroll the table at narrow widths.) -->
        <div class="table-scroll" role="region" aria-label="Strategy balances" tabindex="0">
          <table>
            <thead><tr><th>Strategy</th><th>Current limit</th><th>Available cash</th><th>Blocked cash</th><th>Net P&amp;L</th><th>Latest backtest</th></tr></thead>
            <tbody><tr>
              <th scope="row"><strong>{strategy}</strong><small>{version}</small></th>
              <td aria-label="Unavailable">—</td><td aria-label="Unavailable">—</td>
              <td aria-label="Unavailable">—</td><td aria-label="Unavailable">—</td>
              <td><a href="#backtests/sample">Open sample</a></td>
            </tr></tbody>
          </table>
        </div>
        <p class="panel-note">Balances and net P&amp;L appear when replay account data is available.</p>
      </section>
    {/if}

    {#if page.id === 'backtests' && !showingRun}
      <section class="panel" aria-labelledby="history-title">
        <div class="panel-heading"><h2 id="history-title">Backtest history</h2></div>
        <!-- svelte-ignore a11y_no_noninteractive_tabindex (Keyboard users need to scroll the table at narrow widths.) -->
        <div class="table-scroll" role="region" aria-label="Backtest history" tabindex="0">
          <table>
            <thead><tr><th>Strategy</th><th>Stock pool</th><th>Mode</th><th>Date</th><th>Status</th></tr></thead>
            <tbody><tr>
              <th scope="row"><a href="#backtests/sample">{strategy}</a><small>{version}</small></th>
              <td>{instrument} (NSE)</td><td>Historical replay</td><td>{date}</td><td><span class="badge">Sample</span></td>
            </tr></tbody>
          </table>
        </div>
      </section>
    {/if}

    {#if showingRun || page.id === 'market-data'}
      <div class="inspection">
        <section class="panel" aria-labelledby="candles-title">
          <div class="panel-heading">
            <div><h2 id="candles-title">{instrument} candles</h2><small>{date} · Prices in INR · Times in IST · Illustrative data</small></div>
          </div>
          <div class="chart-panel">
            {#await import('./CandleChart.svelte')}
              <p role="status">Loading chart…</p>
            {:then { default: Chart }}
              <Chart {selected} onselect={(time) => { selected = time }} />
            {:catch}
              <p role="status">Chart unavailable. Select a candle below to inspect its values.</p>
            {/await}
            <label for="candle">Candle start (IST)</label>
            <select id="candle" bind:value={selected}>
              {#each candles as item}
                <option value={item.time}>{candleTime(item.time)}</option>
              {/each}
            </select>
            <dl class="values">
              <div><dt>Open</dt><dd>{rupees.format(candle.open)}</dd></div>
              <div><dt>High</dt><dd>{rupees.format(candle.high)}</dd></div>
              <div><dt>Low</dt><dd>{rupees.format(candle.low)}</dd></div>
              <div><dt>Close</dt><dd>{rupees.format(candle.close)}</dd></div>
              <div><dt>Volume</dt><dd>{candle.volume}</dd></div>
            </dl>
          </div>
        </section>

        {#if showingRun}
          <section class="panel detail" aria-labelledby="decision-title">
            <div class="panel-heading"><h2 id="decision-title">Decision trace</h2><span class="badge">{candle.decision}</span></div>
            <div class="detail-body">
              <p>{candle.reason}</p>
              <dl class="values">
                <div><dt>Fast average</dt><dd>{candle.fast}</dd></div>
                <div><dt>Slow average</dt><dd>{candle.slow}</dd></div>
              </dl>
              {#if selected === entry.signalCandle || selected === entry.executionCandle}
                {#if selected === entry.executionCandle}
                  <p class="related">The fill below came from the previous candle’s buy decision.</p>
                {/if}
                <ol class="event-list">
                  {#each trace as step}
                    <li><small>{step.label}</small><strong>{step.title}</strong><p>{step.text}</p></li>
                  {/each}
                </ol>
                <p class="related">
                  <button class="text-button" onclick={() => { selected = relatedTime }}>
                    Inspect {signalSelected ? 'execution' : 'signal'} candle at {candleTime(relatedTime)} IST
                  </button>
                </p>
              {:else}
                <p class="related">No order or fill for this candle.</p>
              {/if}
            </div>
          </section>
        {:else}
          <section class="panel detail" aria-labelledby="coverage-title">
            <div class="panel-heading"><h2 id="coverage-title">Coverage from the product spec</h2></div>
            <div class="detail-body">
              <p>Infosys (NSE) · {date} · 1 minute</p>
              <dl class="values">
                <div><dt>Expected</dt><dd>375</dd></div>
                <div><dt>Observed</dt><dd>362</dd></div>
                <div><dt>Missing</dt><dd>13</dd></div>
              </dl>
              <p class="related">Missing candle starts from 15:16 through 15:28 IST. The illustrative chart shows a separate four-candle trace.</p>
              <p>Snapshot uploads become available when the import API is connected.</p>
            </div>
          </section>
        {/if}
      </div>
    {/if}
  </main>
</div>
