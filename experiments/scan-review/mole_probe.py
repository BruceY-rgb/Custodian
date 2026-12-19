"""macOS only. Run against a clean checkout of tw93/Mole V1.77.0. No real profiles."""
import hashlib
import json
import os
from pathlib import Path
import re
import sqlite3
import subprocess as sp
import sys
import tempfile
import time
import uuid

import bench

ROOT = bench.ROOT
sys.path.insert(0, str(ROOT / "acceptance/macos"))
import automatic_fixture
import cargo_fixture

REV = "93c4541fecc7d2e0f1e4c590498de37b84ad42aa"
BINARY = ROOT / "crates/platform/target/release/examples/mole_probe"
AGENT = {
    "codex": "Library/Caches/Codex/Default/Cache/demo.bin",
    "cursor": ".local/share/cursor-agent/logs/example.log",
    "devtools": ".cache/chrome-devtools-mcp/chrome-profile/Default/Cache/cache.bin",
    "playwright": "Library/Caches/ms-playwright-mcp/mcp-lab/Default/Code Cache/file.bin",
}
KEEP = [".codex/sessions/history.jsonl", ".claude/projects/lab/memory/MEMORY.md",
        "Library/Caches/ms-playwright-mcp/mcp-lab/Default/Cookies",
        ".cache/chrome-devtools-mcp/chrome-profile/Default/Local Storage/state"]
BUILDS = ["move", "changed", "keep"]
ANSI = re.compile(r"\x1b\[[0-9;]*[A-Za-z]")


def require(ok, reason):
    if not ok:
        raise RuntimeError(reason)


def environment(home):
    return dict(HOME=str(home), CODEX_HOME=str(home / "codex"), CLAUDE_CONFIG_DIR=str(home / "claude"),
                TMPDIR=str(home / "tmp"), PATH="/usr/bin:/bin:/usr/sbin:/sbin", LC_ALL="C",
                TERM="dumb", GIT_CONFIG_GLOBAL="/dev/null", GIT_CONFIG_NOSYSTEM="1",
                DEVELOPER_DIR="/Library/Developer/CommandLineTools")


def age(path):
    old = time.time() - 40 * 86400
    for entry in [*path.rglob("*"), path]:
        os.utime(entry, (old, old), follow_symlinks=False)


def agent_files(home):
    for rel in [*AGENT.values(), *KEEP]:
        bench.write(home / rel, b"fixture" * 4096)
        age(home / rel)


def preview(mole, home, command):
    # Deny writes outside this disposable profile even if upstream were to ignore dry-run.
    require(command in ("purge", "clean"), "unsupported command")
    profile = """(version 1)
    (allow default)
    (deny network*)
    (deny process-exec (literal "/usr/bin/sudo"))
    (deny file-read-data (subpath "/Users") (subpath "/Volumes") (subpath "/Applications")
                     (subpath "/private/var/folders"))
    (deny file-write*)
    (allow file-write* (subpath (param "LAB")) (literal "/dev/null") (literal "/dev/tty"))
    """
    env = dict(environment(home), MOLE_TEST_NO_AUTH="1", MOLE_DRY_RUN="1")
    # Inside sandbox-exec the no-argument BSD mktemp ignores TMPDIR on this host.
    shim = home / "tools/mktemp"
    if not shim.exists():
        bench.write(shim, '#!/bin/sh\nif [ "$#" = 0 ]; then set -- "$TMPDIR/tmp.XXXXXXXXXX"; fi\nexec /usr/bin/mktemp "$@"\n')
        shim.chmod(0o700)
    env["PATH"] = str(shim.parent) + ":" + env["PATH"]
    p = sp.run(["/usr/bin/sandbox-exec", "-D", "LAB=" + str(home), "-p", profile,
                "/bin/bash", mole / "mole", command, "--dry-run"],
               stdin=sp.DEVNULL, cwd=home, env=env, capture_output=True, timeout=180)
    return checked_output(p)


