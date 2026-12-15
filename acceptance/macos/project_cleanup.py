"""Native Tauri acceptance. Only a new disposable project and test profile are eligible."""
import hashlib
import json
import os
import select
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import threading
import time
import uuid
from pathlib import Path
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

ROOT = Path(__file__).resolve().parents[2]
DIST = ROOT / 'dist'
MIXED = ("mixed", "category", "cache-changed", "recheck")


def check(ok, reason):
    if not ok:
        raise RuntimeError(reason)


def digest(p):
    return hashlib.sha256(p.read_bytes()).digest()


def start_listener(directory, env, listeners, port=0):
    # The child owns its ephemeral socket. Closing our pipe also ends it if
    # the driver exits unexpectedly.
    code = """
import socket, sys
with socket.socket() as sock:
    sock.bind(('127.0.0.1', int(sys.argv[1])))
    sock.listen()
    print(sock.getsockname()[1], flush=True)
    sys.stdin.read()
"""
    child = subprocess.Popen([sys.executable, "-IB", "-c", code, str(port)], cwd=directory, env=env,
                             stdin=subprocess.PIPE, stdout=subprocess.PIPE)
    listeners.append(child)
    check(select.select([child.stdout], [], [], 5)[0], "fixture listener timed out")
    port = child.stdout.readline().strip()
    check(port.isdigit(), "fixture listener could not bind loopback")
    return int(port)


def verify_listeners(listeners, ports):
    for child, port in zip(listeners, ports):
        check(child.poll() is None, "fixture listener exited")
        probe = subprocess.run(["/usr/sbin/lsof", "-nP", "-a", "-p", str(child.pid),
                                "-iTCP:" + str(port), "-sTCP:LISTEN", "-Fpn"],
                               capture_output=True, text=True, timeout=5)
        fields = [line for line in probe.stdout.splitlines() if line.startswith(("p", "n"))]
        check(probe.returncode == 0 and not probe.stderr and
              fields == ["p" + str(child.pid), "n127.0.0.1:" + str(port)],
              "fixture listener identity or endpoint changed")


def build_cache(root, env, number):
    config = dict(compilerOptions=dict(incremental=True, noEmit=True), files=["index.ts"])
    (root / "tsconfig.json").write_text(json.dumps(config))
    (root / "index.ts").write_text(f"export const sample = {number};\n")
    node = shutil.which("node")
    check(node, "Node.js is required to build the TypeScript fixture")
    subprocess.run([node, ROOT / "node_modules/.bin/tsc", "-p", "tsconfig.json"],
                   cwd=root, env=env, check=True, timeout=30)
    cache = root / "tsconfig.tsbuildinfo"
    check(cache.is_file() and cache.stat().st_size, "compiler did not emit the cache")
    protected = [root / "tsconfig.json", root / "index.ts"]
    if number == 1:
        # Only the registration exists. No checkout outside the selected
        # project is created or authorized by this test.
        registration = root / ".git/worktrees/example"
        registration.mkdir(parents=True)
        (registration / "HEAD").write_text("ref: refs/heads/worktree-placeholder\n")
        (registration / "commondir").write_text("../..\n")
        (registration / "gitdir").write_text(str(root.parent / "worktree-placeholder/.git") + "\n")
        (registration / "rebase-merge").mkdir()
        protected.extend(p for p in registration.iterdir() if p.is_file())
        (root / "tsconfig.notes.json").write_text(json.dumps(config))
        (root / "tsconfig.notes.tsbuildinfo").write_text("Handwritten notes, not a cache")
        protected.extend([root / "tsconfig.notes.json", root / "tsconfig.notes.tsbuildinfo"])
    for folder in ("dist", "node_modules"):
        (root / folder).mkdir()
        file = root / folder / "keep.txt"
        file.write_text("Reusable by a different session")
        protected.append(file)
    return cache, protected


