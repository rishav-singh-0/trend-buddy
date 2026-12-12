<script lang="ts">
  import { onMount, tick } from 'svelte'
  import BacktestHistory from './BacktestHistory.svelte'
  import Dashboard from './Dashboard.svelte'
  import Strategies from './Strategies.svelte'
  import CandleChart from './CandleChart.svelte'
  import LiveRecorded from './LiveRecorded.svelte'
  import PaperPanel from './PaperPanel.svelte'
  import ReplayComparison from './ReplayComparison.svelte'
  import ReplayPanel from './ReplayPanel.svelte'
  import SnapshotImport from './SnapshotImport.svelte'
  import SnapshotCatalog from './SnapshotCatalog.svelte'
  import { loadSnapshot, loadWorkspaceExample, workspaceExamplePath, replaySelectionIssue, marketDate, marketDateRange, marketTime, type Snapshot, type SnapshotState, type WorkspaceExample } from './market-data'

  let state = $state<SnapshotState>({ kind: 'loading' })
  type Session = { mode: 'local' | 'github'; user: { login: string } | null }
  let session = $state<Session>()
  let sessionError = $state(false)
  let signingIn = $state(false)
  let signingOut = $state(false)
  let signOutError = $state(false)
  const url = new URL(window.location.href)
  const query = url.searchParams
  if (url.pathname === '/' && query.has('revision')) {
    url.pathname = '/market-data'
    window.history.replaceState(window.history.state, '', url)
  }
  const path = url.pathname.replace(/\/$/, '') || '/'
  const dashboardPage = path === '/'
  const strategiesPage = path === '/strategies' || path.startsWith('/strategies/')
  const historyPage = path === '/backtests'
  const setupPage = path === '/backtests/setup'
  const replayPage = path === '/replay'
  const comparisonPage = path === '/compare'
  const paperPage = path === '/paper' || path.startsWith('/paper/')
  const marketDataPage = path === '/market-data'
  const page = dashboardPage ? 'Dashboard' : strategiesPage ? 'Strategies' : historyPage ? 'Backtests'
    : setupPage ? 'Backtest setup' : replayPage ? 'Replay' : comparisonPage ? 'Compare backtests'
    : paperPage ? 'Paper' : marketDataPage ? 'Market Data' : 'Page unavailable'
  const navigation = [
    { href: '/', label: 'Dashboard', active: dashboardPage },
    { href: '/strategies', label: 'Strategies', active: strategiesPage },
    { href: '/backtests', label: 'Backtests', active: historyPage || setupPage || replayPage || comparisonPage },
    { href: '/market-data', label: 'Market Data', active: marketDataPage },
    { href: '/paper', label: 'Paper', active: paperPage },
  ]
  const setupDraft = new URLSearchParams(query.get('setupDraft') ?? '')
  for (const key of ['fast', 'slow', 'run']) {
    const value = query.get(key)
    if (value !== null && !setupDraft.has(key)) setupDraft.set(key, value)
  }
  const setupReturn = query.get('return') === 'backtest-setup'
    ? `/backtests/setup${setupDraft.size ? `?${setupDraft}` : ''}`
    : undefined
  const authError = query.get('auth_error')
  const callbackMessage = authError === 'denied'
    ? 'This GitHub account does not have access. Try again with your approved account.'
    : authError === 'github' ? 'GitHub sign-in could not finish. Try again.' : ''
  let sessionRequest: AbortController | undefined
  let request: AbortController | undefined
  const requestedRevision = query.get('revision')
  let example = $state<WorkspaceExample>()
  let importedRevision = $state<string>()
  let savingExample = $state(false)
  let exampleError = $state('')
  let exampleSaved = $state('')
  let exampleRequest: AbortController | undefined
  let activeRevision = $state(requestedRevision ?? undefined)
  let activeSessionDate = $state(query.get('sessionDate') || undefined)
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
    exampleRequest?.abort()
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
      const preferred = await loadWorkspaceExample(signal, expireSession)
      if (signal.aborted) return
      example = preferred
      const revision = activeRevision ?? preferred.revision
      const date = activeSessionDate ?? (revision === preferred.revision ? preferred.sessionDate : undefined)
      const result = await loadSnapshot(signal, revision, date)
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

  function useForBacktest(snapshot: Snapshot) {
    const search = new URLSearchParams(setupDraft)
    search.set('symbol', snapshot.symbol)
    search.set('sessionDate', snapshot.sessionDate)
    search.set('revision', snapshot.revision)
    search.delete('endSessionDate')
    search.delete('stock')
    return `/backtests/setup?${search}`
  }

  function openSelection(revision?: string, sessionDate?: string) {
    exampleError = ''
    exampleSaved = ''
    activeRevision = revision
    activeSessionDate = sessionDate
    const url = new URL(window.location.href)
    if (activeSessionDate) url.searchParams.set('sessionDate', activeSessionDate)
    else url.searchParams.delete('sessionDate')
    if (activeRevision) url.searchParams.set('revision', activeRevision)
    else url.searchParams.delete('revision')
    window.history.replaceState(null, '', url)
  }

  async function reviewSnapshot(revision?: string, sessionDate?: string) {
    openSelection(revision, sessionDate)
    await refresh()
    if (activeRevision !== revision || activeSessionDate !== sessionDate) return
    await tick()
    document.getElementById(state.kind === 'ready' ? 'snapshot-title' : 'snapshot-status')?.focus()
  }

  function openImported(snapshot: Snapshot) {
    request?.abort()
    importedRevision = snapshot.revision
    openSelection(snapshot.revision, snapshot.sessionDate)
    state = { kind: 'ready', snapshot }
  }

  async function saveExample(event: SubmitEvent, snapshot: Snapshot) {
    event.preventDefault()
    if (savingExample || (!snapshot.range && replaySelectionIssue(snapshot))) return
    const form = new FormData(event.currentTarget as HTMLFormElement)
    const strategy = form.get('strategy')
    const { symbol, revision, sessionDate } = snapshot
    const endSessionDate = form.get('endSessionDate') || undefined
    exampleError = ''
    exampleSaved = ''
    savingExample = true
    exampleRequest = new AbortController()
    const { signal } = exampleRequest
    try {
      const response = await fetch(workspaceExamplePath, {
        method: 'PUT',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ strategy, symbol, revision, sessionDate, endSessionDate }),
        signal,
      })
      if (response.status === 401) {
        expireSession()
        return
      }
      const result = await response.json()
      if (signal.aborted) return
      if (!response.ok) throw new Error(result.error)
      example = result
      exampleSaved = `${symbol} · ${marketDateRange(result.sessionDate, result.endSessionDate)} is now the workspace example.`
    } catch (error) {
      if (!signal.aborted) exampleError = error instanceof Error ? error.message : 'The example could not be saved.'
    } finally {
      if (!signal.aborted) savingExample = false
    }
  }

  onMount(() => {
    void initialize()
    const restoreSignIn = () => { signingIn = false }
    window.addEventListener('pageshow', restoreSignIn)
    return () => {
      window.removeEventListener('pageshow', restoreSignIn)
      sessionRequest?.abort()
      request?.abort()
      exampleRequest?.abort()
    }
  })
