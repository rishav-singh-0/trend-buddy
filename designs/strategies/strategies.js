const content = document.querySelector('#strategy-content')
const { strategyView } = document.documentElement.dataset
const query = new URLSearchParams(location.search)
const state = query.get('state')
const replay = '../final/replay.html?preview=saved-result'
const name = 'Moving-average crossover'
const storageKey = 'trend-buddy:strategy-presets-preview'
const defaults = { name: 'Example defaults', fast: 2, slow: 4 }
const customExamples = [
  { name: 'INFY opening trend', fast: 5, slow: 13 },
  { name: 'NSE intraday trend', fast: 9, slow: 21 },
  { name: 'Slow trend confirmation', fast: 20, slow: 50 },
]
const strategyExamples = [
  {
    name: 'Opening range breakout',
    summary: 'Buys when price closes above the high of the opening range.',
    settings: ['15-minute range', '1-minute candles'],
    rule: 'Record the high of the first 15 minutes. Wait for a subsequent candle to close above that level.',
  },
  {
    name: 'Volume-confirmed breakout',
    summary: 'Looks for a new price high with above-average volume.',
    settings: ['20-candle high', 'Volume ≥ 1.5× average'],
    rule: 'Compare the close with the high of the prior 20 candles and current volume with their average volume.',
  },
  {
    name: 'RSI recovery',
    summary: 'Looks for a rebound after a stock leaves oversold territory.',
    settings: ['RSI 14', 'Recovery level 30'],
    rule: 'Wait for the 14-candle RSI to cross back above 30.',
  },
  {
    name: 'VWAP reclaim',
    summary: 'Buys when a stock closes back above its session VWAP.',
    settings: ['Session VWAP', '5-minute candles'],
    rule: 'Use candle prices and volume from the current session. Look for a close above VWAP after a close below it.',
  },
]

function panel(title, body, className = '') {
  return `<section class="panel ${className}"><div class="panel-heading"><h2>${title}</h2></div>${body}</section>`
}

