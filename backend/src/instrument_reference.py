"""Resolve queued listings from public reference data and the optional Kite session."""

import csv
import datetime
import gzip
import io
import json
import re
import subprocess
import sys
import urllib.request
import xml.etree.ElementTree as ET
import zipfile


AMFI_PAGE = "https://www.amfiindia.com/otherdata/categorisation-of-stocks"
UPSTOX = "https://assets.upstox.com/market-quote/instruments/exchange"
NSE_ETFS = "https://nsearchives.nseindia.com/content/equities/eq_etfseclist.csv"
NSE_SECTORS = "https://www.niftyindices.com/IndexConstituent/ind_niftytotalmarket_list.csv"
ISIN = re.compile(r"[A-Z]{2}[A-Z0-9]{9}[0-9]")
CAPS = {"large cap": "Large cap", "mid cap": "Mid cap", "small cap": "Small cap"}


def download(url):
    request = urllib.request.Request(url, headers={"User-Agent": "Mozilla/5.0"})
    with urllib.request.urlopen(request, timeout=8) as response:
        return response.read(25_000_000)


def market_caps(workbook):
    with zipfile.ZipFile(io.BytesIO(workbook)) as book:
        strings = []
        if "xl/sharedStrings.xml" in book.namelist():
            shared = ET.fromstring(book.read("xl/sharedStrings.xml"))
            strings = ["".join(node.text or "" for node in item.iterfind(".//{*}t")) for item in shared]
        caps = {}
        for sheet in book.namelist():
            if not re.fullmatch(r"xl/worksheets/sheet\d+\.xml", sheet):
                continue
            for row in ET.fromstring(book.read(sheet)).iterfind(".//{*}row"):
                values = []
                for cell in row.iterfind("{*}c"):
                    value = cell.findtext("{*}v", "").strip()
                    if cell.get("t") == "s":
                        value = strings[int(value)].strip()
                    elif cell.get("t") == "inlineStr":
                        value = "".join(node.text or "" for node in cell.iterfind(".//{*}t")).strip()
                    values.append(value)
                isin = next((value for value in values if ISIN.fullmatch(value)), None)
                cap = next((CAPS[value.lower()] for value in values if value.lower() in CAPS), None)
                if isin and cap:
                    caps[isin] = cap
        if not caps:
            raise ValueError("no classifications in AMFI workbook")
        return caps


def amfi():
    page = download(AMFI_PAGE).decode("utf-8")
    editions = re.findall(
        r"https://(?:portal|www)\.amfiindia\.com/[^\s\"'<>]*?"
        r"AverageMarketCapitalization(\d{1,2}[A-Za-z]{3}\d{4})\.xlsx",
        page,
        re.IGNORECASE,
    )
    date = max(editions, key=lambda edition: datetime.datetime.strptime(edition, "%d%b%Y"))
    return market_caps(download(f"https://portal.amfiindia.com/spages/AverageMarketCapitalization{date}.xlsx"))


def upstox(exchange):
    return json.loads(gzip.decompress(download(f"{UPSTOX}/{exchange}.json.gz")))


def kite_funds():
    data = subprocess.run(
        ["kite", "mf", "instruments", "--limit", "0"], check=True, capture_output=True, text=True, timeout=12
    ).stdout
    return {row["tradingsymbol"] for row in csv.DictReader(io.StringIO(data)) if ISIN.fullmatch(row.get("tradingsymbol", ""))}


def reference_csv(url, key, value):
    data = download(url).decode("utf-8-sig")
    return {
        row[key]: row[value].strip()
        for row in csv.DictReader(io.StringIO(data))
        if ISIN.fullmatch(row[key]) and row[value].strip()
    }


def attempt(source, fallback, lookup, *args):
    try:
        return lookup(*args)
    except (OSError, ValueError, RuntimeError, KeyError, IndexError, subprocess.SubprocessError, zipfile.BadZipFile, ET.ParseError):
        print(f"Instrument reference source unavailable: {source}", file=sys.stderr)
        return fallback


def resolve(pending):
    refs_by_symbol = {}
    refs_by_isin = {}
    for exchange in ("NSE", "BSE"):
        for row in attempt(exchange, [], upstox, exchange):
            isin = row.get("isin") or ""
            if not ISIN.fullmatch(isin) or row.get("segment") != f"{exchange}_EQ":
                continue
            symbol = row["trading_symbol"]
            refs_by_symbol.setdefault((exchange, symbol), {})[isin] = row
            refs_by_isin.setdefault(isin, {})[exchange] = row
    caps = attempt("AMFI", {}, amfi)
    funds = attempt("Kite mutual funds", set(), kite_funds)
    funds.update(attempt("NSE ETFs", {}, reference_csv, NSE_ETFS, "ISINNumber", "Symbol"))
    sectors = attempt("NSE sectors", {}, reference_csv, NSE_SECTORS, "ISIN Code", "Industry")
    for item in pending:
        matches = refs_by_symbol.get((item["exchange"], item["symbol"]), {})
        isin = item["isin"] or (next(iter(matches)) if len(matches) == 1 else None)
        if not isin:
            yield {"isin": None}
            continue
        listings = refs_by_isin.get(isin, {})
        row = matches.get(isin) or listings.get("NSE") or listings.get("BSE") or {}
        kind = row.get("instrument_type")
        if isin in funds or kind == "ETF":
            asset = "fund"
        elif isin in caps or isin in sectors:
            asset = "equity"
        elif kind in {"GS", "TB", "NCD", "BOND"}:
            asset = "debt"
        else:
            asset = None
        yield {"isin": isin, "asset": asset, "cap": caps.get(isin) if asset == "equity" else None,
               "sector": sectors.get(isin) if asset == "equity" else None}


if __name__ == "__main__":
    json.dump(list(resolve(json.load(sys.stdin))), sys.stdout)
