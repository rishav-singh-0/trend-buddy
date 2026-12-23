// Throwaway library: all edits are in memory; nothing is run or deployed.
const strategies = {
  crossover: { family: 'Trend following', market: 'Single equity', name: 'SMA crossover', fields: [
    ['Fast average (candles)', 5, 1, 374], ['Slow average (candles)', 20, 2, 375],
  ] },
  rotation: { family: 'Momentum rotation', market: 'Equity universe', name: 'Ranked momentum', fields: [
    ['Ranking lookback (days)', 126, 1, 365], ['Holdings', 10, 1, 100], ['Rebalance interval (days)', 21, 1, 90],
  ] },
  pairs: { family: 'Statistical arbitrage', market: 'Equity pair', name: 'Rolling hedge pairs', advanced: ['Minimum rolling correlation', -1, 1, 0.01], fields: [
    ['Hedge window (days)', 60, 2, 365], ['Entry z-score', 2, 0.1, 10, 0.1],
  ] },
  reversion: { family: 'Mean reversion', market: 'Single equity', name: 'Bollinger reversion', fields: [
    ['Band lookback (candles)', 20, 2, 375], ['Band width (σ)', 2, 0.1, 10, 0.1], ['Maximum hold (candles)', 10, 1, 100],
  ] },
  regime: { family: 'Regime switching', market: 'Single equity', name: 'Volatility-adaptive breakout', advanced: ['Minimum volume ratio', 0.1, 10, 0.1], fields: [
    ['Breakout window (days)', 20, 2, 365], ['Volatility window (days)', 30, 2, 365],
    ['Volatility switch threshold (%)', 2, 0.1, 100, 0.1],
  ] },
};
const presets = [
  { id: 1, strategy: 'crossover', version: 'v1', name: 'Intraday crossover', values: [5, 20] },
  { id: 2, strategy: 'crossover', version: 'v2', name: 'Session trend', values: [10, 30] },
  { id: 3, strategy: 'reversion', version: 'v1', name: 'Bollinger pullback', values: [20, 2, 10] },
  { id: 4, strategy: 'crossover', version: 'v2', name: 'Slow confirmation', values: [20, 50] },
  { id: 5, strategy: 'rotation', version: 'v1', name: 'Top 10 equity rotation', values: [126, 10, 21] },
  { id: 6, strategy: 'rotation', version: 'v1', name: 'Weekly top five', values: [63, 5, 5] },
  { id: 7, strategy: 'pairs', version: 'v1', name: 'Adaptive pairs spread', values: [60, 2], advancedValue: '0.60' },
  { id: 8, strategy: 'pairs', version: 'v1', name: 'Tighter hedge', values: [90, 2.5], advancedValue: '0.80' },
  { id: 9, strategy: 'regime', version: 'v1', name: 'Volume-confirmed breakout', values: [20, 30, 2], advancedValue: '1.5' },
];
const groups = {
  'NSE liquid equities': ['INFY', 'TCS', 'HDFCBANK', 'ICICIBANK', 'RELIANCE', 'ITC', 'SBIN', 'LT', 'AXISBANK', 'SUNPHARMA', 'TITAN', 'BHARTIARTL'],
  'IT pairs watchlist': ['INFY', 'TCS'],
  'Bank pairs watchlist': ['HDFCBANK', 'ICICIBANK'],
};
let nextId = presets.length + 1;
const favorites = new Set(['crossover']);
const view = document.querySelector('#strategy-view');
const search = document.querySelector('#strategy-search');
const filters = [...document.querySelectorAll('[data-scope]')];
const dialog = document.querySelector('#preset-dialog');
const form = dialog.querySelector('form');
const { presetName } = form.elements;
const version = document.querySelector('#strategy-version');
const preset = document.querySelector('#strategy-preset');
const parameters = document.querySelector('#preset-parameters');
const source = document.querySelector('#symbol-source');
const group = document.querySelector('#symbol-group');
const choices = document.querySelector('#symbol-choices');
const symbolSummary = document.querySelector('#symbol-summary');
const advanced = document.querySelector('#advanced-options');
const advancedFields = document.querySelector('#advanced-fields');
const saveAs = document.querySelector('#duplicate-preset');
const update = document.querySelector('#update-preset');
const cancelSave = document.querySelector('#cancel-preset-save');
const deleteButton = document.querySelector('#delete-preset');
const deleteConfirm = document.querySelector('#delete-confirm');
const cancelDelete = document.querySelector('#cancel-delete');
const closeButton = document.querySelector('#close-preset');
const continueButton = form.querySelector('[type=submit]');
const backtestNote = document.querySelector('#backtest-note');
const generateDialog = document.querySelector('#generate-dialog');
const generateForm = document.querySelector('#generate-form');
const scenario = document.querySelector('#generate-scenario');
const prompt = document.querySelector('#generate-prompt');
const recommendation = document.querySelector('#generate-match');
const configuration = document.querySelector('#configuration-content');
const generationDetail = document.querySelector('#generation-detail');
const retry = document.querySelector('#retry-generation');
const revise = document.querySelector('#revise-generation');
const announcement = document.querySelector('#library-announcement');
const jobs = new Map();
const requests = new Map();
const samplePrompts = {
  match: 'Enter when a 10-candle average crosses above a 30-candle average.',
  new: 'Enter on a breakout above the recent high when volume confirms the move.',
  failure: 'Build a moving-average crossover with a minimum volume filter.',
  blocked: 'Trade an options spread when implied volatility falls.',
};
const statusLabels = {
  building: 'Building', deploying: 'Awaiting deployment', ready: 'Ready to backtest',
  failed: 'Build failed', blocked: 'Blocked',
};
let generationTarget;
let revisionTarget;
group.replaceChildren(...Object.keys(groups).map(name => new Option(name)));
choices.insertAdjacentHTML('beforeend', `<div class="symbol-options">${Object.values(groups)[0].map(symbol =>
  `<label><input type="checkbox" value="${symbol}"> ${symbol}</label>`).join('')}</div>`);
