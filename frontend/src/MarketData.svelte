<script lang="ts">
  import { onDestroy } from 'svelte'
  import SnapshotCatalog from './SnapshotCatalog.svelte'
  import SnapshotImport from './SnapshotImport.svelte'
  import { loadSnapshot, marketDate, marketTime, type SnapshotState } from './market-data'

  let { onSignedOut }: { onSignedOut: () => void } = $props()
  let importedRevision = $state<string>()
  let coverage = $state<SnapshotState>()
  let request: AbortController | undefined

  async function review(revision: string, date: string) {
    request?.abort()
    request = new AbortController()
    const { signal } = request
    coverage = { kind: 'loading' }
    try {
      const result = await loadSnapshot(signal, revision, date)
      if (signal.aborted) return
      if (result.kind === 'signed-out') onSignedOut()
      coverage = result
    } catch {
      if (!signal.aborted) coverage = { kind: 'error' }
    }
  }

  onDestroy(() => request?.abort())
</script>

<h1>Market Data</h1>
<SnapshotImport onSessionExpired={onSignedOut} onImported={(snapshot) => {
  request?.abort()
  importedRevision = snapshot.revision
  coverage = { kind: 'ready', snapshot }
}} />
<SnapshotCatalog {importedRevision} onOpen={review} {onSignedOut} />

{#if coverage?.kind === 'ready'}
  {@const snapshot = coverage.snapshot}
  <section class="panel notice" aria-labelledby="coverage-title">
    <h2 id="coverage-title">{snapshot.symbol} · {marketDate(snapshot.sessionDate)}</h2>
    <p>{snapshot.observedCount} of {snapshot.expectedCount} one-minute candles</p>
    {#if snapshot.gaps.length}
      <ul>
        {#each snapshot.gaps as gap (gap.first)}
          <li>{marketTime(gap.first)}–{marketTime(gap.last)} IST: {gap.count} missing</li>
        {/each}
      </ul>
    {/if}
  </section>
{:else if coverage?.kind === 'loading'}
  <p role="status">Loading session coverage…</p>
{:else if coverage?.kind === 'unavailable'}
  <p role="alert">{coverage.reason}</p>
{:else if coverage?.kind === 'error'}
  <p role="alert">Session coverage could not load.</p>
{/if}
