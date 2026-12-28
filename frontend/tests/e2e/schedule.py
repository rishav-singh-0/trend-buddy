"""Local replacement for the external, unauthenticated exchange schedule."""
import json
from datetime import date, datetime, time, timedelta, timezone
from http.server import BaseHTTPRequestHandler, HTTPServer


class Schedule(BaseHTTPRequestHandler):
    def do_GET(self):
        if not self.path.startswith("/v2/market/timings/"):
            self.send_error(404)
            return
        day = date.fromisoformat(self.path.rsplit("/", 1)[1])
        market = timezone(timedelta(hours=5, minutes=30))
        start = datetime.combine(day, time(9, 15), market)
        end = datetime.combine(day, time(15, 30), market)
        body = json.dumps({"status": "success", "data": [{
            "exchange": "NSE",
            "start_time": int(start.timestamp() * 1000),
            "end_time": int(end.timestamp() * 1000),
        }]}).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


HTTPServer(("127.0.0.1", 8099), Schedule).serve_forever()
