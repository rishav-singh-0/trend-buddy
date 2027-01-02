# Run the workspace locally and deploy live execution separately

The remote runner hosts [native NautilusTrader strategies](0012-native-nautilus-first.md) in-process.

Supersedes the host layout in [ADR 0006](0006-single-host-production-with-off-host-backups.md). Keep its static broker egress, off-host backups and recovery checks.

Trend Buddy is a personal application. The trader should be able to research and backtest without renting a server, and shut down the computer without interrupting a confirmed live deployment. Hosting the entire workspace remotely would make the server carry the cost of research, historical storage and UI workloads.

Use [Docker Compose](../../compose.yaml) for everyday local operation. The app container serves the browser UI and runs the Rust backend, backtests and Local Paper. A second container runs PostgreSQL with TimescaleDB on a persistent volume. Publish only the app on host loopback. The remote runner is not part of this stack.

Trust the personal computer’s OS session instead of requiring GitHub OAuth for the local workspace. Bind to loopback only. Other local processes can reach loopback, so it is not proof of identity or permission to trade. Keep SSH and broker authentication separate.

Support one personal workspace and at most one remote runner. Remote Paper and Live use that same host with separate accounts. No server registry or cross-host scheduling is needed. Ship two independently deployable targets from the same codebase. Share Rust strategy and trading rules at build time, not through a network call for each decision.

| Target | Responsibilities |
| --- | --- |
| Personal computer (currently Mac) | Svelte UI, modular Rust backend, local TimescaleDB, portfolio history, Explore, AI, strategy configuration, backtests, deployment review and monitoring. |
| Remote live runner | Headless Rust execution, verified strategy builds for the server platform, required feeds and warm-up inputs, broker session, order checks, positions, reservations, reconciliation and durable live records. |

The runner needs no workspace database connection, frontend, AI, compiler, full historical archive or separate database server. Use a small runner with embedded SQLite on persistent server storage. Compile verified strategies into the runner. Each deployment uses a distinct native strategy instance for its entire stock pool. Strategy code changes require a new runner build; parameter changes do not. SQLite gives the runner atomic updates and restart recovery without operating a database server or building a custom event-log recovery system. Keep PostgreSQL with TimescaleDB on the personal computer.

Build the native Linux runner for the server architecture in GitHub Actions by default or independently in Docker on the Mac. Both use one build and verification procedure. Transfer the verified binary over SSH and run it as a dedicated unprivileged systemd service. No Docker daemon or Rust toolchain is required on the server. Measure idle and active memory, CPU, disk growth and package size with representative deployments before choosing a server size.

Use an SSH tunnel from the personal computer to the runner’s loopback-only HTTP listener. The workspace backend sends commands and queries over HTTP and receives committed updates through Server-Sent Events (SSE). This reuses SSH authentication without exposing the runner API publicly. The tunnel carries no broker or feed traffic.

SSH access does not authorize a trade.

Provision the remote host once through a CLI. Use the local workspace for everyday operations: Settings manages the runner connection, health, logs and updates; Deploy manages trading deployments. No remote web dashboard is required.

Approve a specific verified release from the local workspace. The remote host schedules activation for a safe window and rechecks safety at installation time, even if the Mac is offline. Building or uploading a binary does not authorize activation.

Use NautilusTrader across backtests, Paper and Live. A runner failure interrupts all deployments on that host. After systemd restarts the runner, reconcile each affected account before resuming execution. Keep paper and live execution isolated. Measure memory with multiple strategies before sizing the host.

The runner owns provider connections and credentials. It shares compatible market data subscriptions across deployments on the same host and delivers ordered updates to each interested strategy. Each host builds candles once per compatible stream, instrument and requested timeframe, then shares them across strategies. Each strategy computes its own indicators using native indicators where available. Share the calculation code across backtests, Paper and Live, never the mutable indicator state between runs. The Mac and remote runner do not depend on each other for feeds.

The runner validates the exact build and inputs, persists the confirmed configuration and owns live order submission. It must have all required dependencies before accepting a deployment. Never substitute a different build or depend on the Mac for quotes, evaluation or recovery.

Recalculate strategy state from historical inputs and recorded events, not serialized strategy checkpoints. Fetch warm-up and recovery history on demand directly from the pinned provider, not the Mac. Keep market data in memory only. This saves disk space but makes recovery dependent on provider availability, coverage and fidelity. If the original inputs cannot be verified, remain paused. Measure recovery time with the workspace offline. Keep orders, reservations and fills durable; reconstruction never sends orders.

A lost connection to the workspace is not a stop command. A lost broker session or feed is different: block actions that require it, report the problem and reconcile before resuming. After a timeout, look up the original command by ID rather than issuing a second order. On reconnect, recover missed events from the runner. A local cache is not authority to trade.

Verify with real submissions disabled: shut down the workspace and its database, exercise a simulated broker fill, restart the runner during a partial fill, reconnect and confirm matching orders, positions and reservations without duplicate submission. Take consistent SQLite backups off-host. Restore a remote backup independently of the workspace and reconcile with the broker before enabling execution.

Paper execution defaults to the personal computer. For continuous forward testing, offer the same paper engine on the remote runner as an explicit option. Both locations require an eligible feed and use simulated execution only. Remote paper must work without the workspace or live order credentials. Keep the paper matcher optional for live-only deployments.

Local Paper and Remote Paper are independent accounts. Each host owns its balances, positions, orders, reservations and fill matching. Manual trades and strategies on that host share its account. The workspace can display remote records, but never merges ledgers or takes over remote execution on disconnect.