let activeStrategy;
let scope = 'all';
let saving = false;

function card([key, { name, family, market }]) {
  const job = jobs.get(key);
  return `<article class="preset-card">
    <header>
      <div>
        <h3><button type="button" class="open-preset" data-open="${key}" aria-haspopup="dialog">${name}</button></h3>
        <p class="strategy-market">${family} · ${market}</p>
      </div>
      <button class="favorite" type="button" data-favorite="${key}" aria-label="Favorite ${name}" aria-pressed="${favorites.has(key)}">
        <svg class="icon" viewBox="0 0 24 24" aria-hidden="true"><path d="M20.8 4.6a5.5 5.5 0 0 0-7.8 0l-1 1-1-1a5.5 5.5 0 0 0-7.8 7.8l1 1L12 21l7.8-7.6 1-1a5.5 5.5 0 0 0 0-7.8Z"/></svg>
      </button>
    </header>
    ${job ? `<p class="run-status" data-build-state="${job.status}">${job.isVersion ? job.version + ' · ' : ''}${statusLabels[job.status]}</p>` : ''}
  </article>`;
}

function render() {
  const query = search.value.trim().toLowerCase();
  const visible = Object.entries(strategies).filter(([key, { name, family, market }]) =>
    (scope !== 'favorite' || favorites.has(key)) &&
    `${name} ${family} ${market}`.toLowerCase().includes(query));
  view.innerHTML = visible.length ? `<div class="strategy-cards">${visible.map(card).join('')}</div>` :
    `<p class="library-empty" role="status">${!query && scope === 'favorite'
      ? 'No favorites yet. Select the heart on a strategy to find it here.' : 'No strategies match your search.'}</p>`;
}

function setScope(next) {
  scope = next;
  for (const button of filters) button.setAttribute('aria-pressed', button.dataset.scope === scope);
  render();
}

function selectedSymbols() {
  return source.value === 'group' ? groups[group.value] :
    [...choices.querySelectorAll(':checked')].map(input => input.value);
}

function updateSymbols() {
  choices.hidden = source.value !== 'symbols';
  document.querySelector('#symbol-group-field').hidden = source.value !== 'group';
  const symbols = selectedSymbols();
  symbolSummary.textContent = symbols.length ? `${symbols.length} selected${source.value === 'group' ? ' · ' + symbols.join(', ') : ''}` : 'No symbols selected';
}

function selectedPreset() {
  return presets.find(item => item.id === Number(preset.value));
}

function populatePresets(selected = '') {
  const options = presets.filter(item => item.strategy === activeStrategy && item.version === version.value);
  preset.replaceChildren(new Option('Defaults', ''), ...options.map(item => new Option(item.name, item.id)));
  preset.value = selected;
}

