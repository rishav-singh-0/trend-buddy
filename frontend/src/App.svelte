<script lang="ts">
  import { onMount } from 'svelte'
  import WorkspaceShell from './WorkspaceShell.svelte'
  import Backtests from './Backtests.svelte'
  import BacktestSetup from './BacktestSetup.svelte'
  import Dashboard from './Dashboard.svelte'
  import Holdings from './Holdings.svelte'
  import MarketData from './MarketData.svelte'
  import PaperPanel from './PaperPanel.svelte'
  import Strategies from './Strategies.svelte'

  type Session = { mode: 'local' | 'github'; user: { login: string } | null }
  let session = $state<Session>()
  let sessionError = $state(false)
  let signingIn = $state(false)
  let signingOut = $state(false)
  let signOutError = $state(false)
  const query = new URLSearchParams(location.search)
  const path = location.pathname.replace(/\/$/, '') || '/'
  const dashboard = path === '/'
  const portfolio = path === '/portfolio'
  const strategies = path === '/strategies' || path.startsWith('/strategies/')
  const marketData = path === '/market-data'
  const backtests = path === '/backtests' || path === '/backtests/stats'
  const setup = path === '/backtests/setup'
  const deploy = /^\/(deploy|paper)(?:\/|$)/.test(path)
  const section = dashboard ? 'Dashboard' : portfolio ? 'Portfolio' : strategies ? 'Strategies'
    : marketData ? 'Market Data' : backtests || setup ? 'Backtests' : deploy ? 'Deploy' : 'Page unavailable'
  const page = setup ? 'Backtest setup' : path === '/backtests/stats' ? 'Backtest stats' : section
  const authError = query.get('auth_error')
  const callbackMessage = authError === 'denied'
    ? 'This GitHub account does not have access. Try again with your approved account.'
    : authError === 'github' ? 'GitHub sign-in could not finish. Try again.' : ''
  let sessionRequest: AbortController | undefined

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
    } catch {
      if (!signal.aborted) sessionError = true
    }
  }

  function expireSession() {
    if (session?.mode !== 'github') return
    session = { mode: 'github', user: null }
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

  onMount(() => {
    void initialize()
    const restoreSignIn = () => { signingIn = false }
    window.addEventListener('pageshow', restoreSignIn)
    return () => {
      window.removeEventListener('pageshow', restoreSignIn)
      sessionRequest?.abort()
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
    <section class="card signin-card" aria-labelledby="signin-title">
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
  <WorkspaceShell {page} {section} authenticated={!!session} onSignedOut={expireSession} account={accountControls}>
    {#snippet children(providers)}
      {#if signOutError}<p class="card warning" role="alert">Could not sign out. Try again.</p>{/if}
      {#if !session}
        <section class="card" aria-label="Workspace access">
          {#if sessionError}
            <p role="alert">Could not check workspace access.</p>
            <button class="action" type="button" onclick={initialize}>Retry</button>
          {:else}
            <p role="status">Checking workspace access…</p>
          {/if}
        </section>
      {:else if dashboard}
        <Dashboard {providers} onSignedOut={expireSession} />
      {:else if portfolio}
        <h1>Portfolio</h1>
        <Holdings {providers} onSignedOut={expireSession} />
      {:else if strategies}
        <Strategies onSignedOut={expireSession} />
      {:else if marketData}
        <MarketData onSignedOut={expireSession} />
      {:else if setup}
        <BacktestSetup {providers} onSignedOut={expireSession} />
      {:else if backtests}
        <Backtests onSignedOut={expireSession} />
      {:else if deploy}
        <PaperPanel {providers} onSignedOut={expireSession} />
      {:else}
        <h1>Page unavailable</h1>
        <p>Open an available page from the workspace navigation.</p>
      {/if}
    {/snippet}
  </WorkspaceShell>
{/if}
