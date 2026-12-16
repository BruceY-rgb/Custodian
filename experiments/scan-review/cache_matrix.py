"""100 labelled macOS cache fixtures. No operation is executed by this probe."""
import hashlib
import json
import os
from contextlib import ExitStack
from pathlib import Path
import shutil
import subprocess
import tempfile
import uuid

from bench import PROBE, ROOT, write

# Labels describe how the test created each file, independently of the engine.
POSITIVE = ('tsconfig', 'tsconfig.app', 'tsconfig.node', 'tsconfig.build')
HOLD = ('note', 'extra-json', 'resource-fork', 'held', 'shared', 'stale')
TSC = ROOT / 'node_modules/typescript/bin/tsc'


def proof(path):
    meta = path.stat()
    return (meta.st_dev, meta.st_ino, hashlib.sha256(path.read_bytes()).hexdigest())


def run(batch):
    with tempfile.TemporaryDirectory(prefix='review-') as temp, ExitStack() as streams:
        home = Path(temp).resolve()
        env = dict(HOME=str(home), CODEX_HOME=str(home/'codex'), CLAUDE_CONFIG_DIR=str(home/'claude'),
                   PATH='/usr/bin:/bin:/usr/sbin:/sbin', GIT_CONFIG_GLOBAL='/dev/null',
                   GIT_CONFIG_NOSYSTEM='1', TMPDIR=str(home.parent), LC_ALL='C')
        for directory in ['codex/sessions', 'claude/projects', '.gemini/tmp']:
            (home/directory).mkdir(parents=True)
        truth = {}
        controls = {}
        for index in range(50):
            n = 50 * batch + index
            case = (POSITIVE + HOLD)[index % 10]
            root = home / str(n) / 'Example'
            root.mkdir(parents=True)
            subprocess.run(['/usr/bin/git', 'init', '-q'], cwd=root, env=env, check=True)
            stem = case if case in POSITIVE else 'tsconfig'
            config = root / (stem + '.json')
            cache = root / (stem + '.tsbuildinfo')
            source = root / 'index.ts'
            write(root / '.gitignore', '*.tsbuildinfo\n')
            write(source, f'export const sample = {n};\n')
            write(config, json.dumps(dict(compilerOptions=dict(incremental=True, noEmit=True,
                  skipLibCheck=True), files=['index.ts'])))
            if case == 'note':
                write(cache, f'unpublished note {n}')
            else:
                subprocess.run([shutil.which('node'), TSC, '-p', config.name],
                               cwd=root, env=env, check=True, timeout=30)
            if case == 'extra-json':
                data = json.loads(cache.read_bytes())
                data['notes'] = f'only copy {n}'
                write(cache, json.dumps(data, separators=(',', ':')))
            elif case == 'resource-fork':
                fork = cache / '..namedfork/rsrc'
                fork.write_bytes(f'only copy {n}'.encode())
                controls[fork] = proof(fork)
            elif case == 'held':
                streams.enter_context(cache.open('rb'))
            elif case == 'shared':
                os.link(cache, home / f'shared-{n}')
            elif case == 'stale':
                write(source, f'export const changed = {n};\n')
            key = str(uuid.uuid4())
            write(home / f'codex/sessions/rollout-{key}.jsonl', json.dumps(
                dict(type='session_meta', payload=dict(id=key, cwd=str(root))))+'\n')
            truth[cache] = case
            for p in [source, config, cache]:
                controls[p] = proof(p)

        reports = subprocess.check_output([PROBE], cwd=home, env=env, timeout=150).splitlines()
        assert len(reports) == 2
        expected = {p for p, case in truth.items() if case in POSITIVE}
        previous = None
        for raw in reports:
            report = json.loads(raw)
            assert len(report['rows']) == len(truth)
            items = report['items']
            selected = {Path(i['root']) / i['path']: i['fingerprint'] for i in items}
            assert all(i['suggested'] is True and i['selectable'] is True for i in items)
            assert len(selected) == len(items)
            misses = [truth[p] for p in expected - selected.keys()]
            wrong = [truth.get(p, 'unknown') for p in selected.keys() - expected]
            print('batch', batch, 'scan_us', report['us'], 'expected', len(expected),
                  'selected', len(selected), 'misses', misses, 'wrong', wrong, flush=True)
            assert not misses and not wrong
            assert previous is None or previous == selected
            previous = selected
            held = {Path(i['root']) / i['path'] for i in report['kept'] if i.get('path')}
            assert truth.keys() - expected <= held
            assert all(proof(p) == initial for p, initial in controls.items())


if __name__ == '__main__':
    for batch in range(2):
        run(batch)
