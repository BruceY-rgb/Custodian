"""Synthetic tool profiles. No sessions or real user configuration required."""
from struct import pack
import io
import zipfile
import os
import subprocess
import time

SCOPES = ["Codex 缓存", "Claude Code 日志", "Cursor 缓存", "MCP 缓存"]
CODEX = "Library/Caches/Codex/Default/Cache/Cache_Data"
CURSOR = "Library/Application Support/Cursor/Code Cache/js"
DEVTOOLS = ".cache/chrome-devtools-mcp/chrome-profile/Default/Cache/Cache_Data"
PLAYWRIGHT = "Library/Caches/ms-playwright-mcp/mcp-lab/Default/Code Cache/wasm"
CLAUDE = "Library/Caches/claude-cli-nodejs/-Users-lab/errors"
LOG = ".local/share/cursor-agent/logs"


def seed(home, editors=False):
    def write(name, data, days=40):
        path = home / name
        path.parent.mkdir(exist_ok=True, parents=True)
        path.write_bytes(data)
        old = time.time() - days * 86400
        os.utime(path, (old, old))
        return path

    # Chromium SimpleFileHeader/EOF signatures, deterministic payload, no browsing data.
    header = pack("<QIIII", 0xfcfb6d1ba7725c30, 5, 3, 0, 0)
    eof = pack("<QIIII", 0xf4fa6f45970d41d8, 0, 0, 0, 0)
    blob = header + b"key" + b"x" * 65536 + eof + eof
    line = b'{"timestamp":"2025-11-20T10:00:00Z","debug":"sample","sessionId":"lab"}\n' * 200
    log = b"2025-11-20T10:00:00Z [info] test\n" * 400
    selected = [write(f"{folder}/0123456789abcdef_0", blob)
                for folder in (CODEX, CURSOR, DEVTOOLS, PLAYWRIGHT)]
    selected.extend([write(f"{CLAUDE}/2025-11-20T10-00-00-000Z.jsonl", line),
                     write(f"{LOG}/agent.log", log)])
    controls = [write(name, b"private") for name in (
        ".codex/auth.json", ".claude/projects/lab/memory/MEMORY.md", ".claude/settings.json",
        "Library/Caches/Codex/Default/Cookies", "Library/Application Support/Cursor/User/settings.json",
        "Library/Caches/ms-playwright-mcp/mcp-lab/Default/Local Storage/secret",
        f"{CODEX}/notes.txt", f"{CLAUDE}/notes.jsonl", f"{CURSOR}/1111111111111111_0")]
    controls += [write(f"{CODEX}/aaaaaaaaaaaaaaaa_0", header[:8] + eof),
                 write(f"{CODEX}/bbbbbbbbbbbbbbbb_0", blob[:-48] + eof),
                 write(f"{LOG}/not-a-log.log", b"2026-xx-yyTaa:bb:cc user notes"),
                 write(f"{LOG}/mixed.log", log + b"private notes"),
                 write(f"{CLAUDE}/0000-99-99T99-99-99.jsonl", line),
                 write(f"{CLAUDE}/2025-11-20T11-00-00-000Z.jsonl", line + b"not json"),
                 write(f"{CODEX}/2222222222222222_0", blob, 0),
                 write(f"{LOG}/recent.log", log, 1), write(f"{LOG}/notes.log", b"keep me"),
                 write(f"{DEVTOOLS}/3333333333333333_0", blob)]
    os.link(controls[-1], home / "shared")
    (home / CODEX / "4444444444444444_0").symlink_to(controls[0])
    if editors:
        code = "Library/Application Support/Code"
        logs = "logs/20251120T100000/window1"
        archive = io.BytesIO()
        with zipfile.ZipFile(archive, "w") as z:
            z.writestr("extension.vsixmanifest", "<PackageManifest/>")
            z.writestr("extension/package.json", '{"publisher":"sample","name":"test","version":"1.2.3"}')
        selected += [
            write("Library/Logs/Claude/main1.log", log),
            write(f"{code}/Cache/Cache_Data/abcdef0123456789_0", blob),
            write(f"{code}/CachedData/{'a'*40}/chrome/js/abcdef0123456789_0", blob),
            write(f"{code}/CachedExtensionVSIXs/sample.test-1.2.3-darwin-arm64", archive.getvalue()),
            write(f"{code}/{logs}/exthost/sample.test/service.log", log),
            write(f"Library/Application Support/Cursor/{logs}/renderer.log", log),
            write("Library/Application Support/Claude/Cache.noindex/Cache_Data/abcdef0123456789_0", blob),
            write("Library/Application Support/Codex/Cache/Cache_Data/abcdef0123456789_0", blob),
        ]
        controls += [
            write("Library/Logs/Claude/private.log", log),
            write(f"{code}/User/settings.json", b"settings"),
            write(f"{code}/User/workspaceStorage/notes.log", log),
            write(f"{code}/WebStorage/2/CacheStorage/12345678-1234-1234-1234-123456789012/abcdef0123456789_0", blob),
            write(f"{code}/CachedExtensionVSIXs/sample.notes-1.2.3", b"PK"+b"private"*20),
            write(f"{code}/CachedExtensionVSIXs/sample.test-2.0.0", archive.getvalue(), 2),
            write(f"{code}/{logs}/notes.log", log+b"private"),
            write(f"{code}/{logs}/new.log", log, 0),
            write(".vscode/extensions/sample.test-1.2.3/package.json", b"installed"),
            write("Library/Application Support/Claude/Local Storage/abcdef0123456789_0", blob),
        ]
    return selected, controls

