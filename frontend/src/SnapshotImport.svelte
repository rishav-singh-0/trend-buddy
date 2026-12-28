<script module lang="ts">
  import type { Snapshot } from './market-data'

  export interface SnapshotWithGaps extends Snapshot {
    gaps: { first: number; last: number; count: number }[]
  }

  export interface ImportedSnapshot extends SnapshotWithGaps {
    created: boolean
  }
</script>

<script lang="ts">
  import { onDestroy } from 'svelte'

  let { onImported, onSessionExpired, allowHistoryAssignment = false }: {
    onImported: (snapshot: ImportedSnapshot) => void
    onSessionExpired: () => void
    allowHistoryAssignment?: boolean
  } = $props()

  const maxUploadBytes = 24 * 1024 * 1024
  let files = $state<FileList>()
  let assignHistory = $state(false)
  let submitting = $state(false)
  let error = $state('')
  let result = $state('')
  let request: AbortController | undefined
  const example = JSON.stringify({
    symbol: 'INFY',
    venue: 'NSE',
    interval: '1m',
    source: 'My candle archive',
    adjustmentPolicy: 'unknown',
    sessionDate: '2025-12-31',
    sessionKind: 'regular',
    instrument: { tickSize: '0.05', lotSize: 1 },
    candles: [
      { time: 1767152700, open: '1605.50', high: '1606.15', low: '1604.95', close: '1605.10', volume: 1250 },
    ],
  }, null, 2)

  const calendarExample = JSON.stringify({
    calendar: {
      source: 'Exchange circular title or URL',
      days: [
        { sessionDate: '2026-11-23', kind: 'regular' },
        { sessionDate: '2026-11-24', kind: 'closed' },
        { sessionDate: '2026-11-25', kind: 'regular' },
      ],
    },
  }, null, 2)

  function clearFeedback() {
    error = ''
    result = ''
  }

  async function upload(event: SubmitEvent) {
    event.preventDefault()
    if (submitting) return
    clearFeedback()

    const file = files?.[0]
    if (!file) {
      error = 'Choose a snapshot JSON file.'
      return
    }
    if (file.size > maxUploadBytes) {
      error = 'Choose a JSON file no larger than 24 MiB.'
      return
    }

    request = new AbortController()
    const { signal } = request
    submitting = true
    try {
      // Send the original JSON bytes so price decimals never go through JavaScript numbers.
      const response = await fetch('/api/market-data/snapshots' + (assignHistory ? '?assignHistory=true' : ''), {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: file,
        signal,
      })
      if (signal.aborted) return
      if (response.status === 401) {
        onSessionExpired()
        return
      }
      if (!response.ok) {
        const body = await response.json().catch(() => null) as { error?: string } | null
        if (!signal.aborted) {
          error = body?.error ?? (response.status === 413
            ? 'Choose a JSON file no larger than 24 MiB.'
            : 'The snapshot could not be imported. Try again.')
        }
        return
      }

      const snapshot: ImportedSnapshot = await response.json()
      if (signal.aborted) return
      result = assignHistory ? `${snapshot.symbol}: backtest source assigned.`
        : snapshot.created ? 'Snapshot saved. Review its coverage below.' : 'This file matches an existing revision. Review its coverage below.'
      onImported(snapshot)
    } catch {
      if (!signal.aborted) error = 'The snapshot could not be imported. Try again.'
    } finally {
      if (!signal.aborted) submitting = false
    }
  }

  onDestroy(() => request?.abort())
</script>

<section class="card snapshot-import" aria-labelledby="snapshot-import-title">
  <header class="card-head">
    <h2 id="snapshot-import-title">Import candles</h2>
    <span class="muted">NSE · 1 minute</span>
  </header>
  <div class="import-body">
    <p class="muted" id="snapshot-import-help">Upload a JSON file with one-minute candles you’re authorized to use for one NSE cash equity, from completed NSE trading sessions. For a new symbol, include its tick size and lot size in the instrument field.</p>
    <form onsubmit={upload}>
      <label for="snapshot-file">Snapshot JSON</label>
      <div class="upload-controls">
        <input id="snapshot-file" type="file" accept=".json,application/json"
          bind:files onchange={clearFeedback} disabled={submitting}
          aria-describedby="snapshot-import-help" required />
        <button class="action primary" type="submit" disabled={submitting}>
          {submitting ? 'Validating…' : 'Import and open'}
        </button>
      </div>
      {#if allowHistoryAssignment}
        <label class="choice-row"><input type="checkbox" bind:checked={assignHistory} disabled={submitting} /> Use this series as the backtest source for this symbol (replaces any current assignment)</label>
      {/if}
    </form>
    {#if error}<p role="alert" class="warning">{error}</p>{/if}
    {#if result}<p role="status">{result}</p>{/if}
    <details>
      <summary>JSON format</summary>
      <p>For a new symbol, set <code>instrument.tickSize</code> to the minimum price increment, using a positive decimal with up to six places. Set <code>instrument.lotSize</code> to the number of shares per lot, using a positive integer. New instruments use INR. You can omit <code>instrument</code> for a symbol already in the catalog.</p>
      <p>Use <code>raw</code> or <code>unknown</code> for the adjustment policy. Use UTC epoch seconds at the start of each minute, positive decimal prices, and integer volume. Plain decimal numbers and quoted decimal prices are accepted.</p>
      <pre><code>{example}</code></pre>
      <p>For backtests outside the bundled calendar, import a <code>sessions</code> array and a top-level <code>calendar</code>, even for one session. Each session has its own <code>sessionDate</code> and <code>candles</code>.</p>
      <p>List 1–366 open sessions with a declared calendar (2–5 with the bundled calendar). Include every open session in the period. Declare verified closed dates in the calendar only, including closures before the first or after the last open session.</p>
      <p>The bundled NSE calendar covers 23–30 November 2026, with closures on 24, 28 and 29 November. Outside those dates, give the <code>calendar</code> an exchange source reference and one <code>regular</code>, <code>closed</code>, or <code>special</code> entry for every date. For a special session, supply <code>opensAt</code> and <code>closesAt</code> as HH:MM in IST, or use a <code>windows</code> array if trading stopped and reopened.</p>
      <pre><code>{calendarExample}</code></pre>
    </details>
  </div>
</section>

<style>
  .import-body { display:grid; grid-template-columns:minmax(0,1fr); gap:12px; overflow-wrap:anywhere; }
  form { display:grid; grid-template-columns:minmax(0,1fr); gap:8px; }
  label { font-weight: 650; }
  .upload-controls { display: flex; flex-wrap: wrap; align-items: center; gap: 8px 16px; }
  input[type="file"] { flex:1 1 14rem; min-width:0; width:100%; max-width:100%; min-height:var(--control-height); font:inherit; }
  input::file-selector-button { margin: 4px 6px 4px 0; padding: 6px; font: inherit; }
  button:disabled { opacity: .6; cursor: wait; }
  pre { overflow: auto; padding: 12px; background: var(--shelf); border-radius: 8px; }
</style>
