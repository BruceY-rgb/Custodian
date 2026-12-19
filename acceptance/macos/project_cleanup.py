"""Native Tauri acceptance. Only a new disposable project and test profile are eligible."""
import automatic_fixture
import space_fixture
import shared_fixture
import reuse_fixture
import tool_fixture
import cargo_fixture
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
# A process listing alone can take over five seconds on a saturated host.
# This only extends observer deadlines. User-facing timers and assertions stay fixed.
WAIT_FACTOR = 8 if os.getloadavg()[0] > 2 * (os.cpu_count() or 1) else 1
MIXED = ("mixed", "category", "cache-changed", "recheck")


def check(ok, reason):
    if not ok:
        raise RuntimeError(reason)


def digest(p):
    if p.is_dir():
        return [(f.relative_to(p), f.stat().st_ino, hashlib.sha256(f.read_bytes()).digest())
                for f in sorted(p.rglob("*")) if f.is_file()]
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
    check(select.select([child.stdout], [], [], 5*WAIT_FACTOR)[0], "fixture listener timed out")
    port = child.stdout.readline().strip()
    check(port.isdigit(), "fixture listener could not bind loopback")
    return int(port)


def verify_listeners(listeners, ports):
    for child, port in zip(listeners, ports):
        check(child.poll() is None, "fixture listener exited")
        probe = subprocess.run(["/usr/sbin/lsof", "-nP", "-a", "-p", str(child.pid),
                                "-iTCP:" + str(port), "-sTCP:LISTEN", "-Fpn"],
                               capture_output=True, text=True, timeout=5*WAIT_FACTOR)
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
    review = "--review" in sys.argv
    check(not review or len(sys.argv) == 2, "run --review on its own")
    simple = review or "--simple" in sys.argv
    recommend = simple or any(flag in sys.argv for flag in ("--recommend", "--mixed", "--recheck"))
    result = []
    mode = "move"
    nonce = uuid.uuid4().hex
    driver = Path(__file__).with_name("simple_cleanup.js" if simple else "project_cleanup.js").read_bytes()

    if review:
        lab = ROOT / "experiments/scan-review"
        driver = (lab / "selection.js").read_bytes() + b"\n" + (lab / "native.js").read_bytes()

    class Endpoint(BaseHTTPRequestHandler):
        def log_message(self, *unused):
            pass

        def do_GET(self):
            if self.path in ("/", "/index.html"):
                content = (DIST / "index.html").read_bytes().replace(
                    b"</body>", b'<script defer src="/case.js"></script></body>')
                kind = "text/html"
            elif self.path == "/case.js":
                config = dict(mode=mode, root=str(project), nonce=nonce, run=env["CUSTODIAN_RUN_ID"],
                              targets=[str(p) for p in eligible], ports=ports, waitFactor=stage_wait)
                if review:
                    config["proofs"] = [initial[p] for p in eligible]
                content = ("const qa="+json.dumps(config)+";\n").encode()+driver
                kind = "application/javascript"
            elif self.path in ("/logo.png", "/agents/gemini.png", "/agents/codex.png", "/agents/claude.svg", "/agents/cursor.svg", "/agents/mcp.svg", "/agents/vscode.png", "/agents/docker.png"):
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
            if mode in ("review","preferences") and body in ("stage-hold", "stage-release", "stage-only-A"):
                a, b, c = eligible
                if body == "stage-hold":
                    busy.append(b.open("rb"))
                if body == "stage-release":
                    busy.pop().close()
                if body == "stage-only-A":
                    check(not os.path.lexists(a), "A did not move")
                else:
                    check(proof(a) == initial[a], "A changed early")
                check(all(proof(p) == initial[p] for p in (b, c)), "B or C changed")
                checked.append(body)
            if mode in ("daily-changed","space-changed","shared-changed","reuse-changed") and body == "stage-tamper":
                for original_file in evidence_files:
                    check(digest(original_file) == controls[original_file], "evidence changed early")
                    if mode in ("space-changed","shared-changed","reuse-changed"):
                        # Corrupt only the backup, keeping the length and candidate untouched.
                        with original_file.open("r+b") as f:
                            f.seek(-1, os.SEEK_END)
                            value = f.read(1)[0]
                            f.seek(-1, os.SEEK_END)
                            f.write(bytes([value ^ 1]))
                    else:
                        with original_file.open("ab") as f:
                            f.write(b"changed")
                    controls[original_file] = digest(original_file)
                checked.append(body)
            if mode=="build-changed" and body=="stage-inject":
                check(cargo_fixture.proof(old)==initial_tree, "premature move")
                (old/"debug/note.o").write_text("only copy")
                checked.append(body)
            if mode == "tools-editors" and body == "stage-exit-editors":
                check(len(editors)==2 and all(child.poll() is None for child in editors), "missing editor fixtures")
                for child in editors:
                    child.stdin.close()
                    child.wait(timeout=5)
                checked.append(body)
            if mode == "tools-cursor" and body == "stage-inject":
                profile = base / "Library/Application Support/Cursor/User/profiles/example/extensions.json"
                check(digest(old) == eligible[old], "premature Cursor extension move")
                entries = json.loads(profile.read_text())
                entries.append({"relativeLocation": old.name})
                profile.write_text(json.dumps(entries))
                controls[profile] = digest(profile)
                checked.append(body)
            if mode == "tools-unmark" and body == "stage-inject":
                marker = base / ".vscode/extensions/.obsolete"
                check(digest(old) == eligible[old], "premature extension move")
                marker.write_text("{}")
                controls[marker] = digest(marker)
                checked.append(body)
            if mode == "tools-changed" and body == "stage-inject":
                check(digest(old) == eligible[old], "premature move")
                m = old.stat()
                backup = base / "prior"
                old.rename(backup)
                old.write_bytes(backup.read_bytes())
                os.utime(old, ns=(m.st_atime_ns, m.st_mtime_ns))
                controls[backup] = eligible[old]
                check(old.stat().st_ino != m.st_ino, "replacement failed")
                initial_files[old] = (old.stat().st_dev, old.stat().st_ino)
                checked.append(body)
            if mode in ("resume","build-resume","tools-resume") and body == "stage-conflict":
                check(old.read_bytes() == b"new file", "recovery overwrote new file")
                old.rename(project / "protected-new-file")
                checked.append(body)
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
            if mode in ("changed", "cache-changed", "partial") and body=="stage-change":
                target = project / "tsconfig.tsbuildinfo" if mode == "cache-changed" else old
                target.chmod(0o400)
                checked.append(body)
            if recommend and body in ("stage-cancelled", "stage-before", "stage-executed"):
                try:
                    verify_listeners(listeners, ports)
                    check(all(digest(p) == h for p, h in controls.items()), "control changed")
                    for p, sha in eligible.items():
                        excluded = ((mode == "partial" and p == old) or
                                    (mode == "auto" and p.suffix == ".dmg") or
                                    (mode == "exclude" and p.name == "lab-0.9.0.dmg") or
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

    print("Observer timeout multiplier", WAIT_FACTOR, flush=True)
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
        if review:
            stages = [("review", "recovered")]
        elif simple:
            rounds = 5 if "--repeat" in sys.argv else 1
            stages = [("auto", "recovered"), ("exclude", "recovered")] * rounds
            stages += [("partial", "recovered"), ("preferences", "moved-A"), ("resume", "restored")]
            builds = [("build","moved"), ("build-resume","restored"), ("build-changed","skipped")]
            ordinary = [("daily","recovered"), ("daily-changed","skipped")]
            space = [("space","recovered"), ("space-changed","skipped")]
            shared = [("shared","recovered"), ("shared-changed","skipped")]
            reuse = [("reuse","recovered"), ("reuse-changed","skipped")]
            tools = [("tools","recovered"), ("tools-editors","rescanned"), ("tools-changed","skipped"), ("tools-unmark","skipped"), ("tools-cursor","skipped"), ("tools-move","moved"), ("tools-resume","restored"), ("tools-bulk","previewed")]
            if "--tools-only" in sys.argv:
                stages = tools
            elif "--reuse-only" in sys.argv:
                stages = reuse
            elif "--shared-only" in sys.argv:
                stages = shared
            elif "--space-only" in sys.argv:
                stages = space
            elif "--daily-only" in sys.argv:
                stages = ordinary
            elif "--build-only" in sys.argv:
                stages = builds
            else:
                stages.extend(builds + ordinary + space + shared + reuse + tools)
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
            # Moving a full tool selection includes per-file lsof checks and undo.
            stage_wait = WAIT_FACTOR * (4 if mode in ("tools", "tools-bulk") else 1)
            result.clear()
            checked = []
            # A restored item can receive a delayed metadata update. Separate
            # happy paths from the explicit stale-file regression below.
            if index == 0 or mode in ("tools-bulk","tools","tools-editors","tools-move","tools-changed","tools-unmark","tools-cursor","space","space-changed","shared","shared-changed","reuse","reuse-changed","daily","daily-changed","build", "build-changed", "auto", "partial", "preferences", "recommend", "exclude", "changed", *MIXED):
                base = work / str(index)
                env, project, release, old, eligible, controls, original = fixture(base, recommend, mode in MIXED or mode == "auto")
            if mode in ("tools","tools-editors","tools-move","tools-changed","tools-unmark","tools-cursor"):
                controls.update(eligible)
                generated, protected = tool_fixture.seed(base, editors=True)
                if mode == "tools":
                    extra_tools, extra_controls = tool_fixture.browser_caches(base)
                    marked = [extra_tools[0], extra_tools[2], extra_tools[5], extra_tools[5]/"index"]
                    generated.extend(extra_tools)
                    protected.extend(extra_controls)
                old = next(p for p in generated if "CachedExtensionVSIXs" in p.parts)
                removed, extra = tool_fixture.extensions(base)
                cursor_removed, cursor_extra = tool_fixture.extensions(base, "Cursor")
                protected.extend(extra + cursor_extra)
                generated.extend([removed, cursor_removed])
                if mode=="tools-unmark":
                    old = removed
                if mode=="tools-cursor":
                    old = cursor_removed
                original = digest(old)
                if mode != "tools":
                    protected.extend(p for p in generated if p != old)
                    generated = [old]
                eligible = {p:digest(p) for p in generated}
                initial_files = {p:(p.stat().st_dev,p.stat().st_ino) for p in generated}
                controls.update({p:digest(p) for p in protected})
            if mode == "tools-bulk":
                controls.update(eligible)
                generated, protected = tool_fixture.seed(base, editors=True)
                controls.update({p:digest(p) for p in generated + protected})
                eligible = {p:digest(p) for p in tool_fixture.large_cache(base)}
                # Include the existing Code web cache in the full group.
                web = next(p for p in generated if "/Code/Cache/" in str(p))
                eligible[web] = controls.pop(web)
            if mode == "tools-resume":
                check(not os.path.lexists(old), "expected missing cache")
                old.write_bytes(b"new file")
            if mode in ("daily","daily-changed","space","space-changed","shared","shared-changed","reuse","reuse-changed"):
                controls.update(eligible)
                root = base / "Daily"
                root.mkdir()
                subprocess.run(["git","init","-q"], cwd=root, env=env, check=True)
                key = str(uuid.uuid4())
                record = base / "codex/sessions" / f"rollout-{key}.jsonl"
                record.write_text(json.dumps(dict(type="session_meta",payload=dict(id=key,cwd=str(root))))+"\n")
                if mode.startswith("reuse"):
                    generated,evidence_files = reuse_fixture.reuse(base,env)
                    allocated = sum(p.stat().st_blocks*512 for p in generated)
                    print("reuse logical/allocated", sum(p.stat().st_size for p in generated), allocated, flush=True)
                    for directory in ("Rust","Yarn","Pnpm",".yarn","Library/pnpm/store","codex"):
                        controls.update({p:digest(p) for p in (base/directory).rglob("*") if p.is_file() and ".git" not in p.parts and p not in generated})
                elif mode.startswith("shared"):
                    generated,evidence_files = shared_fixture.shared(base,env)
                    allocated = sum(p.stat().st_blocks*512 for p in generated)
                    check(allocated>=4*1024*1024,"small shared sample")
                    for directory in (base/".npm", base/"0",base/"1", base/"codex"):
                        controls.update({p:digest(p) for p in directory.rglob("*") if p.is_file() and ".git" not in p.parts and p not in generated})
                elif mode.startswith("space"):
                    generated, evidence_files = space_fixture.large(root,env,base)
                    allocated = sum(p.stat().st_blocks*512 for p in generated)
                    check(allocated>=32*1024*1024, "small sample")
                    print("space logical/allocated", sum(p.stat().st_size for p in generated), allocated, flush=True)
                else:
                    generated = automatic_fixture.daily(root,env,base)
                    evidence_files = [generated[0].with_suffix(".rlib"), root/"package-lock.json", root/"sample.ts", root/"sample.js"]
                eligible = {p:digest(p) for p in generated}
                initial_files = {p:(p.stat().st_dev,p.stat().st_ino) for p in generated}
                controls[record] = digest(record)
                controls.update({p:digest(p) for p in root.rglob("*") if p.is_file() and ".git" not in p.parts and p not in eligible})
            if mode in ("build","build-changed"):
                controls.update(eligible)
                cargo_fixture.seed(project)
                old = cargo_fixture.build(binary,env,project)
                cargo_fixture.settle(old)
                initial_tree = cargo_fixture.proof(old)
                eligible = {old:None}
                controls.update({p:digest(p) for p in [project/f for f in (".gitignore","Cargo.toml","Cargo.lock","src/lib.rs")]})
            if mode == "build-resume":
                check(not os.path.lexists(old),"build was not moved")
                source = project/"src/lib.rs"
                source.write_text("pub fn changed() {}")
                controls[source] = digest(source)
                old.write_bytes(b"new file")
            if mode in ("review", "preferences"):
                def proof(p):
                    stat = p.stat()
                    return f"{stat.st_dev}:{stat.st_ino}:{digest(p).hex()}"
                controls.update(eligible)
                eligible, busy = {}, []
                for i, name in enumerate("ABC", 2):
                    root = base / name / "Example"
                    root.mkdir(parents=True)
                    subprocess.run(["git", "init", "-q"], cwd=root, env=env, check=True)
                    ignore = root / ".gitignore"
                    ignore.write_text("*.tsbuildinfo\ndist/\nnode_modules/\n")
                    cache, keep = build_cache(root, env, i)
                    key = str(uuid.uuid4())
                    record = base / "codex/sessions" / f"rollout-{key}.jsonl"
                    record.write_text(json.dumps(dict(type="session_meta", payload=dict(id=key, cwd=str(root))))+"\n")
                    controls.update({p: digest(p) for p in [ignore, record, *keep]})
                    eligible[cache] = digest(cache)
                initial = {p: proof(p) for p in eligible}
            if mode=="resume":
                old = next(iter(eligible))
                check(not os.path.lexists(old), "expected A absent")
            if mode in ("conflict", "resume"):
                old.write_bytes(b"new file")
            if mode=="cancel":
                with (release/"lab-0.2.0.dmg").open("xb") as large:
                    large.seek(256*1024*1024 - 512)
                    large.write(old.read_bytes()[-512:])
            # Keep a genuine second compiler cache open for the whole scan,
            # confirmation and restore. It must never be actionable.
            held = (base / "second/Example/tsconfig.tsbuildinfo").open("rb") if mode in MIXED or mode == "auto" else None
            proc = None
            listeners, ports = [], []
            editors = []
            try:
                if mode == "tools-editors":
                    # Use a local executable. Copying a signed system binary under
                    # a different name can cause macOS to terminate it on launch.
                    stub = base / "editor-fixture"
                    subprocess.run(["/usr/bin/cc","-x","c","-o",stub,"-"], env=env, check=True,
                        input=b"#include <unistd.h>\nint main(void){char c; return read(0,&c,1)<0;}\n")
                    for app, folder in [("Visual Studio Code","Code"), ("Cursor","Cursor")]:
                        binary_path = base / f"{app}.app/Contents/MacOS/Electron"
                        binary_path.parent.mkdir(parents=True)
                        shutil.copy(stub, binary_path)
                        editors.append(subprocess.Popen([binary_path], env=env, stdin=subprocess.PIPE,
                            cwd=base / "Library/Application Support" / folder))
                    check(all(proc.poll() is None for proc in editors), "editor fixture failed to start")
                if mode in MIXED:
                    ports = [start_listener(cwd, env, listeners) for cwd in (project, base)]
                    verify_listeners(listeners, ports)
                start=time.monotonic()
                proc=subprocess.Popen([binary],cwd=base,env=env)
                while not result and proc.poll() is None and time.monotonic()-start<50*stage_wait:
                    time.sleep(.05)
                if result!=[expected]:
                    print('target',old.exists(),'original',old.is_file() and digest(old)==original)
                check(result==[expected], f"{mode} result {result}, exit {proc.poll()}")
                verify_listeners(listeners, ports)
                check(all(digest(p)==h for p,h in controls.items()),"control changed")
                if mode in ("daily","daily-changed","space","space-changed","shared","shared-changed","reuse","reuse-changed"):
                    if mode.startswith(("space","shared","reuse")):
                        locations=[p/"Library/Application Support"/identifier/"runs"/env["CUSTODIAN_RUN_ID"] for p in [base,Path.home()]]
                        db=next(p for p in locations if (p/"custodian.sqlite3").is_file())
                        with sqlite3.connect((db/"custodian.sqlite3").as_uri()+"?mode=ro",uri=True) as conn:
                            rows = conn.execute("select state,receipt from project_actions").fetchall()
                        expected_state = "restored" if mode in ("space","shared","reuse") else "skipped"
                        check(len(rows)==len(eligible) and all(state==expected_state for state,_ in rows),"unexpected large file receipts")
                        receipts = [json.loads(r) for _,r in rows]
                        check({r["path"] for r in receipts}=={str(p) for p in eligible},"receipt paths")
                        check(sum(r["bytes"] for r in receipts)==allocated,"receipt bytes")
                        if mode in ("space","shared","reuse"):
                            print(mode,"total moved, volume delta (unattributed)", allocated,
                                  sum(r["recycleReceipt"]["freeDelta"] for r in receipts), flush=True)
                    check(checked == (["stage-tamper"] if mode.endswith("-changed") else ["stage-before","stage-executed"]), "missing daily checkpoint")
                    check(all(digest(p)==h and (p.stat().st_dev,p.stat().st_ino)==initial_files[p] for p,h in eligible.items()), "unexpected move or incorrect restoration")
                if mode == "tools-bulk":
                    check(all(digest(p)==h for p,h in eligible.items()),"preview modified cache")
                    check(sum(p.stat().st_size for p in eligible)>512*1024*1024, "small stress fixture")
                if mode.startswith("tools"):
                    locations = [p/"Library/Application Support"/identifier/"runs"/env["CUSTODIAN_RUN_ID"] for p in [base,Path.home()]]
                    db = next(p/"custodian.sqlite3" for p in locations if (p/"custodian.sqlite3").is_file())
                    with sqlite3.connect(db.as_uri()+"?mode=ro",uri=True) as conn:
                        actions = conn.execute("select state,receipt from project_actions").fetchall()
                    state = {"tools-changed":"skipped","tools-unmark":"skipped","tools-cursor":"skipped","tools-move":"moved"}.get(mode,"restored")
                    if mode == "tools-editors":
                        check(not actions and checked == ["stage-exit-editors"] and digest(old)==original,"unexpected editor action")
                    elif mode=="tools-bulk":
                        check(not actions,"preview should not create a receipt")
                    else:
                        check(len(actions)==len(eligible) and all(s==state for s,_ in actions),"tool receipts")
                        check({json.loads(r)["path"] for _,r in actions}=={str(p) for p in eligible},"tool receipt paths")
                if mode in ("tools", "tools-changed", "tools-unmark", "tools-cursor", "tools-resume"):
                    expected_checks = {"tools":["stage-before","stage-executed"], "tools-changed":["stage-inject"], "tools-unmark":["stage-inject"], "tools-cursor":["stage-inject"], "tools-resume":["stage-conflict"]}
                    check(checked == expected_checks[mode], "missing tool checks")
                    if mode == "tools-resume":
                        check((project/"protected-new-file").read_bytes()==b"new file","tool conflict lost")
                    check(all(digest(p)==h and (p.stat().st_dev,p.stat().st_ino)==initial_files[p] for p,h in eligible.items()), "unexpected tool change")
                    if mode == "tools":
                        for path in marked:
                            value = subprocess.check_output(["/usr/bin/xattr","-p","com.apple.quarantine",path], text=True)
                            check(value.rstrip("\n") == tool_fixture.QUARANTINE, "changed quarantine marker")
                if mode=="build-changed":
                    check(checked==["stage-inject"] and (old/"debug/note.o").read_text()=="only copy","new note lost")
                    check([r for r in cargo_fixture.proof(old) if r[0]!="debug/note.o"]==initial_tree,"original build lost")
                if mode=="build-resume":
                    check(checked==["stage-conflict"] and (project/"protected-new-file").read_bytes()==b"new file","conflict lost")
                    check(cargo_fixture.proof(old)==initial_tree,"build identity or digest changed")
                if mode == "resume":
                    check(checked == ["stage-conflict"], "conflict was not detected")
                    check((project / "protected-new-file").read_bytes() == b"new file", "conflict lost")
                    check(all(proof(p) == initial[p] for p in eligible), "identity or digest changed")
                if mode in ("review", "preferences"):
                    check(checked == ["stage-hold", "stage-release", "stage-only-A"], "missing checkpoint")
                    if review:
                        check(all(proof(p) == initial[p] for p in eligible), "identity or digest changed")
                if mode=="recheck":
                    check(checked==["stage-replace"], "missing replacement")
                    check(all(digest(p)==h for p,h in eligible.items()), "unexpected move on rescan")
                if mode in ("auto", "partial", "recommend", "exclude", "mixed", "category"):
                    checkpoints = ["stage-cancelled"] if mode == "exclude" else []
                    if mode == "partial":
                        checkpoints.append("stage-change")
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
                if mode in ("review", "preferences"):
                    for stream in busy:
                        stream.close()
                for child in editors:
                    if child.poll() is None:
                        child.stdin.close()
                        child.wait(timeout=5)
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
