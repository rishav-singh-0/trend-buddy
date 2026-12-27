<script lang="ts">
  import { tick } from 'svelte'

  let { label, options, value, display, searchable = false, onchange }: {
    label: string
    options: { value: string; label: string; detail?: string }[]
    value: string
    display?: string
    searchable?: boolean
    onchange: (value: string) => void
  } = $props()

  let picker: HTMLDetailsElement
  let trigger: HTMLElement
  let list: HTMLDivElement
  let search = $state<HTMLInputElement>()
  let filter = $state('')
  const visible = $derived(options.filter(option => option.label.includes(filter.trim())))

  function close(restoreFocus = false) {
    picker.open = false
    if (restoreFocus) trigger.focus()
  }

  async function opened() {
    if (!picker.open) return
    filter = ''
    await tick()
    if (!picker.open) return
    const selected = list.querySelector<HTMLButtonElement>('[aria-current]')
    list.scrollTop = selected ? selected.offsetTop - (list.clientHeight - selected.offsetHeight) / 2 : 0
    const focusTarget = search ?? selected ?? list.querySelector('button')
    focusTarget?.focus({ preventScroll: true })
  }

  function handleKey(event: KeyboardEvent) {
    if (!picker.open || !(event.target instanceof Node) || !picker.contains(event.target)) return
    if (event.key === 'Escape') {
      event.preventDefault()
      close(true)
      return
    }
    const choices = [...list.querySelectorAll('button')]
    const index = choices.findIndex(choice => choice === event.target)
    if (event.key === 'Enter' && event.target === search) {
      event.preventDefault()
      if (choices.length === 1) choices[0].click()
      else choices[0]?.focus()
    } else if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      event.preventDefault()
      const next = event.key === 'ArrowDown' ? choices[index + 1] : choices[index - 1] ?? search
      next?.focus()
    }
  }
</script>

<svelte:window onkeydown={handleKey} onpointerdown={event => {
  if (picker.open && event.target instanceof Node && !picker.contains(event.target)) close()
}} />

<details class="setup-picker" bind:this={picker} ontoggle={opened}
  onfocusout={event => {
    if (event.relatedTarget instanceof Node && !picker.contains(event.relatedTarget)) close()
  }}>
  <summary bind:this={trigger} aria-label={label + ': ' + (display ?? options.find(option => option.value === value)?.label ?? 'Saved tariff unavailable')}>
    {display ?? options.find(option => option.value === value)?.label ?? 'Saved tariff unavailable'}
  </summary>
  <div class="setup-choice-popover">
    {#if searchable}
      <input bind:this={search} bind:value={filter} type="search" inputmode="numeric" maxlength="4"
        aria-label="Find year" placeholder="Find year" oninput={() => { list.scrollTop = 0 }} />
    {/if}
    <div class="setup-choice-list" role="group" aria-label={label} bind:this={list}>
      {#each visible as option (option.value)}
        <button type="button" aria-current={value === option.value ? 'true' : undefined} onclick={() => {
          onchange(option.value)
          close(true)
        }}>
          <span>{option.label}{#if option.detail}<small>{option.detail}</small>{/if}</span>
        </button>
      {:else}
        <p role="status">No matching years</p>
      {/each}
    </div>
  </div>
</details>
