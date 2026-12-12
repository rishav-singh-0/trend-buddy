<script lang="ts">
  import { onMount } from 'svelte'
  import CandleChart from './CandleChart.svelte'
  import LiveRecorded from './LiveRecorded.svelte'
  import PaperPanel from './PaperPanel.svelte'
  import ReplayComparison from './ReplayComparison.svelte'
  import ReplayPanel from './ReplayPanel.svelte'
  import SnapshotImport from './SnapshotImport.svelte'
  import { candleGaps, loadSnapshot, marketDate, marketTime, type Snapshot, type SnapshotState } from './market-data'

  let state = $state<SnapshotState>({ kind: 'loading' })
  type Session = { mode: 'local' | 'github'; user: { login: string } | null }
  let session = $state<Session>()
  let sessionError = $state(false)
  let signingOut = $state(false)
  let signOutError = $state(false)
  const replayPage = window.location.pathname === '/replay'
  const comparisonPage = window.location.pathname === '/compare'
  const paperPage = window.location.pathname === '/paper'
  const marketDataPage = !replayPage && !comparisonPage && !paperPage
  const authError = new URLSearchParams(window.location.search).get('auth_error')
  const callbackMessage = authError === 'denied'
    ? 'This GitHub account does not have access. Try again with your approved account.'
    : authError === 'github' ? 'GitHub sign-in could not finish. Try again.' : ''
  let sessionRequest: AbortController | undefined
  let request: AbortController | undefined
  const requestedRevision = new URLSearchParams(window.location.search).get('revision')
  let activeRevision = $state(requestedRevision && /^[0-9a-f]{64}$/i.test(requestedRevision) ? requestedRevision : undefined)
  const price = new Intl.NumberFormat('en-IN', { minimumFractionDigits: 2, maximumFractionDigits: 2 })
  const quantity = new Intl.NumberFormat('en-IN')

  async function readSession(signal?: AbortSignal): Promise<Session> {
    const response = await fetch('/auth/session', { signal, cache: 'no-store' })
    if (!response.ok) throw new Error('Session lookup failed')
    return response.json()
  }

  async function initialize() {
    sessionRequest?.abort()
    sessionRequest = new AbortController()
    const { signal } = sessionRequest
    sessionError = false
    try {
      const current = await readSession(signal)
      if (signal.aborted) return
      session = current
      if (marketDataPage && (current.mode === 'local' || current.user)) void refresh()
    } catch {
      if (!signal.aborted) sessionError = true
    }
  }

  function expireSession() {
    if (session?.mode !== 'github') return
    request?.abort()
    session = { mode: 'github', user: null }
    state = { kind: 'loading' }
  }

  async function checkSession() {
    if (session?.mode !== 'github') return
    try {
      const current = await readSession()
      if (current.mode === 'github' && !current.user) expireSession()
    } catch {
      // A network interruption can break the stream and the session lookup.
    }
  }

  async function signOut() {
    signingOut = true
    signOutError = false
    try {
      const response = await fetch('/auth/logout', { method: 'POST' })
      if (!response.ok && response.status !== 401) throw new Error('Sign-out failed')
      expireSession()
    } catch {
      signOutError = true
    } finally {
      signingOut = false
    }
  }

  async function refresh() {
    request?.abort()
    request = new AbortController()
    const { signal } = request
    state = { kind: 'loading' }

    try {
      const result = await loadSnapshot(signal, activeRevision)
      if (signal.aborted) return
      if (result.kind === 'signed-out') {
        expireSession()
        state = { kind: 'error' }
      } else {
        state = result
      }
    } catch {
      if (!signal.aborted) state = { kind: 'error' }
    }
  }

  function openSnapshot(snapshot?: Snapshot) {
    request?.abort()
    activeRevision = snapshot?.revision
    const url = new URL(window.location.href)
    if (activeRevision) url.searchParams.set('revision', activeRevision)
    else url.searchParams.delete('revision')
    window.history.replaceState(null, '', url)
    if (snapshot) state = { kind: 'ready', snapshot }
    else void refresh()
  }

  onMount(() => {
    void initialize()
    return () => {
      sessionRequest?.abort()
      request?.abort()
    }
  })
