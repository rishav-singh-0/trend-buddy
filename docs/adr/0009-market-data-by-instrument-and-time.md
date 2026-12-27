# Query market data by instrument and time

Market data is a time series, not a collection of named date ranges the trader must publish. New backtests query the requested period from each instrument's assigned source and fetch only missing data. A run starts only after the exact inputs it will use have been checked for completeness and pinned, so missing coverage blocks launch and later corrections do not rewrite run history. Existing saved runs retain their snapshot references.

The app can enable several provider adapters, but an instrument has one active source for its data. Provider identity is retained for provenance; combining feeds or silently switching sources could change what the chart shows and which inputs a strategy sees.
