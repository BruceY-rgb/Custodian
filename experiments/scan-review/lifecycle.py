"""Local probes only. No model turn, account, network service or real project needed."""
import json
import os
from pathlib import Path
import select
import shutil
import subprocess as sp
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[2]
BIN = ROOT / 'crates/platform/target/release/examples'


def codex(env, project):
    # Never start a turn. Only ask the local app-server for a fresh thread and its metadata.
    with sp.Popen(['codex', 'app-server', '--stdio', '-c', 'model_provider="ollama"',
                   '-c', 'analytics.enabled=false', '-c', 'check_for_update_on_startup=false'],
                  env=env, cwd=project, stdin=sp.PIPE, stdout=sp.PIPE, stderr=sp.DEVNULL, bufsize=0) as app:
        def call(method, params, i=None):
            request = dict(method=method, params=params)
            if i is not None:
                request['id'] = i
            app.stdin.write(json.dumps(request).encode() + b'\n')
            deadline = time.monotonic() + 12
            while i is not None:
                if not select.select([app.stdout], [], [], max(0, deadline - time.monotonic()))[0]:
                    raise TimeoutError(method)
                line = app.stdout.readline()
                assert line, method
                reply = json.loads(line)
                if reply.get('id') == i:
                    if 'error' in reply:
                        raise ValueError(method, reply['error']['code'])
                    return reply['result']
        try:
            call('initialize', dict(clientInfo=dict(name='custodian_lab', version='1.0')), 1)
            call('initialized', {})
            thread = call('thread/start', dict(cwd=str(project), approvalPolicy='never',
                                                sandbox='read-only'), 2)['thread']
            info = call('thread/read', dict(threadId=thread['id'], includeTurns=False), 3)['thread']
            print('thread/read matches', info['id'] == thread['id'], info['cwd'] == str(project))
            print('pre-turn rollouts', len(list(Path(env['CODEX_HOME']).rglob('rollout-*.jsonl'))))
        finally:
            app.terminate()
            app.wait(timeout=8)


def service(home, project, env):
    # A short-lived launcher starts the fixture listener and exits. Only the
    # retained pipe controls its lifetime. Never signal a PID from a listing.
    child = """import socket,sys
s=socket.socket()
s.bind(('127.0.0.1',0))
s.listen()
print(s.getsockname()[1],flush=True)
sys.stdin.read()
"""
    launcher = "import subprocess,sys; subprocess.Popen([sys.executable,'-IB','-c',sys.argv[1]])"
    parent = sp.Popen([sys.executable, '-IB', '-c', launcher, child], cwd=project,
                      stdin=sp.PIPE, stdout=sp.PIPE, env=env)
    with parent.stdin, parent.stdout:
        assert parent.wait(timeout=5) == 0
        assert select.select([parent.stdout], [], [], 5)[0]
        port = int(parent.stdout.readline())
        lines = sp.check_output([BIN / 'review_probe'], env=env, cwd=home, text=True)
        observations = [json.loads(line)['observations'] for line in lines.splitlines()]
        found = [any(root == str(project) and port in (ports or [])
                     for _, root, ports in sample) for sample in observations]
        print('orphan listener seen on both scans', found)
        parent.stdin.close()
        assert select.select([parent.stdout], [], [], 5)[0] and not parent.stdout.read()
        after = sp.check_output([BIN / 'review_probe'], env=env, cwd=home, text=True)
        assert all(port not in (ports or []) for line in after.splitlines()
                   for _, _, ports in json.loads(line)['observations'])
        print('fixture port absent on rescan')


def main(home):
    env = dict(PATH=os.environ['PATH'], HOME=str(home), TMPDIR=str(home.parent),
               GIT_CONFIG_NOSYSTEM='1', GIT_CONFIG_GLOBAL='/dev/null',
               CODEX_HOME=str(home / 'codex'), CLAUDE_CONFIG_DIR=str(home / 'claude'),
               GEMINI_CLI_HOME=str(home), CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC='1',
               DO_NOT_TRACK='1', NO_COLOR='1')
    project = home / 'repo'
    project.mkdir()
    (home / "codex").mkdir()
    sp.run(['git', 'init', '-q'], env=env, cwd=project, check=True)
    for name in ('codex', 'claude', 'gemini'):
        print(name, sp.check_output([name, '--version'], cwd=project, env=env, text=True).strip())
    try:
        codex(env, project)
    except (AssertionError, TimeoutError, ValueError) as error:
        print('local thread unavailable', error)
    for directory in ['codex/sessions', 'claude/projects', '.gemini/tmp']:
        (home / directory).mkdir(parents=True, exist_ok=True)
    key = 'c8a0bdea-79f4-49d4-8599-c7de7d539062'
    (home / f'codex/sessions/rollout-{key}.jsonl').write_text(json.dumps(
        dict(type='session_meta', payload=dict(id=key, cwd=str(project)))) + '\n')
    service(home, project, env)
    for _ in range(5):
        r = sp.run(['/usr/bin/time', '-l', BIN / 'daemon_probe', project], cwd=home, env=env,
                   text=True, capture_output=True, check=True)
        print(*r.stdout.splitlines()[:2], *[l.strip() for l in r.stderr.splitlines()
              if 'block ' in l or ' user ' in l or 'maximum resident' in l])
    # Same release engine on both sides. Calibrate noise, no optimization claim.
    bench = home / 'acceptance/macos/monitor_bench.py'
    bench.parent.mkdir(parents=True)
    shutil.copyfile(ROOT / 'acceptance/macos/monitor_bench.py', bench)
    sp.run([sys.executable, '-B', bench, 'review', BIN / 'chain_probe', BIN / 'chain_probe',
            '--runs', '7'], cwd=home, env=env, check=True)


if __name__ == '__main__':
    with tempfile.TemporaryDirectory(prefix='review-') as temp:
        main(Path(temp).resolve())
