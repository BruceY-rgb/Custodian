"""Exercise the built React UI in a separate Tauri WKWebView on macOS.

Run npm run build first. A disposable local Codex profile talks only to the
loopback model fixture. The app writes its journal under a fresh run UUID.
"""
import contextlib
import hashlib
import importlib.util
import json
import os
import sqlite3
import subprocess
import sys
import tempfile
import threading
import time
import uuid
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location("history_fixture", ROOT / "experiments/project-cleanup/macos-history.py")
fixture = importlib.util.module_from_spec(spec)
spec.loader.exec_module(fixture)


@contextlib.contextmanager
def serve(handler):
    with ThreadingHTTPServer(("127.0.0.1", 0), handler) as server:
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            yield server.server_port
        finally:
            server.shutdown()
            thread.join()


def exercise(base, model_port):
    run_id = str(uuid.uuid4())
    project = base / "Example"
    project.mkdir()
    subprocess.run(["git", "init", "-q", "-b", "main", str(project)], check=True)
    subprocess.run(["git", "-C", str(project), "-c", "user.name=QA", "-c", "user.email=qa@example.invalid",
                    "commit", "--allow-empty", "-qm", "fixture"], check=True)
    codex = base / "codex"
    codex.mkdir()
    (codex / "config.toml").write_text(f'''model_provider = "fixture"
model = "gpt-5.4"
[analytics]
enabled = false
[model_providers.fixture]
name = "Loopback fixture"
base_url = "http://127.0.0.1:{model_port}/v1"
wire_api = "responses"
supports_websockets = false
request_max_retries = 0
stream_max_retries = 0
''')
    env = dict(os.environ, CODEX_HOME=str(codex), CLAUDE_CONFIG_DIR=str(base / "claude"),
               CUSTODIAN_RUN_ID=run_id)
    def new_thread(prompt):
        result = subprocess.run(["codex", "--no-daemon", "exec", "--json", prompt],
                                env=dict(env, HOME=str(base), OPENAI_API_KEY="loopback-fixture"),
                                cwd=project, check=True, stdin=subprocess.DEVNULL,
                                capture_output=True, text=True, timeout=90)
        return next(e["thread_id"] for e in map(json.loads, result.stdout.splitlines()) if e["type"] == "thread.started")

    thread_id = new_thread("Custodian drawer verification")
    sibling_id = new_thread("Keep this sibling transcript")
    sibling, = (codex / "sessions").rglob("*" + sibling_id + ".jsonl")
    initial_hash = hashlib.sha256(sibling.read_bytes()).hexdigest()
    db = (Path.home() / "Library/Application Support/local.custodian.drawerqa/runs" / run_id / "custodian.sqlite3")
    result = []
    class Site(SimpleHTTPRequestHandler):
        def __init__(self, *args, **kwargs):
            super().__init__(*args, directory=str(ROOT / "dist"), **kwargs)

        def do_GET(self):
            if self.path not in ("/", "/drawer-test.js"):
                return super().do_GET()
            script = self.path.endswith(".js")
            if script:
                body = (Path(__file__).with_name("session_detail.js")).read_bytes()
                config = json.dumps({"thread": thread_id, "root": str(codex), "run": run_id})
                body = b"const fixture = " + config.encode() + b";\n" + body
            else:
                body = (ROOT / "dist/index.html").read_bytes().replace(b"</body>", b'<script src="/drawer-test.js" defer></script></body>')
            self.send_response(200)
            self.send_header("Content-Type", "application/javascript" if script else "text/html; charset=utf-8")
            self.end_headers()
            self.wfile.write(body)

        def do_POST(self):
            if self.path != "/result":
                return self.send_error(404)
            result.append(self.rfile.read(int(self.headers["Content-Length"])).decode())
            self.send_response(200)
            self.end_headers()

    with serve(Site) as port:
        env["TAURI_CONFIG"] = json.dumps({"identifier":"local.custodian.drawerqa","build":{"devUrl":f"http://127.0.0.1:{port}"}})
        proc = subprocess.Popen(["cargo", "run", "--locked", "--offline", "--manifest-path", "src-tauri/Cargo.toml",
                                 "--no-default-features"], cwd=ROOT, env=env)
        try:
            deadline = time.monotonic() + 600
            while not result and proc.poll() is None and time.monotonic() < deadline:
                time.sleep(.5)
            assert result and result[0] == "PASS", result or f"window exited or timed out ({proc.poll()})"
        finally:
            if proc.poll() is None:
                proc.terminate()
                proc.wait(timeout=15)
    assert hashlib.sha256(sibling.read_bytes()).hexdigest() == initial_hash
    assert not list(codex.rglob("*" + thread_id + "*.jsonl"))
    with sqlite3.connect(db.as_uri() + "?mode=ro", uri=True) as conn:
        receipts = conn.execute("SELECT j.item,r.status,r.evidence FROM receipts r JOIN jobs j ON j.id=r.id ORDER BY r.at").fetchall()
        history = [json.loads(row[0]) for row in conn.execute("SELECT receipt FROM native_history_actions WHERE receipt IS NOT NULL ORDER BY rowid")]
        assert [(r["threadId"],r["status"]) for r in history] == [(thread_id,s) for s in ("archived","unarchived","deleted")]
    assert [(item,status) for item,status,_ in receipts] == [("cache-a","recycled"),("cache-a","restored"),("cache-a","purged")], receipts
    for _,_,raw in receipts:
        for item in json.loads(raw).get("unselectedFileChecks", []):
            assert item["unchanged"]
    print("PASS · native drawer actions, verified sibling and receipts", db, flush=True)


if __name__ == "__main__":
    if sys.platform != "darwin" or not __debug__:
        raise SystemExit("Run on macOS with Python assertions enabled")
    with tempfile.TemporaryDirectory(prefix="custodian-drawer-") as temp, serve(fixture.ModelFixture) as model_port:
        exercise(Path(temp).resolve(), model_port)