def checked_output(proc):
    text = ANSI.sub("", proc.stdout.decode())
    require(proc.returncode == 0 and "Dry run complete - no changes made" in map(str.strip, text.splitlines())
            and "Dry run incomplete" not in text, f"incomplete preview (exit {proc.returncode})")
    return text


def clean_rows(home):
    # This public export is human-readable. Never interpret lines as deletion requests.
    body = (home / ".config/mole/clean-list.txt").read_text()
    require(body.startswith("# Mole Cleanup Preview") and "# Summary" in body, "incomplete export")
    rows = []
    for line in body.splitlines():
        if not line or line.startswith(("#", "===")):
            continue
        name, sep, size = line.partition("  # ")
        path = Path(name)
        require(sep and size and "  # " not in size and path.is_absolute()
                and str(path) == name and ".." not in path.parts, "ambiguous clean row")
        require(home != path and path not in home.parents, "profile root listed")
        if home in path.parents:
            require(path.resolve() == path and path.exists() and path not in rows,
                    "duplicate, linked or missing clean path")
            rows.append(path)
    return rows


def covered(home, rows, relative):
    path = home / relative
    return any(p == path or p in path.parents for p in rows)


def seed(home, env):
    (home / "tmp").mkdir()
    projects, _ = bench.seed(home, env)
    agent_files(home)
    for name in [*BUILDS, "web demo"]:
        repo = projects / name
        repo.mkdir()
        sp.run(["git", "init", "-q"], cwd=repo, env=env, check=True)
        if name in BUILDS:
            cargo_fixture.seed(repo)
        else:
            bench.write(repo / ".gitignore", "dist/\n")
            bench.write(repo / "package.json", '{"name":"example","version":"1.0.0"}')
            automatic_fixture.typescript(repo, automatic_fixture.tools(home, env))
            bench.write(repo / "dist/notes.txt", "keep this unique file")
            age(repo / "dist")
        key = str(uuid.uuid4())
        bench.write(home / f"codex/sessions/rollout-{key}.jsonl", json.dumps(
            dict(type="session_meta", payload=dict(id=key, cwd=str(repo)))) + "\n")
    return projects


def snapshot(home):
    records = {}
    for base in ["Projects", "codex", "claude", ".gemini", *AGENT.values(), *KEEP]:
        root = home / base
        for p in [root, *root.rglob("*")]:
            rel = p.relative_to(home)
            if ".git" in rel.parts:
                continue
            require(not p.is_symlink(), "unexpected link")
            st = p.stat()
            records[str(rel)] = (st.st_dev, st.st_ino, hashlib.sha256(p.read_bytes()).hexdigest()
                                 if p.is_file() else None)
    return records


def check_trash(home, before):
    # The Rust connection is closed and the writer is parked until this check finishes.
    path = home / "db/custodian.sqlite3"
    wal = path.with_name(path.name + "-wal")
    require(not wal.exists() or wal.stat().st_size == 0, "uncheckpointed receipt")
    with sqlite3.connect(path.as_uri() + "?mode=ro&immutable=1", uri=True) as db:
        rows = db.execute("SELECT json_extract(token,'$.location') FROM project_actions WHERE state='moved'").fetchall()
    require(len(rows) == 1, "expected one moved receipt")
    trashed = Path(rows[0][0])
    prefix = "Projects/move/target"
    require(trashed.parent.name == ".Trash" and not (home / prefix).exists(), "unexpected destination")
    st = trashed.stat()
    require((st.st_dev, st.st_ino) == before[prefix][:2], "Trash identity changed")
    expected = {k: v for k, v in before.items() if k != prefix and not k.startswith(prefix + "/")}
    actual = snapshot(home)
    note = actual.pop("Projects/changed/target/after-preview.txt")
    require(actual == expected and note[2] == hashlib.sha256(b"keep me").hexdigest(),
            "an unselected or changed object was modified")
    return note


def read_row(proc):
    line = proc.stdout.readline()
    require(line, "native probe stopped")
    return json.loads(line)


def send(proc, value):
    proc.stdin.write(json.dumps(value) + "\n")
    proc.stdin.flush()


