// Interactive design with sample inputs; never submits a backtest.
const charges = [
  ['zerodha', 'Zerodha', 'NSE cash equity tariff'],
  ['groww', 'Groww', 'NSE cash equity tariff'],
  ['none', 'No charges', 'No brokerage or transaction taxes'],
  ['fixed', 'Custom fixed', 'Set a charge per fill'],
];
const sampleEnd = '2026-12-27';
const date = value => new Date(value + 'T12:00:00Z');
const iso = value => value.toISOString().slice(0, 10);
const dayLabel = new Intl.DateTimeFormat('en-IN', { day: 'numeric', month: 'short', year: 'numeric', timeZone: 'UTC' });
const monthLabel = new Intl.DateTimeFormat('en-IN', { month: 'short', timeZone: 'UTC' });
const fullMonthLabel = new Intl.DateTimeFormat('en-IN', { month: 'long', timeZone: 'UTC' });
const months = Array.from({ length: 12 }, (_, i) => {
  const value = String(i + 1).padStart(2, '0');
  return [value, fullMonthLabel.format(date(`2000-${value}-01`))];
});
const firstCalendarYear = 1900;
const lastCalendarYear = 2100;
const years = Array.from({ length: lastCalendarYear - firstCalendarYear + 1 }, (_, i) => {
  const year = String(firstCalendarYear + i);
  return [year, year];
});
const dates = { from: '2026-12-01', to: sampleEnd };
let month = dates.from.slice(0, 7);
let dateTarget = 'from';
let customOpen = false;
let charge = 'zerodha';
let capital = '100000';
let fixedAmount = '0';
let slippageAmount = '0.05';