if (strategyView === 'list') {
  const saved = new Map(JSON.parse(sessionStorage.getItem(storageKey) ?? '[]'))
  const presets = Array.from(saved.values(), values => strategyCard(values))
  const customCards = state === 'empty' ? '' : customExamples
    .filter(values => !saved.has(values.name))
    .map(values => strategyCard(values, 'custom')).join('')
  const registered = state === 'registered' ? `<article class="panel strategy-card">
    <header><h3>Moving-average crossover research</h3><span class="label warning">Build required</span></header>
    <p class="quiet">Registered strategy awaiting its first compiled version.</p>
    <footer><a class="button" href="a-configuration-first.html?state=missing">Open strategy</a></footer>
  </article>` : ''
  const library = state === 'loading'
      ? '<p class="empty quiet" role="status">Loading strategies…</p>'
      : state === 'error' ? '<div class="row"><p class="warning">Strategies could not load.</p><a class="button" href="index.html">Retry</a></div>'
      : presets.length || customCards || registered ? `<div class="strategy-cards">${customCards}${presets.join('')}${registered}</div>`
      : '<p class="panel empty quiet">No saved strategies or presets yet. Open the example to save your first preset.</p>'
  content.innerHTML = `<header class="page-heading"><h1>Strategies</h1></header>
    <section class="strategy-group" aria-labelledby="my-strategies">
      <h2 id="my-strategies">My strategies</h2>
      <details class="panel registration">
        <summary>Use your own Rust strategy</summary>
        <p class="quiet">Register a compiled version to configure backtests and save presets for it.</p>
      </details>
      ${library}
    </section>
    <section class="strategy-group" aria-labelledby="examples">
      <h2 id="examples">Built-in examples</h2>
      <div class="strategy-cards">${strategyCard(defaults, 'built-in')}${strategyExamples.map(exampleCard).join('')}</div>
    </section>` +
    '<nav class="preview-tools" aria-label="Strategy list preview states"><a class="text-link" href="index.html">Sample workspace</a><a class="text-link" href="?state=empty">No custom strategies</a><a class="text-link" href="?state=registered">Registered strategies</a><a class="text-link" href="?state=loading">Loading</a><a class="text-link" href="?state=error">Load error</a></nav>'
} else {
  const missing = state === 'missing'
  const activePaper = state === 'active'
  const rules = panel('Rules and required inputs', `
    <div class="empty rule-copy">
      <h3>Buy signal</h3><p>The fast simple moving average crosses above the slow average.</p>
      <h3>Hold or skip</h3><p>Hold when there is no crossover. Skip evaluation if a required closing price is missing.</p>
      <h3>Required data</h3><p>Consecutive candle closes for both lookbacks. Example v1 uses 2 and 4 candles by default.</p>
    </div>`, 'rules')
  const history = panel('Run history', missing ? '<p class="empty quiet">No backtests for this strategy.</p>' : `
    <div class="row"><div><h3>Infosys example</h3><p class="quiet">Example v1 · 27 Nov 2026 · Completed · <span class="positive">+₹11.00 net</span></p></div>
    <a class="text-link" href="${replay}">Open result</a></div>`, 'history')
  const paper = panel('Paper trading', activePaper
    ? '<div class="empty"><h3>Example v1 has an active run</h3><p class="quiet">Edit the preset for future runs. The active run keeps the parameters it started with.</p><a class="text-link" href="../paper-start/a.html?state=active">Review paper start</a></div>'
    : '<div class="empty"><h3>Paper feed unavailable</h3><p class="quiet">Starting a paper run requires an incoming market data feed.</p><a class="text-link" href="../paper-start/a.html?state=unavailable">Review paper start</a></div>', 'paper')
  const version = panel('Compiled version', missing
    ? '<div class="empty"><h3 class="warning">No compiled version</h3><p class="quiet">Register a compiled build to configure a backtest.</p></div>'
    : '<div class="row"><div><h3>Example v1</h3><p class="quiet">Moving-average crossover</p></div><span class="positive">Compiled</span></div>', 'version')
  const preset = panel('Preset and backtest', missing
    ? '<p class="empty quiet">Presets become available when the strategy has a compiled version.</p>'
    : `<form id="preset-form" class="empty preset-form">
       <div class="preset-inputs">
         <label>Saved preset<select name="savedPreset"></select></label>
         <label>Preset name<input name="preset" value="Example defaults" maxlength="60" required></label>
       </div>
       <div class="preset-inputs">
         <label>Fast average <small>Default 2 candles</small><input name="fast" type="number" min="1" step="1" value="2" required></label>
         <label>Slow average <small>Default 4 candles</small><input name="slow" type="number" min="2" step="1" value="4" aria-describedby="preset-status" required></label>
       </div>
       <div class="preset-actions">
         <button class="primary" value="configure">Configure backtest</button>
         <button value="save">Save preset</button>
         <button type="button" id="duplicate">Duplicate preset</button>
         <button type="button" id="defaults">Restore defaults</button>
       </div>
       <p role="status" id="preset-status"></p>
     </form>`, 'preset')

  content.innerHTML = `<header class="page-heading"><div><a class="text-link" href="index.html">All strategies</a>
      <h1>${name}${missing ? ' research' : ''}</h1></div></header>
    <div class="strategy-grid"><div class="strategy-column">${version}${preset}</div><div class="strategy-column">${rules}${paper}${history}</div></div>
    <nav class="preview-tools" aria-label="Strategy detail preview states">
      <a class="text-link" href="?">Default</a>
      <a class="text-link" href="?state=missing">Missing version</a>
      <a class="text-link" href="?state=active">Active paper run</a>
    </nav>`

  if (!missing) wirePresetForm()
}

function exampleCard({ name, summary, settings, rule }) {
  return `<article class="panel strategy-card">
    <header><h3>${name}</h3><span class="label quiet">Illustrative</span></header>
    <p class="quiet">${summary}</p>
    <ul class="strategy-settings" aria-label="Example settings">${settings.map(setting => `<li>${setting}</li>`).join('')}</ul>
    <details class="detail"><summary>View rule</summary><p>${rule}</p></details>
  </article>`
}