def disk_image(base, output):
    # Convert synthetic raw bytes without attaching or mounting a volume.
    source = base / "fixture.img"
    source.write_bytes(os.urandom(128*1024))
    subprocess.run(["/usr/bin/hdiutil","convert",source,"-format","UDZO","-o",output],
                   check=True,timeout=15,capture_output=True)


def fixture(base, recommend, mixed=False):
    project = base / "Example"
    env = dict(HOME=str(base), PATH="/usr/bin:/bin:/usr/sbin:/sbin",
               DEVELOPER_DIR=os.environ.get("DEVELOPER_DIR", "/Library/Developer/CommandLineTools"),
               CODEX_HOME=str(base / "codex"), CLAUDE_CONFIG_DIR=str(base / "claude"),
               CUSTODIAN_RUN_ID=str(uuid.uuid4()))
    projects = [project, base / "second" / "Example"] if recommend else [project]
    retained = []
    eligible = {}
    for number, root in enumerate(projects, 1):
        root.mkdir(parents=True)
        subprocess.run(["git", "init", "-q"], env=env, cwd=root, check=True)
        (root / ".gitignore").write_text("release/\n" + ("*.tsbuildinfo\ndist/\nnode_modules/\n" if mixed else ""))
        (root / "package.json").write_text(json.dumps(dict(name="lab", version="2.0.0",
            build=dict(directories=dict(output="release")))))
        (root / "notes.md").write_text("Retain")
        output = root / "release"
        output.mkdir()
        current = output / "lab-2.0.0.dmg"
        disk_image(base,current)
        retained.extend([current, root / "notes.md", root / "package.json", root / ".gitignore"])
        if recommend:
            unknown = output / "lab-0.1.0.dmg"
            unknown.write_bytes(os.urandom(16384))
            retained.append(unknown)
        versions = ["1.0.0", "0.9.0"] if recommend and root == project else ["1.0.0"]
        for version in versions:
            target = output / f"lab-{version}.dmg"
            disk_image(base,target)
            eligible[target] = digest(target)
        if mixed:
            cache, protected = build_cache(root, env, number)
            retained.extend(protected)
            if root == project:
                eligible[cache] = digest(cache)
            else:
                retained.append(cache)
    release = project / "release"
    old = release / "lab-1.0.0.dmg"
    codex = base / "codex/sessions"
    codex.mkdir(parents=True)
    claude = base / "claude/projects/test"
    claude.mkdir(parents=True)
    # Each project is referenced by both providers. Same basename and same
    # artifact name across roots must neither collapse nor duplicate targets.
    for root in (projects if recommend else [project, project]):
        key = str(uuid.uuid4())
        record = codex / f"rollout-2026-12-01T01-00-00-{key}.jsonl"
        header = (json.dumps(dict(type="session_meta", payload=dict(id=key, cwd=str(root), name="Lab")))+"\n").encode()
        if mixed and root != project:
            # One raw block inside a standard single-segment Zstandard frame.
            zst = bytes.fromhex("28b52ffd a0") + len(header).to_bytes(4, "little")
            record.with_suffix(".jsonl.zst").write_bytes(zst + (len(header)*8+1).to_bytes(3,"little") + header)
            continue
        record.write_bytes(header)
        (claude / f"{key}.jsonl").write_text(json.dumps(
            dict(type="custom-title", sessionId=key, cwd=str(root), customTitle="Lab"))+"\n")
    controls = {p: digest(p) for p in [*retained, *codex.iterdir(), *claude.iterdir()]}
    original = eligible[old]
    return env, project, release, old, eligible, controls, original