function showParameters(item = selectedPreset()) {
  const { fields, advanced: optionalField } = strategies[activeStrategy];
  parameters.innerHTML = fields.map(([label, fallback, min, max, step = 1], index) =>
    `<label>${label}<input type="number" min="${min}" max="${max}" step="${step}" value="${item?.values[index] ?? fallback}" required></label>`
  ).join('');
  advanced.hidden = !optionalField;
  advanced.open = false;
  advancedFields.replaceChildren();
  if (optionalField) {
    const [label, min, max, step] = optionalField;
    advancedFields.innerHTML = `<label>${label} <input name="advancedValue" type="number" min="${min}" max="${max}" step="${step}" placeholder="No minimum"></label>`;
    form.elements.advancedValue.value = item?.advancedValue ?? '';
  }
}

function showStatus(message) {
  backtestNote.hidden = !message;
  backtestNote.textContent = message;
}

function setSaving(next) {
  saving = next;
  presetName.disabled = !saving;
  presetName.setCustomValidity('');
  document.querySelector('#preset-name-field').hidden = !saving;
  saveAs.hidden = saving;
  cancelSave.hidden = !saving;
  update.hidden = deleteButton.hidden = saving || !selectedPreset();
  deleteConfirm.hidden = true;
  continueButton.textContent = saving ? 'Save preset' : 'Continue to backtest';
  showStatus('');
}

function versionsFor(key) {
  return strategies[key].versions ?? (key === 'crossover' ? ['v2', 'v1'] : ['v1']);
}

function updateGenerationDetail() {
  const job = jobs.get(activeStrategy);
  generationDetail.hidden = !job;
  configuration.hidden = !versionsFor(activeStrategy).length;
  if (!job) return;
  document.querySelector('#generation-state').textContent = `${job.version} · ${statusLabels[job.status]}`;
  document.querySelector('#generation-rules').textContent = `Requested rules: ${job.prompt}`;
  const { market, fields } = strategies[activeStrategy];
  document.querySelector('#generation-inputs').textContent = job.status === 'blocked' ?
    'Required input: options quotes and spread execution.' :
    `Sample inputs: ${market.toLowerCase()}, completed candles. Settings: ${fields.map(([label]) => label).join(', ')}.`;
  document.querySelector('#generation-message').textContent = {
    building: 'Compiling the sample strategy and checking backtest fixtures.',
    deploying: 'Sample checks passed. Waiting for the build to appear in the catalog.',
    ready: 'The sample build is available. No backtest has been started.',
    failed: 'Sample backtest fixture failed. Retry to preview a successful build.',
    blocked: 'Options data and spread execution are not supported by this sample runtime.',
  }[job.status];
  retry.hidden = job.status !== 'failed';
  revise.hidden = job.status !== 'blocked';
}

function openStrategy(key, suggestion) {
  activeStrategy = key;
  const { name, family, market } = strategies[key];
  form.reset();
  document.querySelector('#preset-title').textContent = name;
  document.querySelector('#preset-context').textContent = `${family} · ${market}`;
  version.replaceChildren(...versionsFor(key).map(value => new Option(value, value)));
  populatePresets();
  showParameters(suggestion);
  source.value = ['rotation', 'pairs'].includes(key) ? 'group' : 'symbols';
  group.value = key === 'pairs' ? 'IT pairs watchlist' : 'NSE liquid equities';
  for (const checkbox of choices.querySelectorAll('input')) checkbox.checked = checkbox.value === 'INFY';
  updateSymbols();
  setSaving(false);
  updateGenerationDetail();
  dialog.showModal();
  closeButton.focus();
}

function openGenerator(target, revision) {
  generationTarget = target;
  revisionTarget = revision;
  generateForm.reset();
  prompt.setCustomValidity('');
  scenario.options[0].disabled = !!(target || revision);
  scenario.value = target || revision ? 'new' : 'match';
  recommendation.hidden = true;
  document.querySelector('#generate-title').textContent = target ? `Generate a new version · ${strategies[target].name}` :
    revision ? 'Revise generated strategy' : 'Generate strategy';
  prompt.value = revision ? jobs.get(revision).prompt : samplePrompts[scenario.value];
  generateDialog.showModal();
  prompt.focus();
}

