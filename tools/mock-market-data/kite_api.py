"""Local Kite REST endpoints for the simulated market session."""
import csv
import io
import json
import re
from datetime import datetime, timedelta, timezone
from http.server import BaseHTTPRequestHandler, HTTPServer
from urllib.parse import parse_qs, urlsplit
from zlib import crc32


class KiteApi(BaseHTTPRequestHandler):
    def do_GET(self):
        url = urlsplit(self.path)
        if url.path == "/instruments/NSE":
            output = io.StringIO()
            writer = csv.writer(output)
            writer.writerow(["instrument_token", "exchange_token", "tradingsymbol", "name",
                             "last_price", "expiry", "strike", "tick_size", "lot_size",
                             "instrument_type", "segment", "exchange"])
            for symbol in ("INFY", "TCS", "TITAN"):
                token = (crc32(symbol.encode()) & 0x7FFFFF00) | 1
                writer.writerow([token, token >> 8, symbol, symbol, 0, "", 0, 0.05, 1,
                                 "EQ", "NSE", "NSE"])
            self.send_body(output.getvalue().encode(), "text/csv")
        elif self.headers.get("Authorization") != "token fixture:fixture":
            self.respond({"status": "error", "error_type": "TokenException",
                          "message": "Incorrect fixture credentials"}, 403)
        elif re.fullmatch(r"/instruments/historical/\d+/minute", url.path):
            market = timezone(timedelta(hours=5, minutes=30))
            query = parse_qs(url.query)
            start = datetime.fromisoformat(query["from"][0]).replace(tzinfo=market)
            end = datetime.fromisoformat(query["to"][0]).replace(tzinfo=market)
            candles = []
            while start <= end:
                minute = (start.hour * 60 + start.minute) - (9 * 60 + 15)
                if 0 <= minute < 375:
                    price = [100, 99, 103, 104][min(minute, 3)]
                    candles.append([start.isoformat(), price, price, price, price, 1000])
                start += timedelta(minutes=1)
            self.respond({"status": "success", "data": {"candles": candles}})
        elif url.path == "/user/profile":
            self.respond({"status": "success", "data": {"user_id": "MOCK"}})
        elif url.path in ("/portfolio/holdings", "/mf/holdings", "/orders", "/trades"):
            self.respond({"status": "success", "data": []})
        else:
            self.send_error(404)

    def respond(self, payload, status=200):
        self.send_body(json.dumps(payload).encode(), "application/json", status)

    def send_body(self, body, content_type, status=200):
        self.send_response(status)
        self.send_header("Content-Type", content_type)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


if __name__ == "__main__":
    HTTPServer(("127.0.0.1", 8101), KiteApi).serve_forever()
