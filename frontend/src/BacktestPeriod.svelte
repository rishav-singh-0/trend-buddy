<script lang="ts">
  import SetupPicker from './SetupPicker.svelte'
  import { marketDate } from './market-data'

  let { from = $bindable(), to = $bindable() }: { from: string; to: string } = $props()

  const presets = [
    { label: '7 days', days: 7 },
    { label: '30 days', days: 30 },
    { label: '1 year', days: null },
  ]
  const today = new Intl.DateTimeFormat('en-CA', {
    timeZone: 'Asia/Kolkata', year: 'numeric', month: '2-digit', day: '2-digit',
  }).format(new Date())
  const iso = (date: Date) => date.toISOString().slice(0, 10)
  const utc = (value: string) => new Date(value + 'T12:00:00Z')
  const months = Array.from({ length: 12 }, (_, index) => ({
    value: String(index + 1).padStart(2, '0'),
    label: new Intl.DateTimeFormat('en-IN', { month: 'long', timeZone: 'UTC' }).format(Date.UTC(2000, index, 1)),
  }))
  const firstYear = $derived(Math.min(1900, Number(from.slice(0, 4)) || 1900, Number(to.slice(0, 4)) || 1900))
  const lastYear = $derived(Math.max(2100, Number(from.slice(0, 4)) || 2100, Number(to.slice(0, 4)) || 2100))
  const years = $derived(Array.from({ length: lastYear - firstYear + 1 }, (_, index) => {
    const value = String(firstYear + index).padStart(4, '0')
    return { value, label: value }
  }))
  let month = $state(today.slice(0, 7))
  let custom = $state(false)
  let choosingEnd = $state(false)
  const offset = $derived((utc(month + '-01').getUTCDay() + 6) % 7)
  const days = $derived.by(() => {
    const last = utc(month + '-01')
    last.setUTCMonth(last.getUTCMonth() + 1, 0)
    return Array.from({ length: last.getUTCDate() }, (_, index) => month + '-' + String(index + 1).padStart(2, '0'))
  })

  function presetStart(length: number | null) {
    const start = utc(today)
    if (length === null) {
      const currentMonth = start.getUTCMonth()
      start.setUTCFullYear(start.getUTCFullYear() - 1)
      if (start.getUTCMonth() !== currentMonth) start.setUTCDate(0)
      start.setUTCDate(start.getUTCDate() + 1)
    } else start.setUTCDate(start.getUTCDate() - length + 1)
    return iso(start)
  }

  function moveMonth(direction: number) {
    const date = utc(month + '-01')
    date.setUTCMonth(date.getUTCMonth() + direction)
    month = iso(date).slice(0, 7)
  }

  function selectDay(day: string) {
    if (choosingEnd) {
      to = day < from ? from : day
      if (day < from) from = day
    } else {
      from = day
      to = ''
    }
    choosingEnd = !choosingEnd
  }
</script>

<section class="card setup-period" aria-labelledby="setup-period-label">
  <h2 id="setup-period-label">Test period</h2>
  <div class="setup-presets" role="group" aria-label="Date presets">
    {#each presets as { label, days } (label)}
      {@const start = presetStart(days)}
      <button type="button" aria-pressed={!custom && from === start && to === today}
        onclick={() => { from = start; to = today; custom = false }}>{label}</button>
    {/each}
    <button type="button" data-custom-toggle aria-expanded={custom} aria-controls="setup-custom-calendar"
      onclick={() => {
        custom = !custom
        if (custom) {
          month = (from || to || today).slice(0, 7)
          choosingEnd = !!from && !to
        }
      }}>Custom</button>
  </div>
  <p class="setup-range" aria-live="polite">
    {from && to ? marketDate(from) + ' – ' + marketDate(to) : from ? marketDate(from) + ' – Choose an end date' : 'Choose a date range'}
  </p>
  <div id="setup-custom-calendar" hidden={!custom}>
    {#if custom}
      <div class="setup-month">
        <button type="button" aria-label="Previous month" disabled={month === firstYear + '-01'} onclick={() => moveMonth(-1)}>‹</button>
        <div data-picker="month">
          <SetupPicker label="Calendar month" options={months} value={month.slice(5)}
            display={months[Number(month.slice(5)) - 1]?.label.slice(0, 3)}
            onchange={value => { month = month.slice(0, 5) + value }} />
        </div>
        <SetupPicker label="Calendar year" options={years} value={month.slice(0, 4)} searchable
          onchange={value => { month = value + month.slice(4) }} />
        <button type="button" aria-label="Next month" disabled={month === lastYear + '-12'} onclick={() => moveMonth(1)}>›</button>
      </div>
      <div class="setup-days">
        {#each ['Mo', 'Tu', 'We', 'Th', 'Fr', 'Sa', 'Su'] as weekday (weekday)}
          <span>{weekday}</span>
        {/each}
        {#each { length: offset } as _, index (index)}
          <span></span>
        {/each}
        {#each days as day (day)}
          <button type="button" aria-label={marketDate(day)} aria-pressed={day === from || day === to}
            data-in-range={day > from && day < to ? '' : undefined} onclick={() => selectDay(day)}>{Number(day.slice(8))}</button>
        {/each}
      </div>
      <p aria-live="polite">Select the {choosingEnd ? 'end' : 'start'} date.</p>
    {/if}
  </div>
</section>
