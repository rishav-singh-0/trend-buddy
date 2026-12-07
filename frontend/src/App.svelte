<script lang="ts">
  import { onMount, tick } from 'svelte'
  import AmdBacktest from './AmdBacktest.svelte'
  import { candles, candleTime, date, entry, instrument, rupees, strategy, version } from './sample'

  const pages = [
    { id: 'dashboard', label: 'Dashboard', path: 'M3 3h7v7H3z M14 3h7v7h-7z M3 14h7v7H3z M14 14h7v7h-7z' },
    { id: 'backtests', label: 'Backtests', path: 'M3 12a9 9 0 1 1 2 5.5 M3 6v6h6 M12 7v5l3 2' },
    { id: 'market-data', label: 'Market Data', path: 'M6 3v5m0 8v5 M3 8h6v8H3z M18 3v2m0 9v7 M15 5h6v9h-6z' },
  ]

  const trace = [
    { label: 'Order', title: 'Market buy', text: `${entry.quantity} share queued for the next candle open.` },
    { label: 'Fill', title: rupees.format(entry.price), text: 'Simulated fill at the next open with zero slippage.' },
  ]

  let route = $state(window.location.hash.slice(1))
  let page = $derived(pages.find(({ id }) => id === route.split('/')[0]) ?? pages[0])
  let showingRun = $derived(route === 'backtests/sample')
  let showingAmd = $derived(route === 'backtests/amd')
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
    {#if showingAmd}
      <a class="back-link" href="#backtests">← Backtests</a>
      <header class="page-heading">
        <h1 tabindex="-1" bind:this={heading}>AMD with fair value gaps</h1>
        <p>SPY · 5-minute entries · 1-hour bias · New York time</p>
      </header>
    {:else if showingRun}
      <a class="back-link" href="#backtests">← Backtests</a>
      <header class="page-heading">
        <h1 tabindex="-1" bind:this={heading}>{strategy}</h1>
        <p>Simulated entry using illustrative {instrument} candles.</p>
      </header>
    {:else}
      <header class="page-heading">
        <h1 tabindex="-1" bind:this={heading}>{page.label}</h1>
      </header>
    {/if}

    {#if showingAmd}
      <AmdBacktest />
    {:else if !showingRun && page.id !== 'market-data'}
      <ul class="panel strategy-list" aria-label={page.id === 'backtests' ? 'Backtest options' : 'Strategies'}>
        <li>
          <div><strong>AMD with fair value gaps</strong><small>{page.id === 'backtests' ? 'SPY sample or uploaded history' : 'SPY · 5-minute candles'}</small></div>
          <a class="action" href="#backtests/amd">Run AMD backtest</a>
        </li>
        <li>
          <div><strong>{strategy}</strong><small>{instrument} · {page.id === 'backtests' ? date : version}</small></div>
          <a href="#backtests/sample">Inspect sample</a>
        </li>
      </ul>
    {/if}

    {#if showingRun || page.id === 'market-data'}
      <div class:inspection={showingRun}>
        <section class="panel" aria-labelledby="candles-title">
          <div class="panel-heading">
            <div><h2 id="candles-title">{instrument} (NSE)</h2><small>{date} · 1-minute candles · {showingRun ? 'IST' : 'Illustrative data, IST'}</small></div>
          </div>
          <div class="chart-panel">
            {#await import('./CandleChart.svelte')}
              <p role="status">Loading chart…</p>
            {:then { default: Chart }}
              <Chart {selected} onselect={(time) => { selected = time }} />
            {:catch}
              <p role="status">Chart unavailable. Select a candle below to inspect its values.</p>
              <label for="candle">Candle start (IST)</label>
              <select id="candle" bind:value={selected}>
                {#each candles as item}
                  <option value={item.time}>{candleTime(item.time)}</option>
                {/each}
              </select>
            {/await}
            <dl class="values">
              <div><dt>Candle start</dt><dd>{candleTime(candle.time)}</dd></div>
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
        {/if}
      </div>
    {/if}
  </main>
</div>
