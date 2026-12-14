"""Run against disposable native profiles only. Both model APIs are loopback fixtures."""
import hashlib
import json
import os
import platform
import subprocess
import tempfile
import threading
import uuid
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

CODEX_MARK = "codex-fixture-copper"
CLAUDE_MARK = "claude-fixture-mint"


class ModelFixture(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        if self.path.split("?")[0].endswith("/messages"):
            has_context = CLAUDE_MARK in json.dumps(body["messages"])
            text = "received " + CLAUDE_MARK if has_context else "no preceding marker"
            msg = dict(id="msg_fixture", type="message", role="assistant", model=body["model"],
                       content=[], stop_reason=None, stop_sequence=None,
                       usage=dict(input_tokens=8, output_tokens=0))
            events = [
                ("message_start", {"message": msg}),
                ("content_block_start", {"index": 0, "content_block": {"type": "text", "text": ""}}),
                ("content_block_delta", {"index": 0, "delta": {"type": "text_delta", "text": text}}),
                ("content_block_stop", {"index": 0}),
                ("message_delta", {"delta": {"stop_reason": "end_turn", "stop_sequence": None},
                                   "usage": {"output_tokens": 8}}), ("message_stop", {})]
        elif self.path.split("?")[0].endswith("/responses"):
            text = "previous marker present" if CODEX_MARK in json.dumps(body["input"]) else "marker absent"
            msg = dict(id="msg_fixture", type="message", role="assistant", status="completed",
                       content=[dict(type="output_text", text=text, annotations=[])])
            response = dict(id="resp_fixture", object="response", model=body["model"], created_at=0,
                            status="completed", output=[msg])
            events = [
                ("response.created", {"response": dict(response, status="in_progress", output=[])}),
                ("response.output_item.added", {"output_index": 0, "item": dict(msg, content=[], status="in_progress")}),
                ("response.output_text.delta", {"output_index": 0, "content_index": 0, "item_id": msg["id"], "delta": text}),
                ("response.output_item.done", {"output_index": 0, "item": msg}),
                ("response.completed", {"response": response})]
        else:
            return self.send_error(404)
        wire = "".join(f"event: {kind}\ndata: {json.dumps(dict(type=kind, **data))}\n\n" for kind, data in events).encode()
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.send_header("Content-Length", str(len(wire)))
        self.end_headers()
        self.wfile.write(wire)


def digest_tree(root):
    """Cover names, file contents (including .git), modes, and object identities."""
    digest = hashlib.sha256()
    for path in [root] + sorted(root.rglob("*")):
        stat = path.lstat()
        digest.update(json.dumps([str(path.relative_to(root)), stat.st_mode, stat.st_dev, stat.st_ino]).encode())
        if path.is_symlink():
            digest.update(os.readlink(path).encode())
        elif path.is_file():
            digest.update(hashlib.sha256(path.read_bytes()).digest())
    return digest.hexdigest()


def trial(base, port):
    project = base / "Atlas Console"
    profile = base / "user"
    codex = profile / ".codex"
    claude = profile / ".claude"
    for directory in (project, codex, claude, base / "tmp"):
        directory.mkdir(parents=True)
    url = f"http://127.0.0.1:{port}"
    env = dict(PATH=os.environ["PATH"], HOME=str(profile), CODEX_HOME=str(codex),
               CLAUDE_CONFIG_DIR=str(claude), TMPDIR=str(base / "tmp"), LANG="en_US.UTF-8",
               ANTHROPIC_BASE_URL=url, ANTHROPIC_API_KEY="synthetic-loopback-key",
               CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC="1", DISABLE_AUTOUPDATER="1",
               GIT_CONFIG_NOSYSTEM="1", GIT_OPTIONAL_LOCKS="0",
               HTTP_PROXY="http://127.0.0.1:1", HTTPS_PROXY="http://127.0.0.1:1",
               NO_PROXY="localhost,127.0.0.1")
    (codex / "config.toml").write_text(f'''model_provider = "fixture"
model = "gpt-5.4"
[analytics]
enabled = false
[model_providers.fixture]
name = "Loopback fixture"
base_url = "{url}/v1"
wire_api = "responses"
supports_websockets = false
request_max_retries = 0
stream_max_retries = 0
''')

    def run(args, check=True, stdin=None):
        result = subprocess.run(args, cwd=project, env=env, capture_output=True, text=True,
                                input=stdin, timeout=40)
        if check and result.returncode:
            raise RuntimeError((args[:4], result.returncode, result.stderr[-1200:], result.stdout[-1200:]))
        return result

    def codex_exec(*args):
        output = run(["codex", "--no-daemon", "exec", *args]).stdout
        return [json.loads(line) for line in output.splitlines() if line]

    def rpc(method, params):
        # Each query gets a fresh native server; no cached pre-deletion session.
        proc = subprocess.Popen(["codex", "--no-daemon", "app-server"], cwd=project, env=env,
                                stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
        def request(i, name, data):
            proc.stdin.write(json.dumps(dict(id=i, method=name, params=data)) + "\n")
            proc.stdin.flush()
            for line in proc.stdout:
                msg = json.loads(line)
                if msg.get("id") == i:
                    return msg
            raise RuntimeError("app-server closed")
        watchdog = threading.Timer(20, proc.kill)
        watchdog.start()
        try:
            assert "result" in request(1, "initialize", {"clientInfo": {"name": "custodian-test", "version": "1"}})
            proc.stdin.write('{"method":"initialized"}\n')
            return request(2, method, params)
        finally:
            watchdog.cancel()
            proc.terminate()
            proc.wait(timeout=8)
            proc.stdin.close()
            proc.stdout.close()

    run(["git", "init", "-q"])
    (project / "source.txt").write_text("retained source\n")
    run(["git", "add", "source.txt"])
    run(["git", "-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid",
         "commit", "-qm", "isolated fixture"])
    (project / "draft.txt").write_text("untracked handwritten acceptance note\n")
    head = run(["git", "rev-parse", "HEAD"]).stdout.strip()
    status = run(["git", "status", "--porcelain"]).stdout
    assert status.strip() == "?? draft.txt"
    claude_id = str(uuid.uuid4())
    claude_args = ["claude", "--bare", "--tools", "", "--strict-mcp-config", "--system-prompt",
                   "Fixture.", "--model", "claude-sonnet-4-6", "-p", "--output-format", "json"]
    other = json.loads(run(claude_args + ["--session-id", claude_id, CLAUDE_MARK]).stdout)
    assert other["session_id"] == claude_id and CLAUDE_MARK in other["result"]
    transcript, = (claude / "projects").rglob(claude_id + ".jsonl")
    assert CLAUDE_MARK in transcript.read_text()
    events = codex_exec("--json", CODEX_MARK)
    thread, = [str(uuid.UUID(e["thread_id"])) for e in events if e["type"] == "thread.started"]
    assert any(e["type"] == "turn.completed" for e in events)

    same_agent = codex_exec("--json", "untouched Codex sibling fixture")
    sibling, = [str(uuid.UUID(e["thread_id"])) for e in same_agent if e["type"] == "thread.started"]
    assert sibling != thread

    def read():
        return rpc("thread/read", {"threadId": thread, "includeTurns": True})

    def listed(archived):
        result = rpc("thread/list", {"archived": archived, "sourceKinds": ["exec"], "limit": 100})["result"]
        assert not result.get("nextCursor")
        return {t["id"] for t in result["data"]}

    first = read()["result"]["thread"]
    assert first["id"] == thread and Path(first["cwd"]).resolve() == project
    assert CODEX_MARK in json.dumps(first["turns"])
    record = Path(first["path"]).resolve(strict=True)
    assert codex in record.parents and thread in record.name
    sibling_thread = rpc("thread/read", {"threadId": sibling, "includeTurns": True})["result"]["thread"]
    assert "untouched Codex sibling fixture" in json.dumps(sibling_thread["turns"])
    sibling_file = Path(sibling_thread["path"]).resolve(strict=True)
    assert codex in sibling_file.parents
    sibling_hash = hashlib.sha256(sibling_file.read_bytes()).hexdigest()
    baseline = digest_tree(project), digest_tree(claude / "projects")
    def protected(stage):
        assert hashlib.sha256(sibling_file.read_bytes()).hexdigest() == sibling_hash, stage
        assert baseline == (digest_tree(project), digest_tree(claude / "projects")), stage
        assert run(["git", "rev-parse", "HEAD"]).stdout.strip() == head
        assert run(["git", "status", "--porcelain"]).stdout == status
        print(stage, "protected project, Claude transcripts and Codex sibling: unchanged", flush=True)

    def action(name, *flags, check=True):
        # UUID comes only from our new thread under the verified isolated profile.
        return run(["codex", "--no-daemon", name, *flags, thread], check=check)

    assert listed(False) == {thread, sibling} and not listed(True)
    print("native versions:", run(["codex", "--version"]).stdout.strip(), run(["claude", "--version"]).stdout.strip())
    print("fixture ids:", thread, claude_id, "Codex sibling:", sibling, "Git HEAD:", head)
    print("baseline SHA-256:", *baseline)
    action("archive")
    assert listed(False) == {sibling} and listed(True) == {thread}
    protected("archive")
    action("unarchive")
    assert listed(False) == {thread, sibling} and not listed(True)
    assert CODEX_MARK in json.dumps(read()["result"]["thread"]["turns"])
    resumed = codex_exec("resume", "--json", thread, "Did the earlier turn contain the marker?")
    assert any(e.get("thread_id") == thread for e in resumed)
    assert any(e.get("item", {}).get("text") == "previous marker present" for e in resumed)
    assert len(read()["result"]["thread"]["turns"]) >= 2
    protected("unarchive and continue")
    action("delete", "--force")
    assert listed(False) == {sibling} and not listed(True)
    assert not record.exists()
    assert not list(codex.rglob("*" + thread + "*.jsonl"))
    protected("delete")
    for method, params in [("thread/read", {"threadId": thread, "includeTurns": True}),
                           ("thread/resume", {"threadId": thread})]:
        reply = rpc(method, params)
        assert "error" in reply, (method, str(reply)[:400])
        print(method, reply["error"])
    recovery = action("unarchive", check=False)
    assert recovery.returncode != 0
    print("unarchive after delete:", recovery.returncode, recovery.stderr.strip().splitlines()[-1])
    assert listed(False) == {sibling} and not listed(True)
    protected("after recovery attempts")
    # Read the preserved Claude history into a non-persisted fork. The local
    # model checks only the request body for the original marker.
    context = json.loads(run(claude_args + ["--resume", claude_id, "--fork-session",
                             "--no-session-persistence", "Recall the previous fixture marker."]).stdout)
    assert context["result"] == "received " + CLAUDE_MARK, context.get("result")
    protected("Claude context replay")



if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Run without -O to keep identity and outcome checks enabled.")
    if platform.system() != "Darwin":
        raise SystemExit("This test covers native macOS only.")
    print("macOS", platform.mac_ver()[0], platform.machine(), flush=True)
    with tempfile.TemporaryDirectory(prefix="custodian-native-history-") as temp:
        with ThreadingHTTPServer(("127.0.0.1", 0), ModelFixture) as server:
            threading.Thread(target=server.serve_forever, daemon=True).start()
            try:
                trial(Path(temp).resolve(), server.server_port)
            finally:
                server.shutdown()