def extensions(home, editor="Code"):
    """A removed version, active default and named profiles, and invalid marks."""
    import json
    root = home / {"Code": ".vscode", "Cursor": ".cursor"}[editor] / "extensions"
    root.mkdir(parents=True,exist_ok=True)
    def package(version, manifest_version=None):
        path = root / ("demo.old-" + version)
        path.mkdir()
        (path / "package.json").write_text(json.dumps(dict(publisher="Demo", name="old", version=manifest_version or version)))
        (path / "assets").mkdir()
        (path / "assets/data").write_bytes(b"synthetic")
        return path
    # The other editor still uses the very version marked obsolete here.
    old, default = package("1.0.0"), package("2.0.0")
    if editor == "Cursor":
        old, default = default, old
    profile = package("3.0.0" if editor == "Code" else "3.1.0")
    inactive = package("4.0.0")
    mismatch = package("5.0.0", "4.0.0")
    link = root / "demo.old-6.0.0"
    link.symlink_to(old,target_is_directory=True)
    marker = root / ".obsolete"
    marker.write_text(json.dumps({old.name:True, default.name:True,profile.name:True,
        inactive.name:False, mismatch.name:True, link.name:True,"../unsafe-1.0.0":True}))
    index = root / "extensions.json"
    index.write_text(json.dumps([dict(relativeLocation=default.name)]))
    named = home / f"Library/Application Support/{editor}/User/profiles/example/extensions.json"
    named.parent.mkdir(parents=True)
    named.write_text(json.dumps([dict(location=dict(path=str(profile)))]))
    return old, [marker,index,named,default,profile,inactive,mismatch]


def large_cache(home):
    """Over 2,000 distinct files and 512 MiB, for scan/preview/cancel only."""
    root = home / "Library/Application Support/Code/Cache/Cache_Data"
    root.mkdir(parents=True, exist_ok=True)
    header = pack("<QIIII", 0xfcfb6d1ba7725c30, 5, 3, 0, 0)
    eof = pack("<QIIII", 0xf4fa6f45970d41d8, 0, 0, 0, 0)
    blob = header + b"key" + b"x" * (257 * 1024) + eof + eof
    old = time.time() - 40*86400
    paths = []
    for i in range(2048):
        p = root / f"{i:016x}_0"
        p.write_bytes(blob)
        os.utime(p,(old,old))
        paths.append(p)
    return paths


QUARANTINE = "0081;67fa0099;Sample;"