def purge_rows(text, home):
    rows = set()
    for line in text.splitlines():
        if "[DRY RUN]" not in line:
            continue
        match = re.fullmatch(r"✓ \[DRY RUN\] ~/(Projects/[^/\\]+/(?:target|dist)), [0-9.]+[A-Za-z]+", line)
        require(match, "unsupported purge line")
        rel = match[1]
        p = home / rel
        require(rel == str(Path(rel)) and ".." not in Path(rel).parts and p.resolve() == p
                and p.is_dir() and rel not in rows, "ambiguous purge path")
        rows.add(rel)
    counts = re.findall(r"\| Items: (\d+) \|", text)
    require(counts == [str(len(rows))], "purge count mismatch")
    return sorted(rows)


def observe(home, mole, before):
    hints = {}
    config = home / ".config/mole/clean-list.txt"
    for order in (("clean", "purge"), ("purge", "clean")):
        for kind in order:
            if kind == "clean" and config.exists():
                config.rename(config.with_suffix(".previous"))
            text = preview(mole, home, kind)
            if kind == "purge":
                result = purge_rows(text, home)
                require("Projects/web demo/dist" in result and "Projects/notes/target" in result,
                        "expected whole-directory controls not observed")
            else:
                rows = clean_rows(home)
                require(not any(covered(home, rows, rel) for rel in KEEP), "protected state listed")
                result = sorted(rel for rel in AGENT.values() if home / rel in rows)
                require(result, "no agent candidates")
                hints["codex_reported_skipped"] = any(
                    "Skipped in this preview" in line and "Codex" in line for line in text.splitlines())
            require(result == hints.setdefault(kind, result), "unstable preview")
            require(before == snapshot(home), "dry run modified a fixture")
            print(kind, len(result), "verified hints", file=sys.stderr, flush=True)
    require(all(f"Projects/{name}/target" in hints["purge"] for name in BUILDS), "build missing")
    return hints


def run(home, mole):
    env = environment(home)
    projects = seed(home, env)
    tools = Path(sp.check_output(["rustup", "which", "rustc"], text=True).strip()).parent
    with sp.Popen([BINARY, tools], cwd=home, env=env, stdin=sp.PIPE, stdout=sp.PIPE, text=True) as proc:
        require(read_row(proc) == "ready", "build failed")
        for name in BUILDS:
            age(projects / name / "target")
        before = snapshot(home)
        hints = observe(home, mole, before)
        send(proc, hints["purge"] + hints["clean"])
        inventory = read_row(proc)
        require(read_row(proc) == "moved", "move failed")
        try:
            note = check_trash(home, before)
        finally:
            send(proc, "undo")
            require(read_row(proc) == "restored" and proc.wait(timeout=30) == 0, "undo failed")
        before["Projects/changed/target/after-preview.txt"] = note
        require(snapshot(home) == before, "identity or content mismatch after undo")
        require(inventory["matched"] == sorted(f"Projects/{n}/target" for n in BUILDS), "unexpected intersection")
        require("Projects/web demo/dist/tsconfig.lib.tsbuildinfo" in inventory["eligible"],
                "expected nested cache not observed")
        print(json.dumps(dict(revision=REV, rounds=2, hints=hints, **inventory,
                              verified_entries=len(before), moved=1, changed_skipped=1,
                              unselected=1, restored=1, collision_blocked=True, replay_idempotent=True), indent=2))


if __name__ == "__main__":
    require(sys.platform == "darwin" and len(sys.argv) == 2 and __debug__, "usage: mole_probe.py <Mole checkout>")
    mole = Path(sys.argv[1]).resolve()
    git = ["git", "-C", mole]
    require(sp.check_output([*git, "rev-parse", "HEAD"], text=True).strip() == REV
            and not sp.check_output([*git, "status", "--porcelain", "--ignored"]), "need a clean V1.77.0")
    require(mole.is_relative_to("/private/tmp"), "put the checkout under /private/tmp for sandbox access")
    with tempfile.TemporaryDirectory(dir="/private/tmp", prefix="mole-qa-") as temp:
        run(Path(temp), mole)
