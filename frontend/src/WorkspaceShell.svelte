<script lang="ts">
  import { onMount, type Snippet } from 'svelte'
  import type { ProviderSettings } from './provider-settings'
  import WorkspaceIcons from './WorkspaceIcons.svelte'
  import { needsFeedReview, type FeedStatus, type RunStatus } from './paper-runs'

  let { page, section, authenticated, onSignedOut, account, children }: {
    page: string
    section: string
    authenticated: boolean
    onSignedOut: () => void
    account: Snippet
    children: Snippet<[ProviderSettings | null | undefined]>
  } = $props()

  const navigation = [
    { name: 'Dashboard', href: '/', icon: 'dashboard' },
    { name: 'Portfolio', href: '/portfolio', icon: 'portfolio' },
    { name: 'Strategies', href: '/strategies', icon: 'strategies' },
    { name: 'Backtests', href: '/backtests', icon: 'backtests' },
    { name: 'Deploy', href: '/deploy', icon: 'paper' },
    { name: 'Market Data', href: '/market-data', icon: 'market-data' },
  ]
  const themeKey = 'trend-buddy-theme'
  const sidebarKey = 'trend-buddy-content:sidebar'
  const alertsKey = 'trend-buddy-paper-alerts'
  const media = matchMedia('(prefers-color-scheme: dark)')
  type Theme = 'system' | 'light' | 'dark'
  type AlertRun = { id: number; status: RunStatus; feedStatus: FeedStatus; orders: { id: number; status: string }[] }
  type Menu = 'notifications' | 'settings'
  type Broker = 'connected' | 'disconnected' | 'unconfigured' | 'unavailable' | 'loading'
  let theme = $state<Theme>('system')
  let systemDark = $state(media.matches)
  let dark = $derived(theme === 'system' ? systemDark : theme === 'dark')
  let collapsed = $state(false)
  let menu = $state<Menu>()
  let tools = $state<HTMLDivElement>()
  let notifications = $state<HTMLButtonElement>()
  let settings = $state<HTMLButtonElement>()
  let alerts = $state<AlertRun[]>([])
  let alertsLoaded = $state(false)
  let alertError = $state(false)
  let seen = $state<string[]>([])
  let broker = $state<Broker>('loading')
  let brokerError = $state('')
  let brokerBusy = $state(false)
  let confirmedProviders = $state.raw<ProviderSettings | null>()
  let providers = $state<ProviderSettings>()
  let providerNotice = $state('')
  let providerBusy = $state(false)

  async function loadProviders(signal?: AbortSignal) {
    try {
      const response = await fetch('/api/settings/providers', { signal, cache: 'no-store' })
      if (response.status === 401) onSignedOut()
      if (!response.ok) throw new Error()
      const saved: ProviderSettings = await response.json()
      if (signal?.aborted) return
      confirmedProviders = saved
      providers = { ...saved }
      providerNotice = ''
    } catch {
      if (!signal?.aborted) {
        confirmedProviders = null
        providerNotice = 'Could not load provider settings.'
      }
    }
  }

  async function saveProviders(event: SubmitEvent) {
    event.preventDefault()
    if (!providers || providerBusy) return
    providerBusy = true
    providerNotice = ''
    try {
      const response = await fetch('/api/settings/providers', {
        method: 'PUT', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(providers),
      })
      if (response.status === 401) onSignedOut()
      if (!response.ok) throw new Error()
      const saved: ProviderSettings = await response.json()
      confirmedProviders = saved
      providers = { ...saved }
      providerNotice = 'Provider settings saved.'
    } catch {
      providerNotice = 'Could not save provider settings.'
    } finally {
      providerBusy = false
    }
  }

  function openProviderSettings() {
    menu = 'settings'
    settings?.focus()
  }
  const liveMode = new URLSearchParams(location.search).get('mode') === 'live'
  let live = $derived(section === 'Deploy' && liveMode)

  const alertKey = (run: AlertRun) => `${run.id}:${run.feedStatus}:${run.orders.at(-1)?.id ?? ''}`
  let unread = $derived(alerts.filter(run => !seen.includes(alertKey(run))).length)

  function readPreference(key: string) {
    try { return localStorage.getItem(key) } catch { return null }
  }
  function save(key: string, value: string) {
    try { localStorage.setItem(key, value) } catch { /* Keep the in-memory preference. */ }
  }
  function loadPreferences() {
    const stored = readPreference(themeKey)
    theme = stored === 'light' || stored === 'dark' ? stored : 'system'
    collapsed = readPreference(sidebarKey) === 'true'
    try {
      const stored: unknown = JSON.parse(readPreference(alertsKey) ?? '[]')
      if (Array.isArray(stored)) seen = stored.filter((key): key is string => typeof key === 'string')
    } catch { /* Ignore an invalid saved preference. */ }
  }
  onMount(() => {
    loadPreferences()
    window.addEventListener('open-provider-settings', openProviderSettings)
    const syncMedia = () => { systemDark = media.matches }
    media.addEventListener('change', syncMedia)
    window.addEventListener('storage', loadPreferences)
    return () => {
      media.removeEventListener('change', syncMedia)
      window.removeEventListener('storage', loadPreferences)
      window.removeEventListener('open-provider-settings', openProviderSettings)
    }
  })
  $effect(() => {
    document.documentElement.dataset.theme = dark ? 'dark' : 'light'
  })
  $effect(() => {
    if (!authenticated) return
    const request = new AbortController()
    void loadBroker(request.signal)
    void loadProviders(request.signal)
    void loadAlerts(request.signal)
    return () => request.abort()
  })

  async function loadBroker(signal?: AbortSignal) {
    broker = 'loading'
    try {
      const response = await fetch('/api/broker/zerodha', { signal, cache: 'no-store' })
      if (response.status === 401) onSignedOut()
      if (!response.ok) throw new Error()
      const { status } = await response.json()
      if (!signal?.aborted) broker = status
    } catch {
      if (!signal?.aborted) broker = 'unavailable'
    }
  }

  async function loadAlerts(signal?: AbortSignal) {
    alertError = false
    try {
      const response = await fetch('/api/paper-runs', { signal, cache: 'no-store' })
      if (response.status === 401) onSignedOut()
      if (!response.ok) throw new Error()
      const { runs }: { runs: AlertRun[] } = await response.json()
      if (signal?.aborted) return
      alerts = runs.filter(run => needsFeedReview(run) || run.status === 'closing' && run.feedStatus === 'exhausted')
      alertsLoaded = true
    } catch {
      if (!signal?.aborted) alertError = true
    }
  }

  async function changeBroker() {
    brokerBusy = true
    brokerError = ''
    try {
      const connected = broker === 'connected'
      const response = await fetch(connected ? '/api/broker/zerodha' : '/api/broker/zerodha/connect', {
        method: connected ? 'DELETE' : 'POST',
      })
      if (response.status === 401) onSignedOut()
      if (!response.ok) throw new Error()
      if (connected) location.reload()
      else location.assign((await response.json()).url)
    } catch {
      brokerError = 'Could not update the broker connection. Try again.'
    } finally {
      brokerBusy = false
    }
  }

  function markRead() {
    seen = alerts.map(alertKey)
    save(alertsKey, JSON.stringify(seen))
  }

  function outside(event: PointerEvent) {
    if (menu && !tools?.contains(event.target as Node)) menu = undefined
  }
  function dismiss(event: KeyboardEvent) {
    if (event.key !== 'Escape' || !menu) return
    closeMenu()
  }
  function closeMenu() {
    const trigger = menu === 'settings' ? settings : notifications
    menu = undefined
    trigger?.focus()
  }
