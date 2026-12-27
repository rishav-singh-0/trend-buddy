import json
import sys
from datetime import date, timedelta

import yfinance as yf

symbol, start, end, interval = sys.argv[1:]
cursor = date.fromisoformat(start)
end = date.fromisoformat(end) + timedelta(days=1)
rows = []
while cursor < end:
    until = min(end, cursor + timedelta(days=7)) if interval == "1m" else end
    frame = yf.download(
        symbol + ".NS", start=str(cursor), end=str(until), interval=interval,
        auto_adjust=False, progress=False, threads=False, multi_level_index=False,
        keepna=True, timeout=8,
    )
    for stamp, row in frame.iterrows():
        values = row[["Open", "High", "Low", "Close", "Volume"]]
        if not values.isna().any():
            rows.append([
                int(stamp.timestamp()),
                *(round(float(value), 6) for value in values.iloc[:4]),
                int(values.iloc[4]),
            ])
    cursor = until

print(json.dumps(rows, allow_nan=False))
