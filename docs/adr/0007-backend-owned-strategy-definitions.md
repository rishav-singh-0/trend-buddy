# Publish strategy configuration from the backend

Strategies and Backtest setup need to configure different compiled strategies without duplicating their field definitions in the browser. The backend publishes each strategy version's parameter types, defaults, supported symbol selections, and basic versus advanced settings; both screens render that definition. The backend validates the effective values, including constraints between fields, when saving a preset or starting a run.