</script>

<svelte:head>
  <title>{session?.mode === 'github' && !session.user ? 'Sign in' : page} | Trend Buddy</title>
</svelte:head>

{#snippet brand()}
  <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><rect x="1" y="1" width="22" height="22" rx="5"/><path d="m5 15 5-5 3 3 6-6"/></svg>
  Trend Buddy
{/snippet}

{#snippet accountControls()}
  {#if session?.mode === 'github' && session.user}
    <div class="account">
      <span class="muted">{session.user.login}</span>
      <button class="secondary" type="button" disabled={signingOut} onclick={signOut}>
        {signingOut ? 'Signing out…' : 'Sign out'}
      </button>
    </div>
  {/if}
{/snippet}

{#if session?.mode === 'github' && !session.user}
  <main class="signin">
    <section class="panel signin-card" aria-labelledby="signin-title">
      <div class="signin-brand">
        {@render brand()}
      </div>
      <h1 id="signin-title">Sign in</h1>
      <p class="muted">Use your approved GitHub account to open this private workspace.</p>
      <form action="/auth/github" method="get" onsubmit={() => { signingIn = true }}>
        <button class="button" type="submit" disabled={signingIn}>{signingIn ? 'Signing in…' : 'Sign in with GitHub'}</button>
      </form>
      {#if callbackMessage}
        <p class="warning" role="status">{callbackMessage}</p>
      {/if}
    </section>
  </main>
{:else}
<div class="workspace-layout" class:standalone-layout={replayPage}>
  {#if !replayPage}
    <aside class="workspace-sidebar">
      <a class="workspace-brand" href="/">{@render brand()}</a>
      {#if session}
        <nav class="workspace-nav" aria-label="Workspace">
          {#each navigation as entry (entry.href)}
            <a href={entry.href} aria-current={entry.active ? 'page' : undefined}>{entry.label}</a>
          {/each}
        </nav>
      {/if}
      {@render accountControls()}
    </aside>
  {/if}

  <main class="workspace" id="workspace-main">
    {#if !session || dashboardPage || marketDataPage || setupPage || page === 'Page unavailable'}
      <header class="page-heading" class:dashboard-heading={dashboardPage}>
        {#if setupPage && session}
          <div><a class="setup-back" href="/strategies/infosys-sma-cross-v1">Strategy detail</a><h1>{page}</h1></div>
        {:else}
          <h1>{page}</h1>
        {/if}
        {#if session && marketDataPage && setupReturn}
          <a class="button secondary" href={setupReturn}>Return to backtest setup</a>
        {/if}
      </header>
    {/if}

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
    {:else if dashboardPage}
      <Dashboard onSignedOut={expireSession} />
    {:else if strategiesPage}
      <Strategies onSignedOut={expireSession} />
    {:else if historyPage}
      <BacktestHistory onSignedOut={expireSession} />
    {:else if replayPage || setupPage}
      <ReplayPanel mode={setupPage ? 'setup' : 'inspector'} onSignedOut={expireSession} onCheckSession={checkSession} />
    {:else if comparisonPage}
      <ReplayComparison onSignedOut={expireSession} />
    {:else if paperPage}
      <PaperPanel onSignedOut={expireSession} />
    {:else if !marketDataPage}
      <p class="panel notice">Open an available page from the workspace navigation.</p>
    {:else}
      <SnapshotCatalog {example} {importedRevision} onOpen={reviewSnapshot} onSignedOut={expireSession} />
      <SnapshotImport onImported={openImported} onSessionExpired={expireSession} />
      <details class="panel notice">
        <summary>Open a snapshot by revision</summary>
        <form action="/market-data">
          {#if setupReturn}<input type="hidden" name="return" value="backtest-setup" />{/if}
          {#if setupDraft.size}<input type="hidden" name="setupDraft" value={setupDraft.toString()} />{/if}
          <label>Snapshot revision <input name="revision" required pattern="[0-9a-fA-F]{64}" value={activeRevision ?? ''} /></label>
          <label>Market session <input name="sessionDate" type="date" value={activeSessionDate ?? ''} /></label>
          <button type="submit" class="secondary">Open snapshot</button>
        </form>
      </details>
      {#if state.kind === 'loading' || state.kind === 'signed-out'}
        <section class="panel notice" aria-label="Market data snapshot">
          <p role="status">Loading the snapshot…</p>
        </section>
      {:else if state.kind === 'unavailable' || state.kind === 'error'}
        <section class="panel notice" aria-labelledby="snapshot-status">
          <div role={state.kind === 'error' ? 'alert' : 'status'}>
            <h2 id="snapshot-status" tabindex="-1">{state.kind === 'error' ? 'Snapshot could not load' : 'Snapshot unavailable'}</h2>
            <p>{state.kind === 'error' ? 'The snapshot could not be loaded. Check the revision and session date.' : state.reason}</p>
          </div>
          <button type="button" onclick={refresh}>Retry</button>
        </section>
      {:else}
        {@const snapshot = state.snapshot}
        {@const candles = snapshot.candles}
        {@const first = candles[0]}
        {@const last = candles[candles.length - 1]}
        {@const missing = snapshot.expectedCount - snapshot.observedCount}
        {@const gaps = snapshot.gaps}

        <section class="panel" aria-labelledby="snapshot-title">
          <header class="panel-heading">
            <h2 id="snapshot-title" tabindex="-1">{snapshot.symbol === 'INFY' ? 'Infosys' : snapshot.symbol} <span class="instrument-symbol">{snapshot.symbol === 'INFY' ? '· INFY' : ''}</span></h2>
            <span class="muted">{snapshot.venue} · {marketDate(snapshot.sessionDate)}</span>
            {#if snapshot.range || !replaySelectionIssue(snapshot)}
              <a class="button secondary" href={useForBacktest(snapshot)}>Use for backtest</a>
            {/if}
          </header>
          <dl class="snapshot-meta">
            <div><dt>Source</dt><dd>{snapshot.source}</dd></div>
            <div><dt>Interval</dt><dd>1 minute</dd></div>
            {#if snapshot.range}
              {@const firstDay = snapshot.range.days[0]}
              {@const lastDay = snapshot.range.days.at(-1)}
              {@const closedDates = snapshot.range.days.filter((day) => day.startsAt === null)}
              <div class="revision">
                <dt>Calendar source</dt>
                <dd>{snapshot.range.calendarSource ? `Declared on import · ${snapshot.range.calendarSource}` : 'Bundled NSE cash-market calendar'}</dd>
              </div>
              <div class="revision"><dt>Calendar ID</dt><dd><code>{snapshot.range.calendarId}</code></dd></div>
              {#if firstDay && lastDay}
                <div><dt>Revision dates</dt><dd>{marketDate(firstDay.sessionDate)} to {marketDate(lastDay.sessionDate)}</dd></div>
              {/if}
              {#if closedDates.length}
                <div><dt>Closures in this revision</dt><dd>{closedDates.map((day) => marketDate(day.sessionDate)).join(', ')}</dd></div>
              {/if}
            {/if}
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
                <summary class="warning">{quantity.format(missing)} missing candles · {gaps.length} {gaps.length === 1 ? 'gap' : 'gaps'}</summary>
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
          {#if snapshot.range || !replaySelectionIssue(snapshot)}
            {@const matchingStart = example?.symbol === snapshot.symbol && example.revision === snapshot.revision && example.sessionDate === snapshot.sessionDate}
            {#if snapshot.range || !matchingStart}
              <form class="coverage example-confirmation" onsubmit={(event) => saveExample(event, snapshot)}>
                <label>Strategy version
                  <select name="strategy">
                    <option value="infosys-sma-cross-v1">Moving-average crossover · infosys-sma-cross-v1</option>
                  </select>
                </label>
                {#if snapshot.range}
                  <p>First session · {marketDate(snapshot.sessionDate)}</p>
                  {#key `${snapshot.revision}:${snapshot.sessionDate}`}
                    <label>Last session
                      <select name="endSessionDate" value={matchingStart ? example?.endSessionDate ?? '' : ''}>
                        <option value="">{marketDate(snapshot.sessionDate)}</option>
                        {#each snapshot.range.days.filter((day) => day.startsAt && day.sessionDate > snapshot.sessionDate) as day (day.sessionDate)}
                          <option value={day.sessionDate}>{marketDate(day.sessionDate)}</option>
                        {/each}
                      </select>
                    </label>
                  {/key}
                {/if}
                <button type="submit" disabled={savingExample}>
                  {savingExample ? 'Saving example…' : 'Save as workspace example'}
                </button>
              </form>
            {/if}
            {#if exampleSaved || (matchingStart && !snapshot.range)}
              <p class="coverage" role="status">{exampleSaved || 'This session is the workspace example.'}</p>
            {/if}
            {#if exampleError}<p class="coverage warning" role="alert">{exampleError}</p>{/if}
          {/if}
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
      {#if activeRevision}
        <button class="secondary" type="button" onclick={() => reviewSnapshot()}>Open the workspace example</button>
      {/if}
      <LiveRecorded onSessionExpired={expireSession} onStreamError={checkSession} />
    {/if}
    {#if replayPage && session}
      <footer class="replay-footer">
        <nav aria-label="Workspace">
          <a href="/">Dashboard</a>
          <a href="/backtests">Backtests</a>
        </nav>
        {@render accountControls()}
      </footer>
    {/if}
  </main>
</div>
{/if}

<style>
  .example-confirmation { display: flex; align-items: end; flex-wrap: wrap; gap: 12px; padding-block: 12px; }
  .example-confirmation label { display: grid; gap: 4px; max-width: 100%; }
  .example-confirmation select { font: inherit; min-height: 42px; max-width: 100%; }
</style>
