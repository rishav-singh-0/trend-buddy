# Use one local PostgreSQL database with TimescaleDB

Trend Buddy will run one self-hosted PostgreSQL database with TimescaleDB Community Edition locally for historical replay and live paper operation. Separate tables hold immutable replay candles and correctable live candles, with both referring to the same candle-series catalog so live corrections preserve the inputs pinned by saved backtests. The project owner will choose production hosting separately.