function publishStatus(key, job, status) {
  const focused = document.activeElement;
  job.status = status;
  render();
  if (focused.matches('[data-open], [data-favorite]')) {
    const [attribute] = Object.keys(focused.dataset);
    view.querySelector(`[data-${attribute}="${focused.dataset[attribute]}"]`)?.focus();
  }
  announcement.textContent = `${strategies[key].name} · ${job.version}: ${statusLabels[status]}`;
  if (dialog.open && activeStrategy === key) {
    if (status === 'ready') {
      const selected = version.value;
      version.add(new Option(job.version, job.version), 0);
      if (!selected) {
        version.value = job.version;
        populatePresets();
        showParameters();
      }
    }
    updateGenerationDetail();
  }
}

function simulateBuild(key, job, fail) {
  publishStatus(key, job, 'building');
  setTimeout(() => {
    if (fail) {
      publishStatus(key, job, 'failed');
      return;
    }
    publishStatus(key, job, 'deploying');
    setTimeout(() => {
      strategies[key].versions = [job.version, ...versionsFor(key)];
      publishStatus(key, job, 'ready');
    }, 1200);
  }, 1200);
}

document.querySelector('#open-generate').addEventListener('click', () => openGenerator());
document.querySelector('#close-generate').addEventListener('click', () => generateDialog.close());
document.querySelector('#generate-new-version').addEventListener('click', () => {
  const job = jobs.get(activeStrategy);
  if (job && ['building', 'deploying', 'failed', 'blocked'].includes(job.status)) {
    showStatus('Finish or revise the current generated version before starting another.');
    return;
  }
  dialog.close();
  openGenerator(activeStrategy);
});
scenario.addEventListener('change', () => {
  prompt.value = samplePrompts[scenario.value];
  prompt.setCustomValidity('');
  recommendation.hidden = true;
});
prompt.addEventListener('input', () => {
  prompt.setCustomValidity('');
  recommendation.hidden = true;
});
document.querySelector('#use-recommendation').addEventListener('click', () => {
  generateDialog.close();
  openStrategy('crossover', { values: [10, 30] });
});
retry.addEventListener('click', () => {
  if (jobs.get(activeStrategy)?.status !== 'failed') return;
  const job = jobs.get(activeStrategy);
  closeButton.focus();
  simulateBuild(activeStrategy, job, false);
});
revise.addEventListener('click', () => {
  const job = jobs.get(activeStrategy);
  dialog.close();
  openGenerator(job.isVersion ? activeStrategy : undefined, activeStrategy);
});
generateForm.addEventListener('submit', event => {
  event.preventDefault();
  const request = prompt.value.trim();
  if (!request) {
    prompt.setCustomValidity('Describe the trading rules you want to try.');
    prompt.reportValidity();
    return;
  }
  if (scenario.value === 'match') {
    recommendation.hidden = false;
    document.querySelector('#use-recommendation').focus();
    return;
  }
  const requestId = JSON.stringify([generationTarget, scenario.value, request]);
  const existing = requests.get(requestId);
  if (existing && !revisionTarget) {
    generateDialog.close();
    openStrategy(existing);
    return;
  }
  const key = revisionTarget ?? generationTarget ?? `generated-${requests.size + 1}`;
  const isVersion = !!generationTarget;
  if (!isVersion) {
    const name = { new: 'Volume-confirmed breakout', failure: 'Volume-filtered crossover', blocked: 'Options volatility spread' }[scenario.value];
    const template = scenario.value === 'failure' ? strategies.crossover : strategies.regime;
    strategies[key] = { ...template, name, versions: [] };
  }
  const next = Number(versionsFor(key)[0]?.slice(1) ?? 0) + 1;
  const job = { prompt: request, version: `v${next}`, isVersion, status: scenario.value === 'blocked' ? 'blocked' : 'building' };
  jobs.set(key, job);
  requests.set(requestId, key);
  generateDialog.close();
  search.value = '';
  setScope('all');
  if (scenario.value === 'blocked') publishStatus(key, job, 'blocked');
  else simulateBuild(key, job, scenario.value === 'failure');
  view.querySelector(`[data-open="${key}"]`)?.focus();
});

function readParameters() {
  const inputs = [...parameters.querySelectorAll('input')];
  const values = inputs.map(input => input.valueAsNumber);
  if (activeStrategy === 'crossover' && values[0] >= values[1]) {
    inputs[1].setCustomValidity('The slow average must be longer than the fast average.');
  }
  if (advancedFields.querySelector(':invalid')) advanced.open = true;
  return form.reportValidity() ? { values, advancedValue: form.elements.advancedValue?.value } : null;
}