def exercise(work):
    simple = "--simple" in sys.argv
    recommend = simple or any(flag in sys.argv for flag in ("--recommend", "--mixed", "--recheck"))
    result = []
    mode = "move"
    nonce = uuid.uuid4().hex
    driver = Path(__file__).with_name("simple_cleanup.js" if simple else "project_cleanup.js").read_bytes()

    class Endpoint(BaseHTTPRequestHandler):
        def log_message(self, *unused):
            pass

        def do_GET(self):
            if self.path in ("/", "/index.html"):
                content = (DIST / "index.html").read_bytes().replace(
                    b"</body>", b'<script defer src="/case.js"></script></body>')
                if not simple:
                    # Select the workbench before the app module runs. Its CSS
                    # must also be available to the compact viewport check.
                    css = next((DIST / "assets").glob("main-*.css")).name
                    head = f'<head><script src="/route.js"></script><link rel="stylesheet" href="/assets/{css}">'
                    content = content.replace(b"<head>", head.encode())
                kind = "text/html"
            elif self.path == "/route.js":
                content = b"location.hash='legacy';"
                kind = "application/javascript"
            elif self.path == "/case.js":
                config = dict(mode=mode, root=str(project), nonce=nonce, run=env["CUSTODIAN_RUN_ID"],
                              targets=[str(p) for p in eligible], ports=ports)
                content = ("const qa="+json.dumps(config)+";\n").encode()+driver
                kind = "application/javascript"
            elif self.path in ("/logo.png", "/agents/gemini.png", "/agents/codex.png", "/agents/claude.svg"):
                content = (DIST / self.path[1:]).read_bytes()
                kind = "image/png" if self.path.endswith(".png") else "image/svg+xml"
            elif self.path in assets:
                content = assets[self.path].read_bytes()
                kind = "text/css" if self.path.endswith(".css") else "application/javascript"
            else:
                return self.send_error(404)
            self.send_response(200)
            self.send_header("Content-Type", kind+"; charset=utf-8")
            self.send_header("Cache-Control", "no-store")
            self.end_headers()
            self.wfile.write(content)

        def do_POST(self):
            if self.path != "/"+nonce:
                return self.send_error(404)
            body = self.rfile.read(min(int(self.headers["Content-Length"]), 256)).decode()
            if mode == "recheck" and body == "stage-replace" and not checked:
                previous = listeners.pop(0)
                previous.stdin.close()
                previous.wait(timeout=5)
                previous.stdout.close()
                port = start_listener(project, env, listeners, ports[0])
                listeners.insert(0, listeners.pop())
                check(port == ports[0] and previous.pid != listeners[0].pid, "replacement failed")
                verify_listeners(listeners, ports)
                checked.append(body)
            if mode in ("changed", "cache-changed") and body=="stage-change":
                target = project / "tsconfig.tsbuildinfo" if mode == "cache-changed" else old
                target.chmod(0o400)
                checked.append(body)
            if recommend and body in ("stage-cancelled", "stage-before", "stage-executed"):
                try:
                    verify_listeners(listeners, ports)
                    check(all(digest(p) == h for p, h in controls.items()), "control changed")
                    for p, sha in eligible.items():
                        excluded = ((mode == "exclude" and p.name == "lab-0.9.0.dmg") or
                                    (mode == "category" and p.suffix == ".dmg"))
                        if body == "stage-executed" and not excluded:
                            check(not os.path.lexists(p), "selected path still present")
                        else:
                            check(digest(p) == sha, "unexpected move or change")
                except (RuntimeError, OSError, subprocess.TimeoutExpired):
                    result.append("unexpected file or listener state " + body)
                    return self.send_error(409)
                checked.append(body)
            if body == "moved":
                check(not old.exists(), "expected path still present")
                check(all(digest(p)==h for p,h in controls.items()), "control changed")
            if body.startswith("stage-"): print(body,flush=True)
            else: result.append(body)
            self.send_response(200)
            self.end_headers()

    assets = {"/assets/"+p.name:p for p in (DIST/"assets").iterdir() if p.suffix in (".js",".css")}
    with ThreadingHTTPServer(("127.0.0.1",0), Endpoint) as server:
        threading.Thread(target=server.serve_forever,daemon=True).start()
        identifier = "local.custodian.simpleqa" if simple else "local.custodian.projectqa"
        cfg = dict(identifier=identifier, build=dict(devUrl=f"http://127.0.0.1:{server.server_port}"))
        build_env = dict(os.environ, TAURI_CONFIG=json.dumps(cfg))
        subprocess.run(["cargo","build","--release","--offline","--locked","--no-default-features",
            "--manifest-path","src-tauri/Cargo.toml"],env=build_env,cwd=ROOT,check=True)
        binary = Path(build_env.get("CARGO_TARGET_DIR",ROOT/"src-tauri/target"))/"release/custodian"
        stages=[("move","moved"),("conflict","blocked"),("restore","restored")]
        if simple:
            stages = [("recommend", "recovered"), ("exclude", "recovered")]
        elif recommend:
            stages = [("mixed", "recovered"), ("category", "recovered")]
            if "--mixed" not in sys.argv:
                stages = [("recommend", "recovered"), ("exclude", "recovered")] + stages
            if "--repeat" in sys.argv:
                stages *= 5
            if "--mixed" not in sys.argv:
                stages.append(("changed", "invalidated"))
            stages.append(("cache-changed", "invalidated"))
            stages.append(("recheck", "rechecked"))
        if "--recheck" in sys.argv:
            stages = [("recheck", "rechecked")]
        if "--cancel" in sys.argv:
            stages.append(("cancel","cancelled"))
        if "--watch" in sys.argv:
            stages.extend([("watch","closing"),("revoke","revoked")])
        if "--service" in sys.argv:
            stages.append(("service","stopped"))
        for index,(mode,expected) in enumerate(stages):
            result.clear()
            checked = []
            # A restored item can receive a delayed metadata update. Separate
            # happy paths from the explicit stale-file regression below.
            if index == 0 or mode in ("recommend", "exclude", "changed", *MIXED):
                base = work / str(index)
                env, project, release, old, eligible, controls, original = fixture(base, recommend, mode in MIXED)
            if mode=="conflict":
                old.write_bytes(b"new file")
            if mode=="cancel":
                with (release/"lab-0.2.0.dmg").open("xb") as large:
                    large.seek(256*1024*1024 - 512)
                    large.write(old.read_bytes()[-512:])
            # Keep a genuine second compiler cache open for the whole scan,
            # confirmation and restore. It must never be actionable.
            held = (base / "second/Example/tsconfig.tsbuildinfo").open("rb") if mode in MIXED else None
            proc = None
            listeners, ports = [], []
            try:
                if mode in MIXED:
                    ports = [start_listener(cwd, env, listeners) for cwd in (project, base)]
                    verify_listeners(listeners, ports)
                start=time.monotonic()
                proc=subprocess.Popen([binary],cwd=base,env=env)
                while not result and proc.poll() is None and time.monotonic()-start<50:
                    time.sleep(.05)
                if result!=[expected]:
                    print('target',old.exists(),'original',old.exists() and digest(old)==original)
                check(result==[expected], f"{mode} result {result}, exit {proc.poll()}")
                verify_listeners(listeners, ports)
                check(all(digest(p)==h for p,h in controls.items()),"control changed")
                if mode=="recheck":
                    check(checked==["stage-replace"], "missing replacement")
                    check(all(digest(p)==h for p,h in eligible.items()), "unexpected move on rescan")
                if mode in ("recommend", "exclude", "mixed", "category"):
                    checkpoints = ["stage-cancelled"] if mode == "exclude" else []
                    check(checked == checkpoints + ["stage-before", "stage-executed"], "missing checks")
                    check(all(digest(p) == h for p, h in eligible.items()), "restored digest mismatch")
                if mode in ("changed", "cache-changed"):
                    check(checked == ["stage-change"],"metadata probe missing")
                    check(all(digest(p)==h for p,h in eligible.items()),"stale selection moved")
                if mode=="conflict":
                    check(old.read_bytes()==b"new file","conflicting file replaced")
                    old.rename(project/"retained-conflict")
                if mode=="restore":
                    check(digest(old)==original, "restored digest mismatch")
                if mode in ("watch","revoke","service"):
                    locations=[p/"Library/Application Support"/identifier/"runs"/env["CUSTODIAN_RUN_ID"] for p in [base,Path.home()]]
                    db=next(p for p in locations if (p/"custodian.sqlite3").is_file())
                if mode=="revoke":
                    with sqlite3.connect((db/"custodian.sqlite3").as_uri()+"?mode=ro",uri=True) as conn:
                        data=json.loads(conn.execute("select value from settings where key='project_watches'").fetchone()[0])
                        check(data["projects"]==[], "watch was not revoked")
                if mode=="service":
                    with sqlite3.connect((db/"custodian.sqlite3").as_uri()+"?mode=ro",uri=True) as conn:
                        r=conn.execute("select status,evidence from receipts where status='stopped'").fetchall()
                        check(len(r)==1,"unexpected stop count")
                        evidence=json.loads(r[0][1])["operation"]
                        check(evidence["processExitedWithin10s"] and evidence["lateCheckMs"]>=30000,"timing mismatch")
                        check(evidence["controlAfter"]["verified"] and not evidence["lateCheck"]["listenerPids"],"unexpected endpoint")
                        for role in ("before","controlAfter"):
                            item=evidence[role]
                            found=subprocess.run(["/usr/sbin/lsof","-nP","-a","-iTCP:"+str(item["port"]),"-sTCP:LISTEN","-Fpn"],text=True,capture_output=True)
                            expected_pids="p"+str(item["pid"]) if role=="controlAfter" else ""
                            pids=[line for line in found.stdout.splitlines() if line.startswith("p")]
                            endpoints=[line for line in found.stdout.splitlines() if line.startswith("n")]
                            if role=="controlAfter":
                                check(found.returncode==0 and pids==[expected_pids] and endpoints==["n127.0.0.1:"+str(item["port"])],"control endpoint changed")
                            else:
                                check(found.returncode==1 and not found.stdout,"target still listening")
                            check(not found.stderr,"incomplete external port check")
                        check(all(item["unchanged"] for item in json.loads(r[0][1])["unselectedFileChecks"]),"unselected fixture changed")
                        print("service early/late ms",evidence["firstCheckMs"],evidence["lateCheckMs"],flush=True)
                if mode=="watch":
                    event=db/"window-events.jsonl"
                    def closed():
                        return json.loads(event.read_text().splitlines()[-1])["event"]=="destroyed"
                    for _ in range(50):
                        if closed():break
                        time.sleep(.1)
                    check(closed(),"webview was not destroyed")
                    changed=release/"fresh.txt"
                    changed.write_text("fixture")
                    readings=[]
                    with sqlite3.connect((db/"custodian.sqlite3").as_uri()+"?mode=ro",uri=True) as conn:
                        for _ in range(75):
                            check(proc.poll() is None,"background process exited")
                            readings.append(subprocess.check_output(["ps","-p",str(proc.pid),"-o","rss=,%cpu="],text=True).split())
                            data=json.loads(conn.execute("select value from settings where key='project_watches'").fetchone()[0])
                            if data["projects"][0]["changed"]:break
                            time.sleep(1)
                    check(data["projects"][0]["changed"] and closed(),"missing background observation")
                    check(changed.read_text()=="fixture","unselected file changed")
                    print("closed main process samples",len(readings),"RSS KiB first/last",readings[0][0],readings[-1][0],
                        "cpu% final",readings[-1][1],flush=True)
                print("PASS",mode,"elapsed",round(time.monotonic()-start,2),"controls",len(controls),flush=True)
            finally:
                if held:
                    held.close()
                for child in listeners:
                    child.stdin.close()
                    child.stdout.close()
                for child in listeners:
                    try:
                        child.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        child.terminate()
                        child.wait(timeout=5)
                if proc is not None and proc.poll() is None:
                    proc.terminate()
                    proc.wait(timeout=15)
        server.shutdown()


if __name__ == "__main__":
    check(sys.platform=="darwin","macOS required")
    with tempfile.TemporaryDirectory(prefix="custodian-project-") as temp:
        exercise(Path(temp).resolve())
