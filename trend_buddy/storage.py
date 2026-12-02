from collections.abc import Iterator
from contextlib import closing, contextmanager
from dataclasses import asdict
from hashlib import sha256
import json
from pathlib import Path
import sqlite3

from trend_buddy.candles import Candle, CandleSnapshot, utc_minute

_MIGRATION_1 = (
    """CREATE TABLE candle_revisions (
        revision TEXT PRIMARY KEY,
        symbol TEXT NOT NULL,
        interval TEXT NOT NULL,
        source TEXT NOT NULL,
        auto_adjust INTEGER NOT NULL
    ) STRICT""",
    """CREATE TABLE candles (
        revision TEXT NOT NULL REFERENCES candle_revisions (revision),
        time TEXT NOT NULL,
        open INTEGER NOT NULL,
        high INTEGER NOT NULL,
        low INTEGER NOT NULL,
        close INTEGER NOT NULL,
        volume INTEGER NOT NULL,
        price_scale INTEGER NOT NULL,
        PRIMARY KEY (revision, time)
    ) STRICT""",
)


class CandleStorageError(RuntimeError):
    pass


class CandleStore:
    def __init__(self, path: Path) -> None:
        self._path = path

    @contextmanager
    def _connect(self) -> Iterator[sqlite3.Connection]:
        try:
            with closing(sqlite3.connect(self._path)) as connection, connection:
                connection.execute("PRAGMA foreign_keys = ON")
                version = connection.execute("PRAGMA user_version").fetchone()[0]
                if version == 0:
                    connection.execute("BEGIN IMMEDIATE")
                    version = connection.execute("PRAGMA user_version").fetchone()[0]
                    if version == 0:
                        for statement in _MIGRATION_1:
                            connection.execute(statement)
                        connection.execute("PRAGMA user_version = 1")
                        version = 1
                if version != 1:
                    raise ValueError(f"unsupported candle database version {version}")
                yield connection
        except sqlite3.Error as error:
            raise CandleStorageError(f"candle database: {error}") from error

    def save(self, snapshot: CandleSnapshot) -> str:
        payload = json.dumps(asdict(snapshot), sort_keys=True, separators=(",", ":"))
        revision = sha256(payload.encode("utf-8")).hexdigest()
        with self._connect() as connection:
            inserted = connection.execute(
                """INSERT INTO candle_revisions (revision, symbol, interval, source, auto_adjust)
                   VALUES (?, ?, ?, ?, ?)
                   ON CONFLICT (revision) DO NOTHING""",
                (revision, snapshot.symbol, snapshot.interval, snapshot.source, snapshot.auto_adjust),
            )
            if inserted.rowcount:
                connection.executemany(
                    """INSERT INTO candles (revision, time, open, high, low, close, volume, price_scale)
                       VALUES (:revision, :time, :open, :high, :low, :close, :volume, :price_scale)""",
                    (dict(asdict(candle), revision=revision) for candle in snapshot.candles),
                )
        return revision

    def read_range(self, revision: str, start: str, end: str) -> list[Candle]:
        start, end = utc_minute(start), utc_minute(end)
        if start >= end:
            raise ValueError("range end must follow the start")
        with self._connect() as connection:
            if connection.execute(
                "SELECT 1 FROM candle_revisions WHERE revision = ?", (revision,)
            ).fetchone() is None:
                raise ValueError(f"unknown candle revision {revision}")
            rows = connection.execute(
                """SELECT time, open, high, low, close, volume, price_scale
                   FROM candles WHERE revision = ? AND time >= ? AND time < ?
                   ORDER BY time""",
                (revision, start, end),
            )
            rows.row_factory = sqlite3.Row
            return [Candle(**dict(row)) for row in rows]
