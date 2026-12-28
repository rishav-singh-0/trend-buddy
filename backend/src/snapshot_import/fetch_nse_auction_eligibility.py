"""Read dated NSE derivatives evidence; a missing ticker is not proof of ineligibility."""
import csv
import datetime
import io
import json
import sys
import urllib.request
import zipfile

date = datetime.date.fromisoformat(sys.argv[1])
name = f"BhavCopy_NSE_FO_0_0_0_{date:%Y%m%d}_F_0000.csv"
url = f"https://nsearchives.nseindia.com/content/fo/{name}.zip"
request = urllib.request.Request(url, headers={"User-Agent": "Mozilla/5.0"})
with urllib.request.urlopen(request, timeout=8) as response:
    archive = response.read(4_000_001)
if len(archive) > 4_000_000:
    raise ValueError("NSE report exceeds the expected archive size")

symbols = set()
with zipfile.ZipFile(io.BytesIO(archive)) as report:
    if report.getinfo(name).file_size > 24_000_000:
        raise ValueError("NSE report exceeds the expected CSV size")
    with io.TextIOWrapper(report.open(name), encoding="utf-8-sig") as member:
        rows = csv.DictReader(member)
        required = {"TradDt", "Sgmt", "Src", "FinInstrmTp", "XpryDt", "TckrSymb", "TtlTradgVol"}
        if not required.issubset(rows.fieldnames or []):
            raise ValueError("NSE report has an unexpected schema")
        for row in rows:
            if row["TradDt"] != date.isoformat() or row["Sgmt"] != "FO" or row["Src"] != "NSE":
                raise ValueError("NSE report does not match the requested trading date and segment")
            if row["FinInstrmTp"] in {"STF", "STO"} and int(row["TtlTradgVol"] or "0") > 0:
                if datetime.date.fromisoformat(row["XpryDt"]) >= date:
                    symbols.add(row["TckrSymb"])
if not symbols:
    raise ValueError("NSE report did not establish any traded stock derivatives")
print(json.dumps(sorted(symbols)))
