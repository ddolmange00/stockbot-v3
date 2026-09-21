from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.request import Request, urlopen
from urllib.error import HTTPError, URLError

HTML = Path(r"C:\Users\ddolm\orca\stockbot-v3-gpt\stockbot\surface\dashboard\templates\desk_v108_live.html")
UPSTREAM = "http://127.0.0.1:9101"

class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path.split("?", 1)[0] in {"/", "/v108"}:
            data = HTML.read_bytes()
            self.send_response(200)
            self.send_header("Content-Type", "text/html; charset=utf-8")
            self.send_header("Cache-Control", "no-store")
            self.end_headers()
            self.wfile.write(data)
            return
        try:
            req = Request(UPSTREAM + self.path, headers={"Accept": self.headers.get("Accept", "application/json")})
            with urlopen(req, timeout=20) as res:
                data = res.read()
                self.send_response(res.status)
                self.send_header("Content-Type", res.headers.get("Content-Type", "application/json"))
                self.send_header("Cache-Control", "no-store")
                self.end_headers()
                self.wfile.write(data)
        except HTTPError as exc:
            self.send_response(exc.code); self.end_headers(); self.wfile.write(exc.read())
        except (URLError, OSError) as exc:
            self.send_response(502); self.end_headers(); self.wfile.write(str(exc).encode())
    def do_POST(self):
        self.send_response(405)
        self.send_header("Content-Type", "application/json")
        self.end_headers()
        self.wfile.write(b'{"ok":false,"error":"V108 preview is GET-only"}')
    def log_message(self, fmt, *args):
        return

ThreadingHTTPServer(("127.0.0.1", 9102), Handler).serve_forever()
