<script lang="ts">
  import { marketDate, type WorkspaceExample } from './market-data'

  interface Entry {
    symbol: string
    source: string
    adjustmentPolicy: string
    revision: string
    firstDate: string
    lastDate: string
    sessionDates?: string[]
  }

  let { example, importedRevision, onOpen, onSignedOut }: {
    example?: WorkspaceExample
    importedRevision?: string
    onOpen: (revision: string, sessionDate: string) => void
    onSignedOut: () => void
  } = $props()

  let entries = $state<Entry[]>()
  let failed = $state(false)
  let retry = $state(0)
  let symbol = $state('')
  let revision = $state('')
  let date = $state('')
  let symbols = $derived([...new Set(entries?.map((entry) => entry.symbol) ?? [])])
  let revisions = $derived(entries?.filter((entry) => entry.symbol === symbol) ?? [])
  let selected = $derived(revisions.find((entry) => entry.revision === revision))

  function pickRevision(value: string) {
    revision = value
    date = revisions.find((entry) => entry.revision === value)?.lastDate ?? ''
  }

  function pickSymbol(value: string) {
    symbol = value
    pickRevision(entries?.find((entry) => entry.symbol === value)?.revision ?? '')
  }

  async function load(signal: AbortSignal, imported?: string) {
    failed = false
    try {
      const response = await fetch('/api/market-data/snapshots', { signal, cache: 'no-store' })
      if (signal.aborted) return
      if (response.status === 401) {
        onSignedOut()
        return
      }
      if (!response.ok) throw new Error('Snapshot catalog unavailable')
      const next: Entry[] = await response.json()
      if (signal.aborted) return
      entries = next
      if (imported) {
        const importedEntry = next.find((entry) => entry.revision === imported)
        if (importedEntry) {
          symbol = importedEntry.symbol
          pickRevision(imported)
          if (importedEntry.sessionDates) date = importedEntry.firstDate
        }
      }
    } catch {
      if (!signal.aborted) failed = true
    }
  }

  $effect(() => {
    void retry
    const controller = new AbortController()
    void load(controller.signal, importedRevision)
    return () => controller.abort()
  })
</script>

<section class="panel notice" id="workspace-example" aria-labelledby="snapshot-catalog-title">
  <h2 id="snapshot-catalog-title">Workspace example</h2>
  {#if example}
    <p>Preferred selection · {example.symbol} · {marketDate(example.sessionDate)} · {example.strategy}</p>
  {/if}
  {#if failed}
    <p role="alert">The snapshot catalog could not load.</p>
    <button type="button" class="secondary" onclick={() => retry += 1}>Retry catalog</button>
  {:else if !entries}
    <p role="status">Loading available snapshots…</p>
  {:else if entries.length === 0}
    <p>No historical snapshots are available. Use Import candles to add a completed NSE session from your data source.</p>
  {:else}
    <form onsubmit={(event) => {
      event.preventDefault()
      if (selected && date) onOpen(selected.revision, date)
    }}>
      <label>Symbol
        <select value={symbol} required onchange={(event) => pickSymbol(event.currentTarget.value)}>
          <option value="">Choose a symbol</option>
          {#each symbols as stock (stock)}
            <option value={stock}>{stock}</option>
          {/each}
        </select>
      </label>
      {#if revisions.length}
        <label>Available snapshot revisions
          <select value={revision} required onchange={(event) => pickRevision(event.currentTarget.value)}>
            {#each revisions as entry (entry.revision)}
              <option value={entry.revision}>{entry.source} · {entry.adjustmentPolicy} · {entry.firstDate === entry.lastDate ? marketDate(entry.lastDate) : `${marketDate(entry.firstDate)} to ${marketDate(entry.lastDate)}`} · {entry.revision.slice(0, 10)}</option>
            {/each}
          </select>
        </label>
      {/if}
      {#if selected}
        <label>Session date
          {#if selected.sessionDates}
            <select required bind:value={date}>
              {#each selected.sessionDates as sessionDate (sessionDate)}
                <option value={sessionDate}>{marketDate(sessionDate)}</option>
              {/each}
            </select>
          {:else}
            <input type="date" required min={selected.firstDate} max={selected.lastDate} bind:value={date} />
          {/if}
        </label>
        <button class="secondary" type="submit">Review session coverage</button>
      {/if}
    </form>
  {/if}
</section>

<style>
  form { display: flex; flex-wrap: wrap; align-items: end; gap: 12px; }
  label { display: grid; gap: 4px; min-width: 0; max-width: 100%; }
  select, input { font: inherit; min-height: 42px; max-width: 100%; }
</style>