def browser_caches(home):
    """New grants only. Controls include valid-looking names with invalid contents."""
    import json
    from hashlib import sha256

    old = time.time() - 40 * 86400

    def write(relative, data, recent=False):
        f = home / relative
        f.parent.mkdir(exist_ok=True, parents=True)
        f.write_bytes(data)
        if not recent:
            os.utime(f, (old, old))
        return f

    def graphics(root):
        index = pack("<8I", 0xc103cac3, 0x30000, 0, 0, 0, 1, 0xa1010000, 65536)
        write(root + "/index", index.ljust(262512, b"\0"))
        for i, size in enumerate([36,256,1024,4096]):
            header = pack("<6I", 0xc104cac3, 0x20000, i, size, 0, 0)
            write(f"{root}/data_{i}", header.ljust(8192,b"\0"))
        return home / root

    archive = io.BytesIO()
    with zipfile.ZipFile(archive, "w") as z:
        z.writestr("manifest.json", '{"name":"test","version":"1.0"}')
    component = pack("<4sII", b"Cr24", 3, 4) + b"test" + archive.getvalue()
    key = sha256(component).hexdigest()
    catalog = json.dumps(dict(schema_version=1, fetched_at="2025-11-20T10:00:00Z",
                               plugins=[dict(id="plugin",name="fixture",scope="public")])).encode()
    web = (home / CODEX / "0123456789abcdef_0").read_bytes()
    ag = ".gemini/antigravity-browser-profile"
    plugins = ".codex/cache/remote_plugin_catalog"
    support = "Library/Application Support"
    crx = f"{support}/Codex/component_crx_cache"
    selected = [
        write(f"{ag}/Default/Cache/Cache_Data/0123456789abcdef_0",web),
        write(f"{ag}/Default/Code Cache/js/0123456789abcdef_0",web),
        write(f"{ag}/extensions_crx_cache/{key}",component),
        write(f"{crx}/{key}",component),
        write(f"{plugins}/0123456789abcdef.json",catalog),
        graphics(f"{ag}/Default/GPUCache"),
        *[graphics(f"{support}/{editor}/GPUCache") for editor in ["Code","Cursor","Codex","Claude"]],
    ]
    controls = [
        write(".gemini/tmp/keep.json",catalog),
        write(f"{ag}/Default/Cookies",b"keep"),
        write(f"{ag}/Default/Local Storage/0123456789abcdef_0",web),
        write(f"{ag}/Default/Cache/Cache_Data/aaaaaaaaaaaaaaaa_0",b"notes"),
        write(f"{ag}/Default/Cache/Cache_Data/bbbbbbbbbbbbbbbb_0",web,recent=True),
        write(f"{crx}/metadata.json",b"metadata"),
        write(f"{crx}/{'f'*64}",component),
        write(f"{crx}/{sha256(b'notes').hexdigest()}",b"notes"),
        write(f"{plugins}/0000000000000000.json",b'{"schema_version":1,"note":"keep"}'),
        write(f"{plugins}/aaaaaaaaaaaaaaaa.json",catalog,recent=True),
        write(".codex/cache/codex_apps_tools/0123456789abcdef.json",catalog),
        write(".codex/.tmp/.git/HEAD",b"keep"),
        write(".cache/codex-runtimes/live",component),
        write("Library/Caches/com.openai.codex/org.sparkle-project.Sparkle/Installation/app",component),
        write(f"{support}/Code/DawnGraphiteCache/data_0",b"private"),
    ]
    bad = graphics(f"{ag}/Default/DawnWebGPUCache")
    write(f"{ag}/Default/DawnWebGPUCache/notes.txt",b"only copy")
    controls.append(bad)
    # Reproduce macOS quarantine metadata on generated samples only.
    for path in [selected[0], selected[2], selected[5], selected[5] / "index"]:
        subprocess.run(["/usr/bin/xattr","-w","com.apple.quarantine",QUARANTINE,path], check=True)
    for name, attr, value in [
        ("cccccccccccccccc_0", "com.apple.quarantine", "private"),
        ("dddddddddddddddd_0", "test.custodian.notes", "only copy"),
    ]:
        path = write(f"{ag}/Default/Cache/Cache_Data/{name}",web)
        subprocess.run(["/usr/bin/xattr","-w",attr,value,path], check=True)
        controls.append(path)
    return selected, controls