export function showBacktestSetup(panel) {
  panel.hidden = false;

  panel.innerHTML = `
    <form class="setup-preview-form">
      <section class="card setup-period" aria-labelledby="setup-period-label">
        <h2 id="setup-period-label">Test period</h2>
        <div class="setup-presets" role="group" aria-label="Date presets">
          ${['7 days', '30 days', '1 year'].map((label, i) => `<button type="button" data-preset="${i}">${label}</button>`).join('')}
          <button type="button" data-custom-toggle aria-expanded="${customOpen}" aria-controls="setup-custom-calendar">Custom</button>
        </div>
        <p class="setup-range" aria-live="polite">${rangeLabel()}</p>
        <div id="setup-custom-calendar" ${customOpen ? '' : 'hidden'}><div data-calendar>${calendar()}</div></div>
      </section>
      <section class="card setup-costs" aria-labelledby="setup-costs-label">
        <h2 id="setup-costs-label">Capital &amp; costs</h2>
        <label class="setup-number">Starting capital (INR) <input name="capital" type="number" min="1" step=".01" required></label>
        <div class="setup-number setup-broker">
          <span>Broker and transaction charges</span>
          ${choicePicker('charge', 'Broker and transaction charges', charges, charge)}
        </div>
        <label class="setup-number" data-fixed>Fixed charge per fill (INR) <input name="fixedAmount" type="number" min="0" step=".01"></label>
        <label class="setup-number">Adverse slippage per share (INR)
          <input name="slippageAmount" type="number" min="0" step=".01" inputmode="decimal" aria-describedby="setup-slippage-hint">
          <small id="setup-slippage-hint">Use 0 for no slippage.</small>
        </label>
      </section>
      <footer class="setup-summary" aria-label="Preview inputs">
        <output aria-live="polite"></output>
        <button class="action primary" type="submit">Preview inputs</button>
      </footer>
    </form>`;
  const fields = panel.querySelector('form').elements;
  const output = panel.querySelector('output');
  fields.capital.value = capital;
  fields.fixedAmount.value = fixedAmount;
  fields.slippageAmount.value = slippageAmount;
  sync();

  function sync() {
    const fixed = panel.querySelector('[data-fixed]');
    fixed.hidden = charge !== 'fixed';
    fixed.querySelector('input').disabled = fixed.hidden;
    panel.querySelector('.setup-range').textContent = rangeLabel();
    for (const button of panel.querySelectorAll('[data-preset]')) {
      button.setAttribute('aria-pressed', String(!customOpen && dates.from === presetStart(Number(button.dataset.preset)) && dates.to === sampleEnd));
    }
    const title = charges.find(([id]) => id === charge)[1];
    const money = new Intl.NumberFormat('en-IN', { style: 'currency', currency: 'INR', maximumFractionDigits: 2 });
    const error = !fields.capital.validity.valid ? 'Enter starting capital of at least ₹1, with up to two decimal places.'
      : !fields.fixedAmount.validity.valid ? 'Enter a non-negative fixed charge with up to two decimal places.'
      : !fields.slippageAmount.validity.valid ? 'Enter non-negative slippage with up to two decimal places.' : '';
    output.toggleAttribute('data-error', Boolean(error));
    output.removeAttribute('data-previewed');
    output.textContent = error || [
      rangeLabel(), money.format(Number(capital)), charge === 'fixed' ? `${money.format(Number(fixedAmount))}/fill` : title,
      Number(slippageAmount) ? `${money.format(Number(slippageAmount))}/share slippage` : 'No slippage',
    ].join(' · ');
  }

  function setCustom(open) {
    customOpen = open;
    const calendarContainer = panel.querySelector('#setup-custom-calendar');
    calendarContainer.hidden = !open;
    panel.querySelector('[data-custom-toggle]').setAttribute('aria-expanded', String(open));
    if (open) {
      month = dates.from.slice(0, 7);
      dateTarget = 'from';
      calendarContainer.querySelector('[data-calendar]').innerHTML = calendar();
    }
    sync();
  }

  panel.addEventListener('click', event => {
    const button = event.target.closest('button');
    if (!button) return;
    if (button.dataset.preset) {
      dates.from = presetStart(Number(button.dataset.preset));
      dates.to = sampleEnd;
      setCustom(false);
    }
    if (button.hasAttribute('data-custom-toggle')) setCustom(!customOpen);
    if (button.dataset.choice) {
      const picker = button.closest('[data-picker]');
      const { picker: kind } = picker.dataset;
      const value = button.dataset.choice;
      const container = picker.closest('[data-calendar], .setup-broker');
      if (kind === 'charge') {
        charge = value;
        picker.outerHTML = choicePicker(kind, 'Broker and transaction charges', charges, charge);
        sync();
      } else {
        month = kind === 'year' ? `${value}-${month.slice(5)}` : `${month.slice(0, 4)}-${value}`;
        container.innerHTML = calendar();
      }
      container.querySelector(`[data-picker="${kind}"] > summary`).focus();
    }
    if (button.dataset.month) {
      const calendarPanel = button.closest('[data-calendar]');
      const next = date(month + '-01');
      next.setUTCMonth(next.getUTCMonth() + Number(button.dataset.month));
      month = iso(next).slice(0, 7);
      calendarPanel.innerHTML = calendar();
      const sameDirection = calendarPanel.querySelector(`[data-month="${button.dataset.month}"]`);
      (sameDirection.disabled ? calendarPanel.querySelector('[data-picker="month"] > summary') : sameDirection).focus();
    }
    if (button.dataset.day) {
      const calendarPanel = button.closest('[data-calendar]');
      dates[dateTarget] = button.dataset.day;
      if (dateTarget === 'from' || dates.to < dates.from) {
        if (dateTarget === 'to') dates.from = dates.to;
        dates.to = dates.from;
        dateTarget = 'to';
      } else dateTarget = 'from';
      calendarPanel.innerHTML = calendar();
      calendarPanel.querySelector(`[data-day="${button.dataset.day}"]`).focus();
      sync();
    }
  });

  panel.addEventListener('toggle', event => {
    const picker = event.target;
    if (picker.open && picker.matches('[data-picker]')) {
      const filter = picker.querySelector('[data-choice-filter]');
      const list = picker.querySelector('.setup-choice-list');
      const selected = list.querySelector('[aria-current]');
      if (filter) {
        filter.value = '';
        filter.dispatchEvent(new Event('input', { bubbles: true }));
      }
      list.scrollTop = selected.offsetTop - (list.clientHeight - selected.offsetHeight) / 2;
      (filter || selected).focus({ preventScroll: true });
    }
  }, true);

  panel.addEventListener('input', event => {
    const { name, value } = event.target;
    if (event.target.hasAttribute('data-choice-filter')) {
      const picker = event.target.closest('[data-picker]');
      const list = picker.querySelector('.setup-choice-list');
      const query = value.trim();
      for (const button of list.querySelectorAll('[data-choice]')) button.hidden = !button.dataset.choice.includes(query);
      list.scrollTop = 0;
      picker.querySelector('[data-no-choices]').hidden = !!list.querySelector('[data-choice]:not([hidden])');
      return;
    }
    if (name === 'capital') capital = value;
    if (name === 'fixedAmount') fixedAmount = value;
    if (name === 'slippageAmount') slippageAmount = value;
    sync();
  });

  panel.addEventListener('submit', event => {
    event.preventDefault();
    const invalidRange = !dates.from || !dates.to || dates.to < dates.from;
    output.toggleAttribute('data-error', invalidRange);
    output.toggleAttribute('data-previewed', !invalidRange);
    output.textContent = invalidRange ? 'Choose a valid test period first.' : 'Inputs previewed. No backtest was started.';
  });

  document.addEventListener('click', event => {
    const picker = panel.querySelector('[data-picker][open]');
    if (picker && !picker.contains(event.target)) picker.open = false;
  });

  panel.addEventListener('focusout', event => {
    const picker = event.target.closest('[data-picker][open]');
    if (picker && event.relatedTarget && !picker.contains(event.relatedTarget)) picker.open = false;
  });

  document.addEventListener('keydown', event => {
    const picker = event.target.closest?.('[data-picker][open]');
    if (picker && ['ArrowDown', 'ArrowUp', 'Enter'].includes(event.key)) {
      const choices = [...picker.querySelectorAll('[data-choice]:not([hidden])')];
      const index = choices.indexOf(event.target);
      if (event.key === 'Enter' && event.target.hasAttribute('data-choice-filter')) {
        event.preventDefault();
        if (choices.length === 1) choices[0].click();
        else choices[0]?.focus();
      } else if (event.key !== 'Enter') {
        event.preventDefault();
        const next = index === -1
          ? choices.find(button => button.hasAttribute('aria-current')) ?? choices[0]
          : event.key === 'ArrowDown' ? choices[index + 1] : choices[index - 1] ?? picker.querySelector('[data-choice-filter]');
        next?.focus();
      }
      return;
    }
    if (event.key === 'Escape' && picker) {
      picker.open = false;
      picker.querySelector('summary').focus();
    }
  });
}

