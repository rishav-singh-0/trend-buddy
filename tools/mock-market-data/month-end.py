"""Write the synthetic NIFTYBEES inputs used by the mock stack and browser test."""

import json
import sys
from datetime import date, datetime, time, timedelta, timezone
from pathlib import Path

output = Path(sys.argv[1])
start = date(2025, 1, 31)
end = date(2025, 2, 6)
market = timezone(timedelta(hours=5, minutes=30))


def dates(first, last):
    return (first + timedelta(days=offset) for offset in range((last - first).days + 1))


days = []
sessions = []
for day in dates(start, end):
    regular = day.weekday() < 5
    days.append({"sessionDate": str(day), "kind": "regular" if regular else "closed"})
    if regular:
        opening = int(datetime.combine(day, time(9, 15), market).timestamp())
        price = 100 if day == start else 110
        candles = [
            {"time": opening + minute * 60, "open": price, "high": price,
             "low": price, "close": price, "volume": 1000}
            for minute in range(375)
        ]
        sessions.append({"sessionDate": str(day), "candles": candles})

published = [
    str(day) for day in dates(date(2025, 1, 1), date(2025, 3, 31))
    if day.weekday() < 5
]
snapshot = {
    "symbol": "NIFTYBEES", "venue": "NSE", "interval": "1m",
    "source": "Synthetic month-end candles", "adjustmentPolicy": "raw",
    "sessionKind": "regular", "sessions": sessions,
    "calendar": {"source": "Synthetic exchange calendar", "days": days},
    "instrument": {"tickSize": "0.05", "lotSize": 1},
}
observations = {
    "source": "Synthetic month-end observations",
    "calendars": [{
        "publishedAt": "2025-01-01T00:00:00Z", "through": "2025-03-31",
        "sessions": [{"date": day, "shortened": False} for day in published],
    }],
    "turnoverPaise": {day: 100_000_000 for day in published},
    "actionsVerifiedFrom": str(start), "actionsVerifiedThrough": str(end),
    "splitDates": [], "distributions": [],
}
(output / "niftybees-candles.json").write_text(json.dumps(snapshot))
(output / "niftybees-observations.json").write_text(json.dumps(observations))
