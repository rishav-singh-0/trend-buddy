import argparse
import json
from pathlib import Path
import sys

from trend_buddy.candles import read_snapshot
from trend_buddy.storage import CandleStorageError, CandleStore


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Import and read historical candle snapshots.")
    parser.add_argument("--db", type=Path, required=True, help="local SQLite database")
    commands = parser.add_subparsers(dest="command", required=True)
    importer = commands.add_parser("import-candles", help="save a JSON snapshot")
    importer.add_argument("snapshot", type=Path)
    reader = commands.add_parser("read-candles", help="read a saved revision")
    reader.add_argument("revision")
    reader.add_argument("start", help="inclusive ISO timestamp with UTC offset")
    reader.add_argument("end", help="exclusive ISO timestamp with UTC offset")
    args = parser.parse_args(argv)

    store = CandleStore(args.db)
    try:
        if args.command == "import-candles":
            print(store.save(read_snapshot(args.snapshot)))
        else:
            candles = store.read_range(args.revision, args.start, args.end)
            print(json.dumps([candle.as_json() for candle in candles]))
    except (OSError, OverflowError, ValueError, CandleStorageError) as error:
        print(f"trend-buddy: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
