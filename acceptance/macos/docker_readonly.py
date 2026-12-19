"""Opt-in live Desktop smoke test with one synthetic Codex session. No cleanup."""
import json
import os
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import subprocess
import tempfile
import threading
import uuid

ROOT = Path(__file__).resolve().parents[2]
DIST = ROOT / "dist"


def exercise(tmp):
    base = Path(tmp).resolve()
    project = base / "example"
    project.mkdir()
    key = str(uuid.uuid4())
    session = base / "codex" / "sessions" / f"rollout-{key}.jsonl"
    session.parent.mkdir(parents=True)
    header = json.dumps(dict(type="session_meta", payload=dict(id=key, cwd=str(project)))) + "\n"
    session.write_text(header)
    # Optional local, synthetic fixture only. Never collect Docker names or
    # identifiers from the user's scan in the test output.
    expected = None
    fixture = os.environ.get("CUSTODIAN_CACHE_FIXTURE")
    if fixture:
        expected = json.loads(Path(fixture).read_text())
        assert len(expected) == 9 and sum(row[4] for row in expected) == 2293760
        assert sum(row[6] for row in expected) == 5
    nonce = uuid.uuid4().hex
    done = threading.Event()
    result = []
    assets = {"/" + str(p.relative_to(DIST)): p for p in DIST.rglob("*")
              if p.suffix in (".js", ".css", ".png", ".svg")}

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_GET(self):
            if self.path in ("/", "/index.html"):
                content = (DIST / "index.html").read_bytes().replace(
                    b"</body>", b'<script src="/driver.js"></script></body>')
                kind = "text/html"
            elif self.path == "/driver.js":
                options = dict(nonce=nonce, expected=expected, sessionPath=str(session))
                config = "const {nonce, expected, sessionPath}=" + json.dumps(options) + ";\n"
                content = config.encode() + Path(__file__).with_suffix(".js").read_bytes()
                kind = "application/javascript"
            elif self.path in assets:
                source = assets[self.path]
                content = source.read_bytes()
                kind = {".js": "application/javascript", ".css": "text/css",
                        ".svg": "image/svg+xml", ".png": "image/png"}[source.suffix]
            else:
                return self.send_error(404)
            self.send_response(200)
            self.send_header("Content-Type", kind)
            self.send_header("Cache-Control", "no-store")
            self.end_headers()
            self.wfile.write(content)

        def do_POST(self):
            if self.path != "/" + nonce or int(self.headers["Content-Length"]) > 4096:
                return self.send_error(400)
            result.append(json.loads(self.rfile.read(int(self.headers["Content-Length"]))))
            self.send_response(204)
            self.end_headers()
            done.set()

    with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        cfg = dict(identifier="local.custodian.dockerqa",
                   build=dict(devUrl=f"http://127.0.0.1:{server.server_port}"))
        env = dict(os.environ, TAURI_CONFIG=json.dumps(cfg))
        subprocess.run(["cargo", "build", "--release", "--offline", "--locked",
                        "--no-default-features", "--manifest-path", "src-tauri/Cargo.toml"],
                       cwd=ROOT, env=env, check=True)
        binary = Path(env.get("CARGO_TARGET_DIR", ROOT / "src-tauri/target")) / "release/custodian"
        # Keep the real Desktop socket, with an isolated run database and agent paths.
        env.update(CUSTODIAN_RUN_ID=str(uuid.uuid4()), CODEX_HOME=str(base / "codex"),
                   CLAUDE_CONFIG_DIR=str(base / "claude"))
        process = subprocess.Popen([binary], env=env, cwd=tmp)
        try:
            if not done.wait(480):
                raise RuntimeError("native Docker timeout")
            print(result[0], flush=True)
            if not result[0].get("ok"):
                raise RuntimeError("native Docker check failed")
            assert session.read_text() == header
        finally:
            if process.poll() is None:
                process.terminate()
                process.wait(10)
            server.shutdown()


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        exercise(tmp)
