<script lang="ts">
  import { onMount } from 'svelte'
  import SnapshotImport from './SnapshotImport.svelte'
  import { marketDateRange, type SnapshotCatalogEntry } from './market-data'

  let { onSignedOut }: { onSignedOut: () => void } = $props()
  const query = new URLSearchParams(location.search)
  const draft = {
    strategy: query.get('strategy') ?? 'Infosys SMA crossover',
    version: query.get('version') ?? 'infosys-sma-cross-v1',
    build: query.get('workerChecksum') ?? '',
    fast: query.get('fast'),
    slow: query.get('slow'),
  }
  const lifecycle = new AbortController()
  let snapshots = $state.raw<SnapshotCatalogEntry[]>()
  const stockPool = (query.get('symbols') ?? query.get('symbol') ?? '').split(',').map(symbol => symbol.trim()).filter(Boolean)
  const initialRevision = query.get('revision') ?? ''
  let selections = $state<Record<string, string>>({ [stockPool[0] ?? '']: initialRevision })
  let symbols = $derived(stockPool.length ? stockPool : [''])
  let missing = $derived(symbols.filter(symbol => {
    const row = snapshots?.find(snapshot => snapshot.revision === selections[symbol])
    return !row || (from && from < row.firstDate) || (to && to > row.lastDate)
  }))
  let from = $state(query.get('sessionDate') ?? '')
  let to = $state(query.get('endSessionDate') ?? query.get('sessionDate') ?? '')
  let amount = $state<number>()
  let costs = $state('none')
  let failed = $state(false)

  async function load() {
    failed = false
    try {
      const response = await fetch('/api/market-data/snapshots', { signal: lifecycle.signal, cache: 'no-store' })
      if (response.status === 401) onSignedOut()
      if (!response.ok) throw new Error()
      const result = await response.json()
      if (!lifecycle.signal.aborted) snapshots = result
    } catch {
      if (!lifecycle.signal.aborted) failed = true
    }
  }
  onMount(() => {
    void load()
    return () => lifecycle.abort()
  })
</script>

<header class="bt-heading">
  <div><a class="text-action" href="/backtests">← Back to Backtests</a><h1>Backtest setup</h1></div>
</header>
<section class="card" aria-labelledby="draft-title">
  <div class="card-head"><div><h2 id="draft-title">Draft from Strategies</h2><p>Review the strategy configuration before setting up a backtest.</p></div></div>
  <dl class="allocation">
    <div><dt>Strategy</dt><dd>{draft.strategy}</dd></div>
    <div><dt>Version</dt><dd>{draft.version}</dd></div>
    <div><dt>Build</dt><dd class="build">{draft.build || 'No build selected'}</dd></div>
    <div><dt>Stock pool</dt><dd>{query.get('symbols') ?? query.get('symbol') ?? 'No symbols selected'}</dd></div>
    {#if draft.fast}<div><dt>Fast average</dt><dd>{draft.fast} candles</dd></div>{/if}
    {#if draft.slow}<div><dt>Slow average</dt><dd>{draft.slow} candles</dd></div>{/if}
  </dl>
  <div class="card-actions"><a class="action" href="/strategies">Back to Strategies</a></div>
</section>
<section class="card" aria-labelledby="inputs-title">
  <h2 id="inputs-title">Backtest inputs</h2>
  <form class="setup-form" onsubmit={event => event.preventDefault()}>
    {#each symbols as symbol (symbol)}
      {@const choices = snapshots?.filter(snapshot => !symbol || snapshot.symbol === symbol) ?? []}
      <label>Candle snapshot revision{symbol ? ' · ' + symbol : ''}
        <select value={selections[symbol] ?? ''} onchange={event => { selections[symbol] = event.currentTarget.value }}>
          <option value="">Choose a snapshot</option>
          {#if selections[symbol] && !choices.some(item => item.revision === selections[symbol])}
            <option value={selections[symbol]} disabled>Unavailable revision · {selections[symbol].slice(0, 12)}</option>
          {/if}
          {#each choices as snapshot (snapshot.revision)}
            <option value={snapshot.revision}>{snapshot.symbol} · {marketDateRange(snapshot.firstDate, snapshot.lastDate)} · {snapshot.source} · {snapshot.revision.slice(0, 12)}</option>
          {/each}
        </select>
      </label>
    {/each}
    {#if failed}
      <p role="alert">Candle snapshot revisions could not load.</p><button class="action" type="button" onclick={load}>Retry</button>
    {:else if !snapshots}
      <p role="status">Loading candle snapshot revisions…</p>
    {:else if !snapshots.length}
      <p role="status">No candle snapshot revisions are available. Import candles below.</p>
    {/if}
    <div class="order-range-fields">
      <label>From <input type="date" required bind:value={from} /></label>
      <label>To <input type="date" required bind:value={to} /></label>
    </div>
    {#if from && to && from > to}
      <p role="alert">To must be on or after From.</p>
    {:else if snapshots && missing.length}
      <p role="status">No selected candle snapshot covers the requested range{missing[0] ? ' for ' + missing.join(', ') : ''}.</p>
    {/if}
    <label>Starting capital (INR) <input type="number" required min="1" step="0.01" bind:value={amount} /></label>
    <label>Execution costs <select bind:value={costs}><option value="none">None</option><option value="zerodha">Zerodha cash and carry</option></select></label>
    <div class="card-actions"><button class="action primary" type="submit" disabled>Start backtest</button></div>
    <p role="status">Independent backtest execution is unavailable on this deployment.</p>
  </form>
</section>
<details class="card">
  <summary>Import candle data</summary>
  <SnapshotImport onSessionExpired={onSignedOut} onImported={snapshot => {
    const symbol = stockPool.length ? snapshot.symbol : ''
    if (!stockPool.length || stockPool.includes(symbol)) selections[symbol] = snapshot.revision
    from ||= snapshot.sessionDate
    to ||= from
    void load()
  }} />
</details>

<style>
  .setup-form { display: grid; max-width: 32rem; gap: 12px; margin-top: 12px; }
  .build { overflow-wrap: anywhere; }
</style>
