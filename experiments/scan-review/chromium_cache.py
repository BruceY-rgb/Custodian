"""Local-only Chromium file-format smoke test. Never launch with an existing user profile."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import os, time, tempfile, json, subprocess, threading, shutil, sys
from pathlib import Path

class Page(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        if self.path != '/':
            return self.send_error(404)
        body = b'<!doctype html><title>loopback</title>' + b'X' * 65536
        self.send_response(200)
        self.send_header("Cache-Control", "public, max-age=3600")
        self.send_header("Content-Type", "text/html")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


def run(home, probe):
    profile = home / 'browser'
    disk = home / 'disk'
    env = dict(HOME=str(home), PATH='/usr/bin:/bin:/usr/sbin:/sbin', TMPDIR=str(home.parent),
               CODEX_HOME=str(home/'codex'), CLAUDE_CONFIG_DIR=str(home/'claude'))
    browser = '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome'
    with ThreadingHTTPServer(('127.0.0.1', 0), Page) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        result = subprocess.run([browser, '--headless=new', '--disable-gpu', '--no-first-run',
            '--no-default-browser-check','--disable-background-networking','--disable-component-update',
            '--disable-sync','--disable-default-apps','--disable-extensions','--disable-crash-reporter',
            '--password-store=basic', '--use-mock-keychain', '--proxy-server=http://127.0.0.1:9',
            '--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1',
            '--user-data-dir='+str(profile), '--disk-cache-dir='+str(disk),
            '--dump-dom', 'http://127.0.0.1:%d/' % server.server_port],
            env=env, cwd=home, capture_output=True, timeout=30, check=True)
        assert b'loopback' in result.stdout
        server.shutdown()
    files = [f for f in disk.rglob('*_0') if f.is_file() and not f.is_symlink() and f.stat().st_size >= 65536
             and b'<title>loopback</title>' in f.read_bytes()]
    print('loopback cache records', len(files))
    assert len(files) == 1
    path = home / '.cache/chrome-devtools-mcp/chrome-profile/Default/Cache/Cache_Data' / files[0].name
    path.parent.mkdir(parents=True)
    with path.open('xb') as dest, files[0].open('rb') as src:
        shutil.copyfileobj(src, dest)
    os.utime(path, (time.time() - 172800,)*2)
    output = subprocess.check_output([probe], cwd=home, env={**env,'CUSTODIAN_PROBE_TOOLS':'MCP 缓存'}, timeout=30)
    for line in output.splitlines():
        row = json.loads(line)
        print('browser cache bytes', path.stat().st_size, 'matched', len(row['items']))
        assert [x['path'] for x in row['items'] if not x['suggested']] == [str(path.relative_to(home))]
        assert path.read_bytes() == files[0].read_bytes()


if __name__ == '__main__':
    with tempfile.TemporaryDirectory(prefix='review-') as temp:
        run(Path(temp).resolve(), Path(sys.argv[1]).resolve())