function strategyCard(values, kind = 'saved') {
  const example = kind === 'built-in'
  const preset = example ? '' : values.name
  const title = example ? name : preset.replaceAll('&', '&amp;').replaceAll('<', '&lt;')
  const detailLink = action => 'a-configuration-first.html?' + new URLSearchParams({ preset, action })
  return `<article class="panel strategy-card">
    <header><h3>${title}</h3><span class="label ${example ? 'positive' : 'quiet'}">${example ? 'Built-in' : kind === 'custom' ? 'Sample custom' : 'Saved preset'}</span></header>
    <p class="quiet">${example ? 'Buys when the fast average crosses above the slow average.' : name}</p>
    <ul class="strategy-settings" aria-label="Effective settings">
      <li>Example v1</li><li>Fast ${Number(values.fast)} candles</li><li>Slow ${Number(values.slow)} candles</li><li>No active paper run</li>
    </ul>
    <footer>
      <a class="button primary" href="${detailLink('configure')}">Configure backtest</a>
      <a class="button" href="${detailLink('edit')}#preset-form">Edit preset</a>
      ${example ? `<a class="text-link" href="${replay}">View last backtest</a>`
        : `<a class="button" href="${detailLink('duplicate')}#preset-form">Duplicate</a>
           <a class="button" href="${detailLink('reset')}#preset-form">Restore defaults</a>`}
    </footer>
  </article>`
}

function wirePresetForm() {
  const form = document.querySelector('#preset-form')
  const status = document.querySelector('#preset-status')
  const { preset, savedPreset, fast, slow } = form.elements
  const saved = new Map(JSON.parse(sessionStorage.getItem(storageKey) ?? '[]'))
  const available = new Map([...customExamples.map(values => [values.name, values]), ...saved])
  function refreshPresets(active = '') {
    savedPreset.replaceChildren(new Option('Example defaults', ''))
    for (const name of available.keys()) savedPreset.add(new Option(name, name))
    savedPreset.value = active
  }
  const requestedPreset = query.get('preset')
  refreshPresets(available.has(requestedPreset) ? requestedPreset : '')
  function loadPreset() {
    const values = available.get(savedPreset.value) ?? defaults
    preset.value = values.name
    fast.value = values.fast
    slow.value = values.slow
    slow.setCustomValidity('')
    status.textContent = ''
  }
  loadPreset()
  savedPreset.addEventListener('change', loadPreset)

  form.addEventListener('input', () => {
    slow.setCustomValidity('')
    status.textContent = ''
  })
  document.querySelector('#defaults').addEventListener('click', () => {
    fast.value = '2'
    slow.value = '4'
    slow.setCustomValidity('')
    status.classList.remove('warning')
    status.textContent = 'Version defaults restored.'
  })
  document.querySelector('#duplicate').addEventListener('click', () => {
    const original = preset.value.trim() || defaults.name
    let suffix = ' copy'
    let copy = original.slice(0, 60 - suffix.length) + suffix
    for (let index = 2; available.has(copy); index++) {
      suffix = ' copy ' + index
      copy = original.slice(0, 60 - suffix.length) + suffix
    }
    preset.value = copy
    preset.focus()
    status.classList.remove('warning')
    status.textContent = 'Save the copy to keep it for this preview session.'
  })
  form.addEventListener('submit', event => {
    event.preventDefault()
    if (Number(fast.value) >= Number(slow.value)) {
      status.classList.add('warning')
      status.textContent = 'The slow average must use more candles than the fast average.'
      slow.setCustomValidity(status.textContent)
      slow.reportValidity()
      return
    }
    const values = { name: preset.value.trim(), fast: Number(fast.value), slow: Number(slow.value) }
    if (event.submitter?.value === 'save') {
      if (!values.name || values.name === defaults.name) {
        status.classList.add('warning')
        status.textContent = 'Enter a name for your preset. Example defaults is reserved for the compiled version.'
        preset.focus()
        return
      }
      saved.set(values.name, values)
      available.set(values.name, values)
      sessionStorage.setItem(storageKey, JSON.stringify([...saved]))
      refreshPresets(values.name)
      status.classList.remove('warning')
      status.textContent = 'Preset saved for this preview session.'
      return
    }
    location.href = '../backtest-setup/a.html?' + new URLSearchParams({ fast: values.fast, slow: values.slow })
  })
  if (query.get('action') === 'duplicate') document.querySelector('#duplicate').click()
  if (query.get('action') === 'reset') document.querySelector('#defaults').click()
  if (query.get('action') === 'configure') form.requestSubmit()
}