</script>

<svelte:window onpointerdown={outside} onkeydown={dismiss} />
<WorkspaceIcons />
<div class:rail-collapsed={collapsed}>
  <div class="app">
    <aside class="rail" aria-label="Workspace sidebar">
      <div class="rail-head">
        <a class="brand" href="/"><span class="brand-mark" aria-hidden="true">TB</span>Trend Buddy</a>
      </div>
      <nav id="workspace-nav" aria-label="Workspace navigation">
        {#if authenticated}
          {#each navigation as entry (entry.href)}
            <a class="nav-link" href={entry.href} title={entry.name} aria-current={section === entry.name ? 'page' : undefined}>
              <svg class="icon" aria-hidden="true"><use href={'#i-' + entry.icon} /></svg>
              <span class="nav-label">{entry.name}</span>
            </a>
          {/each}
        {/if}
      </nav>
      <div class="rail-bottom">
        <div class="rail-footer"><strong>NSE cash equity</strong></div>
        <button class="icon-button" type="button" aria-controls="workspace-nav" aria-expanded={!collapsed}
          aria-label={collapsed ? 'Expand sidebar' : 'Collapse sidebar'}
          onclick={() => { collapsed = !collapsed; save(sidebarKey, String(collapsed)) }}>
          <svg class="icon collapse-icon" aria-hidden="true"><use href="#i-collapse" /></svg>
        </button>
      </div>
    </aside>
    <div class="workspace-body">
      <header class="topbar">
        <span class="crumb">Workspace / <strong>{section}</strong></span>
        {#if authenticated}
          <div class="top-right">
            <div class="top-status" aria-label="Trading status">
              <span class="pill dot" class:paper={!live} class:amber={live}>{live ? 'Live market' : 'Paper mode'}</span>
              <span class="pill dot" class:broker-connected={broker === 'connected'} role="status">
                {broker === 'connected' ? 'Broker: Zerodha' : broker === 'loading' ? 'Checking broker…' : broker === 'unavailable' ? 'Broker status unavailable' : 'Broker disconnected'}
              </span>
            </div>
            <div class="top-tools" bind:this={tools}>
              <button bind:this={notifications} class="icon-button" type="button" aria-controls="notifications-dropdown"
                aria-expanded={menu === 'notifications'} aria-label={unread ? `Notifications, ${unread} unread` : 'Notifications'}
                onclick={() => { menu = menu === 'notifications' ? undefined : 'notifications' }}>
                <svg class="icon" aria-hidden="true"><use href="#i-bell" /></svg>
                {#if unread}<span class="unread" aria-hidden="true"></span>{/if}
              </button>
              <button bind:this={settings} class="icon-button" type="button" aria-controls="settings-dropdown"
                aria-expanded={menu === 'settings'} aria-label="Settings"
                onclick={() => { menu = menu === 'settings' ? undefined : 'settings' }}>
                <svg class="icon" aria-hidden="true"><use href="#i-settings" /></svg>
              </button>
              <section class="top-dropdown" id="notifications-dropdown" aria-labelledby="notifications-title" hidden={menu !== 'notifications'}>
                <header><h2 id="notifications-title">Notifications</h2>{#if unread}<span class="pill amber">{unread} unread</span>{/if}</header>
                {#each alerts as run (run.id)}
                  <div class="notice-item">
                    <strong>Paper run #{run.id} needs review</strong>
                    <p><a class="text-action" href={`/deploy/runs/${run.id}#paper-activity`}>Review run #{run.id}</a></p>
                    {#each run.orders.filter(order => order.status === 'pending') as order (order.id)}
                      <p><a class="text-action" href={`/deploy/runs/${run.id}#paper-order-${order.id}`}>Review order #{order.id}</a></p>
                    {/each}
                  </div>
                {:else}
                  <p role="status">{alertError ? 'Notifications are unavailable.' : alertsLoaded ? 'No notifications.' : 'Loading notifications…'}</p>
                {/each}
                <footer>
                  {#if alertError}<button class="text-action" type="button" onclick={() => loadAlerts()}>Retry</button>{/if}
                  {#if unread}<button class="text-action" type="button" onclick={markRead}>Mark all as read</button>{/if}
                </footer>
              </section>
              <section class="top-dropdown" id="settings-dropdown" aria-labelledby="settings-title" hidden={menu !== 'settings'}>
                <header><h2 id="settings-title">Settings</h2><button class="icon-button" type="button" aria-label="Close Settings" onclick={closeMenu}>×</button></header>
                <div class="settings-group">
                  <h3>Appearance</h3>
                <label class="theme-switch">
                  <span>Dark mode</span>
                  <input type="checkbox" role="switch" checked={dark} onchange={event => { theme = event.currentTarget.checked ? 'dark' : 'light'; save(themeKey, theme) }} />
                  <span class="theme-switch-track" aria-hidden="true"></span>
                </label>
                {#if theme !== 'system'}
                  <button class="text-action" type="button" onclick={() => { theme = 'system'; save(themeKey, theme) }}>Use system appearance</button>
                {/if}
                </div>
                <form class="settings-group provider-settings" onsubmit={saveProviders}>
                  <h3>Data providers and execution</h3>
                  {#if providers}
                    <label>Live data provider
                      <select bind:value={providers.live} disabled={providerBusy}>
                        <option value="none">None</option>
                        <option value="upstox">Upstox</option>
                        <option value="zerodhaKiteCli">Zerodha Kite CLI</option>
                        <option value="zerodha" disabled>Zerodha · not available for paper</option>
                      </select>
                    </label>
                    {#if providers.live === 'upstox'}<p>Upstox uses the access token configured on the server.</p>{/if}
                    <label>Historical data provider (backtests)
                      <select bind:value={providers.historical} disabled={providerBusy}>
                        <option value="assigned">Assigned imports</option>
                        <option value="zerodha">Zerodha</option>
                        <option value="zerodhaKiteCli">Zerodha Kite CLI</option>
                        <option value="upstox">Upstox</option>
                        <option value="yfinance">yfinance</option>
                      </select>
                    </label>
                    <label>Execution broker
                      <select bind:value={providers.broker} disabled={providerBusy}>
                        <option value="none">None</option>
                        <option value="zerodha">Zerodha</option>
                        <option value="zerodhaKiteCli">Zerodha Kite CLI</option>
                      </select>
                    </label>
                    {#if [providers.live, providers.historical, providers.broker].includes('zerodhaKiteCli')}
                      <p>Sign in where Trend Buddy runs: <code>docker compose exec app kite auth login</code> for Docker, or <code>kite auth login</code> for a native backend.</p>
                    {/if}
                    <label class="choice-row"><input type="checkbox" bind:checked={providers.yfinanceFallback} disabled={providerBusy}> Allow yfinance fallback for unavailable candle data</label>
                    <button class="action" type="submit" disabled={providerBusy}>Save providers</button>
                  {:else if providerNotice}
                    <button class="text-action" type="button" onclick={() => loadProviders()}>Retry provider settings</button>
                  {/if}
                  {#if providerNotice}<p role="status">{providerNotice}</p>{/if}
                </form>
                <div class="settings-group">
                  <h3>Broker connection</h3>
                  {#if broker === 'connected' || broker === 'disconnected'}
                    <button class="action" type="button" disabled={brokerBusy} onclick={changeBroker}>{broker === 'connected' ? 'Disconnect Zerodha' : 'Connect Zerodha'}</button>
                  {:else if broker === 'unconfigured'}
                    <p>The Zerodha API connection is not configured.</p>
                  {:else if broker === 'unavailable'}
                    <button class="text-action" type="button" onclick={() => loadBroker()}>Retry broker status</button>
                  {/if}
                  {#if brokerError}<p role="alert">{brokerError}</p>{/if}
                </div>
                {@render account()}
              </section>
            </div>
          </div>
        {/if}
      </header>
      <main class="content workspace-content" id="workspace-main" aria-label={page}>
        {@render children(confirmedProviders)}
      </main>
    </div>
  </div>
</div>

<style>
  .settings-group { display:grid; gap:8px; border-top:1px solid var(--border); padding-block:12px; }
  .settings-group h3, .provider-settings label { font-size:13px; font-weight:650; }
  .provider-settings label:has(select) { display:grid; gap:4px; min-width:0; }
  .provider-settings button { justify-self: start; }
  .workspace-body { min-width: 0; }
  .workspace-content { display: grid; grid-template-columns: minmax(0, 1fr); gap: 14px; align-content: start; }
  .workspace-content > :global(*) { grid-column: 1 / -1; }
  .top-dropdown .notice-item { margin-bottom: 8px; }
</style>