function rangeLabel() {
  return dates.from && dates.to ? `${dayLabel.format(date(dates.from))} – ${dayLabel.format(date(dates.to))}` : 'Choose a date range';
}

function presetStart(index) {
  const start = date(sampleEnd);
  if (index === 2) {
    start.setUTCFullYear(start.getUTCFullYear() - 1);
    start.setUTCDate(start.getUTCDate() + 1);
  }
  else start.setUTCDate(start.getUTCDate() - (index === 0 ? 6 : 29));
  return iso(start);
}

function choicePicker(kind, label, options, value, triggerText) {
  const selected = options.find(([id]) => id === value);
  return `
    <details class="setup-picker" data-picker="${kind}">
      <summary aria-label="${label}, ${selected[1]}">${triggerText ?? selected[1]}</summary>
      <div class="setup-choice-popover">
        ${kind === 'year' ? '<input type="search" inputmode="numeric" maxlength="4" data-choice-filter aria-label="Find year" placeholder="Find year">' : ''}
        <div class="setup-choice-list" role="group" aria-label="${label}">
          ${options.map(([id, title, detail]) => `
            <button type="button" tabindex="-1" data-choice="${id}" ${id === value ? 'aria-current="true"' : ''}>
              <span>${title}${detail ? `<small>${detail}</small>` : ''}</span>
            </button>`).join('')}
        </div>
        ${kind === 'year' ? '<p data-no-choices role="status" hidden>No matching years</p>' : ''}
      </div>
    </details>`;
}

function calendar() {
  const first = date(month + '-01');
  const year = first.getUTCFullYear();
  const next = date(month + '-01');
  next.setUTCMonth(next.getUTCMonth() + 1, 0);
  const offset = (first.getUTCDay() + 6) % 7;
  const days = Array.from({ length: next.getUTCDate() }, (_, i) => {
    const day = i + 1;
    const value = month + '-' + String(day).padStart(2, '0');
    const endpoint = value === dates.from || value === dates.to;
    return `<button type="button" data-day="${value}" aria-label="${dayLabel.format(date(value))}" aria-pressed="${endpoint}" ${value > dates.from && value < dates.to ? 'data-in-range' : ''}>${day}</button>`;
  });
  return `
    <div class="setup-month">
      <button type="button" data-month="-1" aria-label="Previous month" ${month === firstCalendarYear + '-01' ? 'disabled' : ''}>‹</button>
      ${choicePicker('month', 'Calendar month', months, month.slice(5), monthLabel.format(first))}
      ${choicePicker('year', 'Calendar year', years, String(year))}
      <button type="button" data-month="1" aria-label="Next month" ${month === lastCalendarYear + '-12' ? 'disabled' : ''}>›</button>
    </div>
    <div class="setup-days">
      ${['Mo', 'Tu', 'We', 'Th', 'Fr', 'Sa', 'Su'].map(day => `<span>${day}</span>`).join('')}
      ${'<span></span>'.repeat(offset)}${days.join('')}
    </div>
    <p aria-live="polite">Select the ${dateTarget === 'from' ? 'start' : 'end'} date.</p>`;
}
