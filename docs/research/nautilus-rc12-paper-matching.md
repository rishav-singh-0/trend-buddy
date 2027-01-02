# Recorded paper matching on rc12

The recorded paper worker owns one lazy sandbox for the shared paper account.
Each recording frame has one independent snapshot per instrument. Nautilus
0.71.0 tracks consumed L1 size even when a later frame restates the same
price and quantity. Since every IOC has terminated, the worker resets the
native books between frames, not between orders. It feeds each instrument
once in the frame. The application still checks reported fills against
remaining size and keeps the durable account, timestamps and attribution.
The incoming-feed path shares the same matcher within one poll, not across
polls. No broker submission is involved.

## Parity and rollback

Compared the [matcher](../../backend/src/paper_matcher.rs) with the
one-order implementation from `d13e2db` using a temporary offline oracle.
Ordered fills (whole shares and paise) and canceled quantities matched for
all eight commands: BEL buy eight of ten, ITC buy eight of ten, BEL buy two
of the next eight, BEL cancel all eight, BEL sell three of four, a fresh
identical BEL frame, a gap from 1,000 to 1,200 paise and zero ask depth.
The adoption test retains literal outcomes and checks a second account.

Both versions passed the [recorded history test](../../backend/src/paper_runs.rs)
on disposable TimescaleDB. With a deferred trigger rejecting commit after
matching, reusing the failed sandbox initially caused the retry to find no
remaining liquidity. The worker now retains its sandbox only on successful
commit. The test verifies rollback to cursor one with no fills, then one
eight-share fill, twelve canceled shares and the subsequent explicit cancel.
No schema changes: rolling back the binary restores per-order setup.

## Setup and memory

Three alternating fresh-process runs per version on macOS, Rust 1.100.1,
debug test binaries. Each timed loop starts cold and submits 1,000 buy IOCs
for eight against ten at 1,000 paise, one fresh snapshot per order. Medians:

| Setup | Total elapsed | Peak process RSS |
| --- | ---: | ---: |
| 1,000 thread and sandbox starts | 295.5 ms | 26.9 MiB |
| One thread and sandbox, native resets | 101.5 ms | 31.6 MiB |

Timing includes matching, not just construction. RSS is the child process
high-water mark (macOS getrusage), not a steady-state bound. The faster
path used 4.7 MiB more at peak. Reproduce the candidate workload with
`cargo +1.100.1 test --offline --bin trend-buddy recorded_workload -- --nocapture`
from the backend. The baseline used the same loop with its original
single-command matcher and no frame advance.
