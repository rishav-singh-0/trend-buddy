from dataclasses import dataclass
from datetime import UTC, datetime
from decimal import Decimal, InvalidOperation
import json
from pathlib import Path

SQLITE_MAX_INTEGER = 2**63 - 1
PRICE_FIELDS = ("open", "high", "low", "close")


@dataclass(frozen=True)
class Candle:
    time: str
    open: int
    high: int
    low: int
    close: int
    volume: int
    price_scale: int

    def as_json(self) -> dict[str, str | int]:
        prices = {
            field: format(Decimal(getattr(self, field)).scaleb(-self.price_scale), "f")
            for field in PRICE_FIELDS
        }
        return {"time": self.time, **prices, "volume": self.volume}


@dataclass(frozen=True)
class CandleSnapshot:
    symbol: str
    interval: str
    source: str
    auto_adjust: bool
    candles: tuple[Candle, ...]


def utc_minute(value: str) -> str:
    time = datetime.fromisoformat(value)
    if time.utcoffset() is None:
        raise ValueError("candle timestamps require a UTC offset")
    time = time.astimezone(UTC)
    if time.second or time.microsecond:
        raise ValueError("candle timestamps must be aligned to a minute")
    return time.isoformat(timespec="seconds")


def read_snapshot(path: Path) -> CandleSnapshot:
    try:
        data = json.loads(path.read_text(encoding="utf-8"), parse_float=Decimal)
    except InvalidOperation as error:
        raise ValueError("snapshot contains an unsupported decimal number") from error
    if not isinstance(data, dict):
        raise ValueError("snapshot must be a JSON object")
    symbol = data.get("symbol")
    source = data.get("source")
    auto_adjust = data.get("auto_adjust")
    if not isinstance(symbol, str) or not symbol.endswith(".NS") or len(symbol) <= 3:
        raise ValueError("snapshot requires an NSE Yahoo Finance symbol ending in .NS")
    if not isinstance(source, str) or not source.strip() or type(auto_adjust) is not bool:
        raise ValueError("snapshot requires source and auto_adjust metadata")
    if data.get("interval") != "1m":
        raise ValueError("snapshot interval must be 1m")
    rows = data.get("candles")
    if not isinstance(rows, list) or not rows:
        raise ValueError("snapshot requires at least one candle")

    candles: dict[str, Candle] = {}
    for row in rows:
        if not isinstance(row, dict):
            raise ValueError("each candle must be a JSON object")
        candle = _parse_candle(row)
        previous = candles.setdefault(candle.time, candle)
        if previous != candle:
            raise ValueError(f"conflicting candles at {candle.time}")
    return CandleSnapshot(symbol, "1m", source, auto_adjust, tuple(
        candles[time] for time in sorted(candles)
    ))


def _parse_candle(row: dict[str, object]) -> Candle:
    timestamp = row.get("time")
    volume = row.get("volume")
    if not isinstance(timestamp, str) or type(volume) is not int:
        raise ValueError("each candle requires a timestamp and integer volume")
    if not 0 <= volume <= SQLITE_MAX_INTEGER:
        raise ValueError("candle volume is outside the supported range")

    prices = []
    for field in PRICE_FIELDS:
        raw = row.get(field)
        if type(raw) is not int and not isinstance(raw, Decimal):
            raise ValueError(f"{field} must be a JSON number")
        price = Decimal(raw)
        if not price.is_finite() or not 0 < price <= SQLITE_MAX_INTEGER:
            raise ValueError(f"{field} is outside the supported price range")
        prices.append(price)

    # Strip redundant decimal zeros before hashing equivalent imports.
    canonical = []
    for price in prices:
        digits = price.as_tuple()
        exponent = digits.exponent
        assert isinstance(exponent, int)
        significant = "".join(map(str, digits.digits)).rstrip("0")
        exponent += len(digits.digits) - len(significant)
        if exponent < -18 or len(significant) > 19:
            raise ValueError("candle price exceeds SQLite precision")
        canonical.append((int(significant), exponent))
    scale = max(0, -min(exponent for _, exponent in canonical))
    opening, high, low, close = [
        coefficient * 10 ** (exponent + scale) for coefficient, exponent in canonical
    ]
    if high > SQLITE_MAX_INTEGER or not low <= min(opening, close) <= max(opening, close) <= high:
        raise ValueError("invalid or out-of-range OHLC prices")
    return Candle(utc_minute(timestamp), opening, high, low, close, volume, scale)
