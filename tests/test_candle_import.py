import json
from pathlib import Path

from pytest import CaptureFixture

from trend_buddy.cli import main


def test_imported_candles_can_be_read_in_order_after_reopening(
    tmp_path: Path, capsys: CaptureFixture[str]
) -> None:
    database = str(tmp_path / "replay.sqlite3")
    snapshot = tmp_path / "candles.json"
    snapshot.write_text(
        """{
            "symbol": "INFY.NS", "interval": "1m", "source": "Yahoo Finance",
            "auto_adjust": false,
            "candles": [
                {"time": "2026-11-27T09:16:00+05:30",
                 "open": 103, "high": 104, "low": 102, "close": 103, "volume": 25},
                {"time": "2026-11-27T09:15:00+05:30",
                 "open": 100.1234567890123, "high": 101, "low": 99,
                 "close": 100, "volume": 20}
            ]
        }""",
        encoding="utf-8",
    )

    assert main(["--db", database, "import-candles", str(snapshot)]) == 0
    revision = capsys.readouterr().out.strip()
    assert main([
        "--db", database, "read-candles", revision,
        "2026-11-27T09:15:00+05:30", "2026-11-27T09:17:00+05:30",
    ]) == 0
    rows = json.loads(capsys.readouterr().out)
    assert [(row["time"], row["open"], row["volume"]) for row in rows] == [
        ("2026-11-27T03:45:00+00:00", "100.1234567890123", 20),
        ("2026-11-27T03:46:00+00:00", "103", 25),
    ]


def test_identical_imports_reuse_revision_and_corrections_keep_history(
    tmp_path: Path, capsys: CaptureFixture[str]
) -> None:
    database = ["--db", str(tmp_path / "replay.sqlite3")]
    snapshot = tmp_path / "candles.json"

    def import_volume(volume: int, duplicate: bool = False) -> str:
        candle = {
            "time": "2026-11-27T09:15:00+05:30",
            "open": 100,
            "high": 101,
            "low": 99,
            "close": 100,
            "volume": volume,
        }
        snapshot.write_text(json.dumps({
            "symbol": "INFY.NS", "interval": "1m", "source": "Yahoo Finance",
            "auto_adjust": False, "candles": [candle, candle] if duplicate else [candle],
        }), encoding="utf-8")
        assert main([*database, "import-candles", str(snapshot)]) == 0
        return capsys.readouterr().out.strip()

    original = import_volume(20)
    assert import_volume(20, duplicate=True) == original
    corrected = import_volume(21)
    assert corrected != original

    for revision, volume in [(original, 20), (corrected, 21)]:
        assert main([
            *database, "read-candles", revision,
            "2026-11-27T03:45:00+00:00", "2026-11-27T03:46:00+00:00",
        ]) == 0
        assert [row["volume"] for row in json.loads(capsys.readouterr().out)] == [volume]


def test_import_rejects_an_unrepresentable_decimal(
    tmp_path: Path, capsys: CaptureFixture[str]
) -> None:
    snapshot = tmp_path / "candles.json"
    snapshot.write_text('{"candles": [{"open": 1e99999999999999999999}]}', encoding="utf-8")
    database = tmp_path / "replay.sqlite3"

    assert main(["--db", str(database), "import-candles", str(snapshot)]) == 1
    assert "unsupported decimal number" in capsys.readouterr().err
    assert not database.exists()