</script>

{#if session?.mode === 'github' && !session.user}
  <main class="signin">
    <section class="panel signin-card" aria-labelledby="signin-title">
      <div class="signin-brand">
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><rect x="1" y="1" width="22" height="22" rx="5"/><path d="m5 15 5-5 3 3 6-6"/></svg>
        Trend Buddy
      </div>
      <h1 id="signin-title">Sign in</h1>
      <p class="muted">Use your approved GitHub account to open this private workspace.</p>
      <a class="button" href="/auth/github">Sign in with GitHub</a>
      {#if callbackMessage}
        <p class="warning" role="status">{callbackMessage}</p>
      {/if}
    </section>
  </main>
{:else}
<header class="workspace-bar">
  <div class="shell brand">
    <span>Trend Buddy</span>
    {#if session}
      <nav class="workspace-nav" aria-label="Workspace">
        <a href="/market-data" aria-current={marketDataPage ? 'page' : undefined}>Market Data</a>
        <a href="/replay" aria-current={replayPage ? 'page' : undefined}>Replay</a>
        <a href="/compare" aria-current={comparisonPage ? 'page' : undefined}>Compare</a>
        <a href="/paper" aria-current={paperPage ? 'page' : undefined}>Paper</a>
      </nav>
    {/if}
    {#if session?.mode === 'github' && session.user}
      <div class="account">
        <span class="muted">{session.user.login}</span>
        <button class="secondary" type="button" disabled={signingOut} onclick={signOut}>
          {signingOut ? 'Signing out…' : 'Sign out'}
        </button>
      </div>
    {/if}
  </div>
</header>

<main class="shell workspace">
  <h1>{replayPage ? 'Replay' : comparisonPage ? 'Compare backtests' : paperPage ? 'Paper' : 'Market Data'}</h1>

  {#if signOutError}
    <p class="panel notice warning" role="alert">Could not sign out. Try again.</p>
  {/if}

  {#if !session}
    <section class="panel notice" aria-label="Workspace access">
      {#if sessionError}
        <p role="alert">Could not check workspace access. Try again.</p>
        <button type="button" onclick={initialize}>Retry</button>
      {:else}
        <p role="status">Checking workspace access…</p>
      {/if}
    </section>
  {:else if replayPage}
    <ReplayPanel onSignedOut={expireSession} onCheckSession={checkSession} />
  {:else if comparisonPage}
    <ReplayComparison onSignedOut={expireSession} />
  {:else if paperPage}
    <PaperPanel onSignedOut={expireSession} />
  {:else if state.kind === 'loading' || state.kind === 'signed-out'}
    <section class="panel notice" aria-label="Infosys snapshot">
      <p role="status">Loading the Infosys snapshot…</p>
    </section>
  {:else if state.kind === 'unavailable' || state.kind === 'error'}
    <section class="panel notice" aria-labelledby="snapshot-status">
      <div role={state.kind === 'error' ? 'alert' : 'status'}>
        <h2 id="snapshot-status">{state.kind === 'error' ? 'Snapshot could not load' : 'Snapshot unavailable'}</h2>
        <p>{state.kind === 'error' ? 'The Infosys snapshot could not be loaded. Try again.' : state.reason}</p>
      </div>
      <button type="button" onclick={refresh}>Retry</button>
    </section>
  {:else}
    {@const snapshot = state.snapshot}
    {@const candles = snapshot.candles}
    {@const first = candles[0]}
    {@const last = candles[candles.length - 1]}
    {@const missing = snapshot.expectedCount - snapshot.observedCount}
    {@const gaps = snapshot.gaps ?? candleGaps(candles)}

    <section class="panel" aria-labelledby="snapshot-title">
      <header class="panel-heading">
        <h2 id="snapshot-title">{snapshot.symbol === 'INFY' ? 'Infosys' : snapshot.symbol} <span class="instrument-symbol">{snapshot.symbol === 'INFY' ? '· INFY' : ''}</span></h2>
        <span class="muted">{snapshot.venue} · {marketDate(snapshot.sessionDate)}</span>
      </header>
      <dl class="snapshot-meta">
        <div><dt>Source</dt><dd>{snapshot.source}</dd></div>
        <div><dt>Interval</dt><dd>1 minute</dd></div>
        <div>
          <dt>Observed range in IST</dt>
          <dd>{first && last ? `${marketTime(first.time)} to ${marketTime(last.time)}` : 'No candles'}</dd>
        </div>
        <div><dt>Candles present</dt><dd>{quantity.format(snapshot.observedCount)} of {quantity.format(snapshot.expectedCount)}</dd></div>
        <div class="adjustment">
          <dt>Adjustment policy</dt>
          <dd>{snapshot.adjustmentPolicy === 'archive-adjustment-unknown' ? 'Archive adjustment unknown' : snapshot.adjustmentPolicy}</dd>
        </div>
        <div class="revision"><dt>Snapshot revision</dt><dd><code>{snapshot.revision}</code></dd></div>
      </dl>

      <div class="coverage">
        {#if gaps.length > 0}
          <details>
            <summary class="warning">{quantity.format(missing)} missing candles · {gaps.length} {gaps.length === 1 ? 'gap' : 'gaps'}{snapshot.gaps ? '' : ' within the observed range'}</summary>
            <ul>
              {#each gaps as gap (gap.first)}
                <li>{marketTime(gap.first)}{gap.last !== gap.first ? ` to ${marketTime(gap.last)}` : ''} IST · {gap.count} {gap.count === 1 ? 'candle' : 'candles'}</li>
              {/each}
            </ul>
          </details>
        {:else}
          <p class:warning={missing > 0}>{quantity.format(missing)} missing candles</p>
        {/if}
      </div>
    </section>

    <section class="panel" aria-labelledby="price-title">
      <header class="panel-heading">
        <h2 id="price-title">Price chart</h2>
        <span class="muted">{snapshot.currency} · IST</span>
      </header>
      {#if candles.length}
        <CandleChart {candles} />
        <footer class="chart-credits">Charts by <a href="https://www.tradingview.com/">TradingView</a></footer>
        <details class="candle-data">
          <summary>View candle prices</summary>
          <!-- svelte-ignore a11y_no_noninteractive_tabindex (Allow keyboard scrolling in every browser.) -->
          <div class="candle-scroll" role="region" aria-label="Candle prices" tabindex="0">
            <table aria-label={`Candle prices in ${snapshot.currency}`}>
              <thead>
                <tr>
                  <th scope="col">Time (IST)</th><th scope="col">Open</th><th scope="col">High</th>
                  <th scope="col">Low</th><th scope="col">Close</th><th scope="col">Volume</th>
                </tr>
              </thead>
              <tbody>
                {#each candles as candle (candle.time)}
                  <tr>
                    <th scope="row">{marketTime(candle.time)}</th>
                    <td>{price.format(candle.open)}</td><td>{price.format(candle.high)}</td>
                    <td>{price.format(candle.low)}</td><td>{price.format(candle.close)}</td>
                    <td>{quantity.format(candle.volume)}</td>
                  </tr>
                {/each}
              </tbody>
            </table>
          </div>
        </details>
      {:else}
        <p class="plot-message" role="status">This snapshot contains no candles to chart.</p>
      {/if}
    </section>
  {/if}
  {#if session && marketDataPage}
    {#if activeRevision}
      <button class="secondary" type="button" onclick={() => openSnapshot()}>Open the archived Infosys session</button>
    {/if}
    <SnapshotImport onImported={openSnapshot} onSessionExpired={expireSession} />
    <LiveRecorded onSessionExpired={expireSession} onStreamError={checkSession} />
  {/if}
</main>
{/if}
