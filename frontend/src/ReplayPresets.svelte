<script lang="ts">
  import { onMount } from 'svelte'

  type Lookbacks = { fastPeriod: number; slowPeriod: number }
  type Preset = Lookbacks & { name: string }
  type Presets = { strategy: string; presets: Preset[] }

  let {
    fastPeriod,
    slowPeriod,
    onSelect,
    onSignedOut,
    initialPresets,
    initialPreset,
    showVersion = true,
  }: {
    fastPeriod?: number
    slowPeriod?: number
    onSelect: (preset: Lookbacks) => void
    onSignedOut?: () => void
    initialPresets?: Presets
    initialPreset?: string
    showVersion?: boolean
  } = $props()

  const endpoint = '/api/strategies/sma/presets'
  let strategy = $state('')
  let presets = $state<Preset[]>([])
  let selected = $state('Defaults')
  let name = $state('')
  let saving = $state(false)
  let loading = $state(true)
  let error = $state('')
  let status = $state('')
  let draft = $state<Lookbacks>()

  let chosen = $derived(presets.find((preset) => preset.name === selected))
  let active = $derived(chosen?.fastPeriod === fastPeriod && chosen?.slowPeriod === slowPeriod ? chosen : undefined)

  async function handleError(response: Response, fallback: string) {
    if (response.status === 401) {
      onSignedOut?.()
      return 'Your session expired. Sign in again to manage presets.'
    }
    const body = await response.json().catch(() => undefined) as { error?: string } | undefined
    return body?.error ?? fallback
  }

  async function load(signal: AbortSignal) {
    try {
      const response = await fetch(endpoint, { signal })
      if (!response.ok) throw new Error(await handleError(response, 'Could not load presets'))
      const result: Presets = await response.json()
      if (!signal.aborted) setPresets(result)
    } catch (failure) {
      if (!signal.aborted) error = failure instanceof Error ? failure.message : 'Could not load presets'
    } finally {
      loading = false
    }
  }

  function setPresets(result: Presets) {
    strategy = result.strategy
    presets = result.presets
    if (initialPreset) usePreset(initialPreset)
  }

  onMount(() => {
    if (initialPresets) {
      setPresets(initialPresets)
      loading = false
      return
    }
    const request = new AbortController()
    void load(request.signal)
    return () => request.abort()
  })

  function usePreset(name: string) {
    const preset = presets.find((entry) => entry.name === name)
    if (!preset) return
    selected = preset.name
    status = ''
    onSelect(preset)
  }

  function saveDraft(lookbacks?: Lookbacks) {
    error = ''
    status = ''
    const fast = lookbacks?.fastPeriod ?? fastPeriod
    const slow = lookbacks?.slowPeriod ?? slowPeriod
    if (fast === undefined || slow === undefined || !Number.isInteger(fast) || !Number.isInteger(slow)
        || fast < 1 || fast >= slow || slow > 375) {
      error = 'Lookbacks must satisfy 0 < fast < slow ≤ 375 minutes.'
      return
    }
    name = ''
    draft = { fastPeriod: fast, slowPeriod: slow }
  }

  async function save(event: SubmitEvent) {
    event.preventDefault()
    if (!draft || !name.trim() || saving) return
    saving = true
    error = ''
    try {
      const response = await fetch(endpoint, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ name, ...draft }),
      })
      if (!response.ok) throw new Error(await handleError(response, 'Could not save preset'))
      const preset: Preset = await response.json()
      presets = [...presets, preset]
      selected = preset.name
      status = `Saved ${preset.name}.`
      draft = undefined
    } catch (failure) {
      error = failure instanceof Error ? failure.message : 'Could not save preset'
    } finally {
      saving = false
    }
  }
</script>

<div class="presets">
  {#if loading}
    <p role="status">Loading strategy presets…</p>
  {:else if strategy}
    <div class="fields">
      {#if showVersion}
        <label>
          Compiled strategy version
          <select value={strategy}>
            <option value={strategy}>SMA crossover · {strategy}</option>
          </select>
        </label>
      {/if}
      <label>
        Preset
        <select value={active?.name ?? ''} onchange={(event) => usePreset(event.currentTarget.value)}>
          <option value="" disabled>Custom lookbacks</option>
          {#each presets as preset (preset.name)}
            <option value={preset.name}>{preset.name}</option>
          {/each}
        </select>
      </label>
    </div>
    <div class="actions">
      <button type="button" class="secondary" onclick={() => usePreset('Defaults')}>Restore defaults</button>
      <button type="button" class="secondary" disabled={saving} onclick={() => saveDraft()}>Save as preset</button>
      <button type="button" class="secondary" disabled={saving || !active} onclick={() => saveDraft(active)}>Duplicate preset</button>
    </div>
    {#if draft}
      <form class="actions" onsubmit={save}>
        <label>Preset name <input type="text" required maxlength="80" bind:value={name} /></label>
        <button type="submit" disabled={saving || !name.trim()}>{saving ? 'Saving…' : 'Save preset'}</button>
        <button type="button" class="secondary" disabled={saving} onclick={() => { draft = undefined; error = '' }}>Cancel</button>
      </form>
    {/if}
  {/if}
  {#if error}<p class="warning" role="alert">{error}</p>{/if}
  {#if status}<p role="status">{status}</p>{/if}
</div>

<style>
  .presets, label { display: grid; gap: 8px; }
  label { font-size: 13px; font-weight: 650; }
  .fields, .actions { display: flex; flex-wrap: wrap; align-items: end; gap: 10px; }
  select, input {
    width: 100%;
    min-height: 42px;
    padding: 6px 9px;
    border: 1px solid var(--line);
    border-radius: 6px;
    background: var(--panel);
    color: inherit;
    font: inherit;
  }
  p { margin: 0; }
</style>
