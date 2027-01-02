# Use NautilusTrader directly before building trading infrastructure

This settles the authoring choice in [ADR 0003](0003-rust-strategies-for-replay.md) and qualifies the process layout in [ADR 0011](0011-local-workspace-remote-live-runner.md).

Handwritten and generated Rust strategies use native NautilusTrader strategy callbacks, market types, subscriptions, indicators, order submission and execution events. Do not introduce a Trend Buddy strategy API, parallel order model or second execution engine. A strategy setup supplies configuration, not a new programming interface.

Use the pinned runtime’s existing capabilities first, then its configuration and extension points. When migrating existing code, compare behavior using the same recorded inputs and remove the redundant path once verified. If a required behavior is missing, document the gap rather than silently approximating it or rebuilding the engine.

| Responsibility | First choice | What remains specific to Trend Buddy |
| --- | --- | --- |
| Data | Native subscriptions, routing, bar aggregation and historical requests | Provider connections where no suitable adapter exists, source eligibility and pinned history |
| Evaluation | Native strategy lifecycle and indicators | Strategy rules, settings and explanations for holds or skipped decisions |
| Execution | Native backtest engine, sandbox, execution clients, order lifecycle and reconciliation | Broker integration gaps, deployment authorization and mapping orders to the initiating user or run |
| Risk and reporting | Native risk, accounts, portfolio, fees and performance statistics | Only verified gaps such as reserved strategy budgets, applicable tariffs or attribution; expose results in the workspace |
| Recovery | Native engine state and event facilities where supported | Durable deployment configuration, audit records and restart checks not covered by the runtime |

Register each deployment as a distinct native strategy instance in the runner process. Use NautilusTrader’s lifecycle, callbacks and routing directly. No per-strategy executables, process supervisor or JSON Lines bridge. The Mac workspace and remote runner remain independently deployable.

This reduces process overhead and avoids duplicating engine state, but does not isolate crashes or untrusted code. Only load verified builds. A runner upgrade can interrupt all hosted deployments; retain their pinned versions and verify recovery before resuming trading.

Verify native behavior against the existing timing, partial-fill, ownership, fee, restart and duplicate-order scenarios. Keep real submission disabled during verification. A native strategy interface is not authorization to bypass account limits.
