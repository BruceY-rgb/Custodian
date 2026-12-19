"""Compare release review probes on a single generated profile without moving anything."""
import hashlib
import json
import os
from pathlib import Path
from statistics import median
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "acceptance/macos"))
from tool_fixture import browser_caches, extensions, seed, SCOPES


def run(home, editors=False, browser=False):
    positives, controls = seed(home, editors=editors)
    baseline = set(positives) if browser else set()
    if browser:
        new, extra = browser_caches(home)
        positives.extend(new)
        controls.extend(extra)
    env = dict(CUSTODIAN_PROBE_TOOLS="1", HOME=str(home), CODEX_HOME=str(home / "codex"), CLAUDE_CONFIG_DIR=str(home / "claude"),
               PATH="/usr/bin:/bin:/usr/sbin:/sbin", GIT_CONFIG_GLOBAL="/dev/null", GIT_CONFIG_NOSYSTEM="1",
               TMPDIR=str(home.parent), LC_ALL="C")
    def snapshot():
        def proof(p):
            m = p.lstat()
            data = hashlib.sha256(p.read_bytes()).digest() if not p.is_symlink() and p.is_file() else None
            return (p, m.st_dev, m.st_ino, m.st_ctime_ns, data)
        return [proof(p) for root in positives + controls
                for p in [root] + (sorted(root.rglob("*")) if root.is_dir() else [])]
    before = snapshot()
    assert len(sys.argv) == 3 and sys.argv[1] != sys.argv[2]
    files = [p for p,*_ in before if p.is_file() and (p in positives or p.parent in positives)]
    print("expected",len(baseline),len(positives),"logical and allocated bytes", sum(p.stat().st_size for p in files),
          sum(p.stat().st_blocks * 512 for p in files), "controls", len(controls))
    times = {name: [[], []] for name in sys.argv[1:]}
    for i in range(5):
        for idx in list(range(len(times)))[::(-1 if i % 2 else 1)]:
            name = sys.argv[1 + idx]
            proc = subprocess.check_output([Path(name).resolve()], env=env, cwd=home, timeout=90)
            scans = [json.loads(line) for line in proc.splitlines()]
            assert len(scans) == 2
            for row in scans:
                paths = [Path(r["root"]) / r["path"] for r in row["items"]]
                assert not any(r["suggested"] for r in row["items"])
                assert len(set(paths)) == len(paths)
                expected = set(positives) if idx else baseline
                assert set(paths) == expected, (set(paths) ^ expected, row["kept"])
                if browser and idx:
                    assert not row["editorNotices"]
                assert snapshot() == before
            for k, scan in enumerate(scans):
                times[name][k].append(round(scan["us"]/1000))

    def expect(scope, expected, notices=None):
        proc = subprocess.check_output([Path(sys.argv[2]).resolve()], env={**env, "CUSTODIAN_PROBE_TOOLS":scope},
                                       cwd=home, timeout=90)
        for line in proc.splitlines():
            row = json.loads(line)
            assert row["rows"] == []
            assert {Path(i["root"]) / i["path"] for i in row["items"]} == set(expected), row
            assert all(not i["suggested"] and i["tool"] == scope for i in row["items"])
            if notices is not None:
                assert row["editorNotices"] == notices, row
            assert before == snapshot()

    if browser:
        for name, indices in [
            ("Gemini 浏览器缓存", [0,1,2,5]), ("Codex 组件缓存", [3]), ("Codex 插件目录缓存", [4]),
            ("VS Code 图形缓存", [6]), ("Cursor 图形缓存", [7]), ("Codex 图形缓存", [8]), ("Claude 图形缓存", [9]),
        ]:
            expect(name,[new[i] for i in indices],[])
        with (home / "Library/Application Support/Codex/Preferences").open("xb"):
            expect("Codex 插件目录缓存", [], [])
        with (home / "Library/Application Support/Code/User/settings.json").open("rb"):
            expect("VS Code 图形缓存", [], [{"editor":"VS Code","state":"busy"}])
            expect("Cursor 图形缓存", [new[7]], [])
        print("PASS browser scope isolation, busy profile and editor notices")

    for name, indices in zip(SCOPES, [[0], [4], [1, 5], [2, 3]]):
        expect(name, [positives[i] for i in indices])
    if editors:
        for name, indices in [
            ("Claude 桌面日志", [6]), ("VS Code 缓存", [7, 8, 9, 10]),
            ("Cursor 扩展与日志", [11]), ("Claude 桌面缓存", [12]), ("Codex 桌面缓存", [13]),
        ]:
            expect(name, [positives[i] for i in indices])
        # An open settings file protects the entire editor, including old VSIX packages.
        with (home / "Library/Application Support/Code/User/settings.json").open("rb"):
            expect("VS Code 缓存", [])
        with (home / "Library/Application Support/Cursor/User/settings.json").open("rb"):
            expect("Cursor 扩展与日志", [])
            expect("Cursor 缓存", [positives[5]])  # separate cursor-agent logs
        print("PASS isolated desktop and editor scopes, active profiles, independent agent logs")
        code, _ = extensions(home)
        cursor, _ = extensions(home, "Cursor")
        expect("Cursor 过期扩展", [cursor])
        with (home / "Library/Application Support/Cursor/User/settings.json").open("rb"):
            expect("Cursor 过期扩展", [])
            expect("VS Code 过期扩展", [code])
        with (cursor / "assets/data").open("rb"):
            expect("Cursor 过期扩展", [])
        (cursor.parent / "extensions.json").write_text("bad JSON")
        expect("Cursor 过期扩展", [])
        expect("VS Code 过期扩展", [code])
        print("PASS obsolete extension scope, held data, malformed index and editor isolation")
    (home / "codex/sessions").mkdir(parents=True)
    expect("Codex", [])
    with positives[0].open("rb"):
        expect(SCOPES[0], [])
    with controls[3].open("rb"):
        expect(SCOPES[0], [])
    cache = positives[0].parent
    real = cache.with_name("outside")
    cache.rename(real)
    cache.symlink_to(real, target_is_directory=True)
    expect(SCOPES[0], [])
    print("PASS isolated scope, session-only, held file, active profile and linked leaf")
    for i, values in enumerate(times.values()):
        for phase, ms in zip(["first", "rescan"], values):
            print("after" if i else "before", phase, "ms", ms, "median", median(ms))


if __name__ == "__main__":
    browser = sys.argv[-1:] == ["--browser"]
    editors = browser or sys.argv[-1:] == ["--editors"]
    if editors:
        sys.argv.pop()
    with tempfile.TemporaryDirectory(prefix="review-") as temp:
        run(Path(temp).resolve(), editors, browser)
