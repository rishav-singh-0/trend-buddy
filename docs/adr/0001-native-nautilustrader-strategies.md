---
status: superseded by ADR-0003
---

# Write strategies directly against NautilusTrader

This superseded decision called for trader-written Python and Rust strategies using NautilusTrader's strategy and order APIs. This gives authors direct access to the engine and ties their strategy code to its API. If the simulator fails the replay fixtures, revisit how saved strategies would run before choosing a replacement.
