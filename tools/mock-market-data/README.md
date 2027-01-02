# Mock market data

From the repository root, run `bash tools/mock-market-data/run.sh` and open the
printed loopback URL. In Settings, select **Zerodha Kite CLI** for **Live data**,
then configure a paper deployment. For a quick run, try the SMA crossover with
INFY, a fast average of 1 and a slow average of 2. Start the run early in the
session to see the scripted crossover in the opening minutes.

For a historical example, run **Turn of the month** with **NIFTYBEES** from
**31 Jan–6 Feb 2025** and leave the exit session at **4**. The stack imports
synthetic candles into **Assigned imports** on startup. Attach the printed
`niftybees-observations.json` file under **Historical observations**. The run
should open one position on 31 January and close it on 6 February.

The stack starts at 09:16 IST on a simulated trading day and advances at normal
speed. It uses a disposable database and an internal Docker network. Docker may
download build dependencies on first launch, but the running stack cannot reach
live providers. Ctrl+C stops the stack and removes its data.

The standalone [ticker](./ticker.py) runs in its own container and sends
full-mode binary NSE equity ticks, including exchange time and market depth. In
the mock stack, `KITE_TICKER_URL` points the official Kite CLI at that ticker with
dummy credentials. The local [schedule](./schedule.py) and [CLI fixture](./kite)
provide session hours, instrument tokens, and candle history; they never contact
a broker. These files are not part of the production image.

Browser acceptance uses the same stack through `npm --prefix frontend run test:e2e`.
It steps the simulated clock and can set liquidity to `-1` to interrupt the
socket. The test waits for the paper worker to apply a tick before advancing time.