for (const button of filters) button.addEventListener('click', () => setScope(button.dataset.scope));
search.addEventListener('input', render);
closeButton.addEventListener('click', () => dialog.close());
version.addEventListener('change', () => {
  const previous = selectedPreset();
  populatePresets();
  showParameters();
  setSaving(false);
  // In this preview, only the two SMA versions share a compatible schema.
  if (previous && activeStrategy === 'crossover') {
    backtestNote.hidden = false;
    backtestNote.textContent = 'Version changed. ';
    const copy = document.createElement('button');
    copy.type = 'button';
    copy.className = 'text-action';
    copy.textContent = 'Copy previous preset settings';
    copy.addEventListener('click', () => {
      showParameters(previous);
      showStatus('Copied into this draft. Review the target settings before saving as a new preset.');
    });
    backtestNote.append(copy);
  }
});
preset.addEventListener('change', () => {
  showParameters();
  setSaving(false);
});
saveAs.addEventListener('click', () => {
  setSaving(true);
  presetName.value = '';
  presetName.focus();
});
cancelSave.addEventListener('click', () => {
  setSaving(false);
  saveAs.focus();
});
update.addEventListener('click', () => {
  const settings = readParameters();
  if (settings) {
    Object.assign(selectedPreset(), settings);
    showStatus('Preset updated for this preview.');
  }
});
deleteButton.addEventListener('click', () => {
  deleteConfirm.hidden = false;
  cancelDelete.focus();
});
cancelDelete.addEventListener('click', () => {
  deleteConfirm.hidden = true;
  deleteButton.focus();
});
document.querySelector('#confirm-delete').addEventListener('click', () => {
  presets.splice(presets.indexOf(selectedPreset()), 1);
  populatePresets();
  showParameters();
  setSaving(false);
  preset.focus();
  showStatus('Preset deleted. The strategy is still in the library.');
});
form.addEventListener('input', () => {
  parameters.querySelectorAll('input').forEach(input => input.setCustomValidity(''));
  presetName.setCustomValidity('');
  updateSymbols();
});
form.addEventListener('submit', event => {
  event.preventDefault();
  if (saving) {
    const name = presetName.value.trim();
    const duplicate = presets.some(item => item.strategy === activeStrategy && item.version === version.value &&
      item.name.toLowerCase() === name.toLowerCase());
    presetName.setCustomValidity(!name ? 'Enter a preset name.' : duplicate ? 'This version already has a preset with that name.' : '');
    const settings = readParameters();
    if (!settings) return;
    const id = nextId++;
    presets.push({ id, name, strategy: activeStrategy, version: version.value, ...settings });
    populatePresets(String(id));
    setSaving(false);
    preset.focus();
    showStatus('Preset saved for this preview.');
    return;
  }
  const strategy = strategies[activeStrategy];
  const settings = readParameters();
  if (!settings) return;
  const symbols = selectedSymbols();
  if (!symbols.length) {
    showStatus('Select at least one symbol.');
    source.focus();
    return;
  }
  if (activeStrategy === 'pairs' && symbols.length !== 2) {
    showStatus('Select exactly two symbols for a pairs strategy.');
    source.focus();
    return;
  }
  if (activeStrategy === 'rotation' && symbols.length < Math.max(2, settings.values[1])) {
    showStatus('Select at least two symbols and enough to cover the holdings count.');
    source.focus();
    return;
  }
  const draft = new URLSearchParams({
    strategy: strategy.name, version: version.value, build: `${activeStrategy}-${version.value}-sample`,
    symbols: symbols.join(', '),
  });
  const theme = new URL(location.href).searchParams.get('theme');
  if (theme) draft.set('theme', theme);
  for (const [index, [label]] of strategy.fields.entries()) {
    draft.append('setting', `${label}: ${settings.values[index]}`);
  }
  if (settings.advancedValue) draft.append('setting', `${strategy.advanced[0]}: ${settings.advancedValue}`);
  location.assign(`./backtests.html?${draft}`);
});

view.addEventListener('click', event => {
  const button = event.target.closest('button');
  if (!button) return;
  const { favorite, open } = button.dataset;
  if (favorite) {
    if (favorites.has(favorite)) favorites.delete(favorite);
    else favorites.add(favorite);
    render();
    (view.querySelector(`[data-favorite="${favorite}"]`) || filters.find(filter => filter.dataset.scope === scope)).focus();
  } else if (open) {
    openStrategy(open);
  }
});
render();
