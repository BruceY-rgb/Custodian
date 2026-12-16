"""Two passes in one Engine on disposable files. Optional earlier release probe for paired timing."""
from contextlib import ExitStack
import hashlib
import json
import os
from pathlib import Path
from statistics import median
import subprocess as sp
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT/'acceptance/macos'))
from reuse_fixture import reuse
from shared_fixture import session
from space_fixture import large, write

PROBE = ROOT/'crates/platform/target/release/examples/review_probe'


def environment(home):
    return dict(HOME=str(home), TMPDIR=str(home.parent), CODEX_HOME=str(home/'codex'),
                CLAUDE_CONFIG_DIR=str(home/'claude'), PATH='/usr/bin:/bin:/usr/sbin:/sbin',
                GIT_CONFIG_GLOBAL='/dev/null', GIT_CONFIG_NOSYSTEM='1')


def selected(row):
    return {Path(i['root'])/i['path']: i['bytes'] for i in row['items']}


def expected(paths):
    return {p: p.stat().st_blocks*512 for p in paths}


def benchmark(home, paths, before, same):
    probes = {'before': before, 'after': PROBE}
    times = {k: [[], []] for k in probes}
    truth = expected(paths)
    def identity():
        return [(p.stat().st_ino, hashlib.sha256(p.read_bytes()).hexdigest()) for p in paths]
    start = identity()
    print('input logical/allocated', [(p.stat().st_size, truth[p]) for p in paths],
          'digest', hashlib.sha256(''.join(v for _, v in start).encode()).hexdigest())
    for n in range(5):
        for label in list(probes)[::1 if n % 2 == 0 else -1]:
            lines = sp.check_output([probes[label]], env=environment(home), cwd=home, timeout=90).splitlines()
            assert len(lines) == 2
            for i, line in enumerate(lines):
                row = json.loads(line)
                assert selected(row) == (truth if same or label == 'after' else {})
                times[label][i].append(row['us'])
                if label == 'after':
                    assert row['reuse']['reused' if i else 'hashed'] > 0
                    assert row['reuse']['hashed' if i else 'reused'] == 0
            print(label, n, times[label][0][-1], times[label][1][-1], sum(selected(row).values()), row.get('reuse'), flush=True)
    assert identity() == start
    for label, pair in times.items():
        print(label, 'us median/min/max', [(median(v), min(v), max(v)) for v in pair])


def same_coverage(before):
    with tempfile.TemporaryDirectory(prefix='review-bench-') as tmp:
        home = Path(tmp).resolve()
        env = environment(home)
        targets = []
        for i in range(3):
            root = home/f'Large{i}'
            session(root, home, env)
            paths, _ = large(root, env, home)
            targets.extend(paths)
        benchmark(home, targets, before, True)


def exercise(home):
    env = environment(home)
    targets, backups = reuse(home, env)
    obj, yarn, pnpm = targets
    index = next((home/'Pnpm/.pnpm-store/v10/index').glob('*/*.json'))
    work = obj.parent/'work-products.bin'
    for path in ['.vite/deps/main.js', '.cache/webpack/default-development/0.pack']:
        write(home/'Yarn/node_modules'/path, 'handwritten')
    truth = expected(targets)

    def pair(label, change, kept=()):
        with ExitStack() as stack:
            with sp.Popen([PROBE], env=dict(env, CUSTODIAN_PROBE_PAUSE='1'), cwd=home,
                          stdin=sp.PIPE, stdout=sp.PIPE) as child:
                try:
                    first = json.loads(child.stdout.readline())
                    assert selected(first) == truth, (label, first['kept'])
                    assert all(any(k in item['reason'] for item in first['kept']) for k in ('Vite','Webpack'))
                    change(stack)
                    second = json.loads(child.communicate(b'\n', timeout=45)[0])
                finally:
                    if child.poll() is None:
                        child.kill()
            assert child.returncode == 0 and selected(second) == {p:truth[p] for p in kept}, (label, selected(second))
            print('PASS', label, len(kept), second['reuse'], flush=True)

    def alter(stack, files):
        for p in files:
            meta, old = p.stat(), p.read_bytes()
            stack.callback(p.write_bytes, old)
            p.write_bytes(old[:-1]+bytes([old[-1] ^ 1]))
            os.utime(p, ns=(meta.st_atime_ns,meta.st_mtime_ns))

    def add(stack, path):
        path.touch(exist_ok=False)
        stack.callback(path.unlink)

    def override(stack):
        add(stack, home/'Yarn/.pnp.cjs')
        add(stack, home/'Pnpm/.npmrc')
        add(stack, obj.parent.parent/'working')

    def links(stack):
        for i, p in enumerate(targets):
            link = home/f'link-{i}'
            os.link(p, link)
            stack.callback(link.unlink)

    def invalid(stack):
        lib = backups[0]
        data = lib.read_bytes()
        stack.callback(lib.write_bytes, data)
        lib.write_bytes(data[:-1])
        alter(stack, [home/'Yarn/package.json', index])

    def active(stack):
        state = home/'Pnpm/node_modules/.modules.yaml'
        data = state.read_text()
        stack.callback(state.write_text, data)
        state.write_text(data.replace('Library/pnpm/store', 'Pnpm/.pnpm-store'))
        rc = home/'Yarn/.yarnrc.yml'
        stack.callback(rc.write_text, rc.read_text())
        rc.write_text('nodeLinker: pnp\n')

    def displace(stack, link):
        for p in backups:
            parked = p.with_name(p.name+'.away')
            p.rename(parked)
            stack.callback(parked.rename, p)
            if link:
                p.symlink_to(parked)
                stack.callback(p.unlink)

    pair('unchanged', lambda s: None, targets)
    pair('same-size-time-originals', lambda s: alter(s, backups))
    pair('same-size-time-candidates', lambda s: alter(s, targets))
    pair('configuration-pnp-ambiguous-session', override)
    pair('hardlinked', links)
    pair('archive-truncated-manifest-index', invalid)
    pair('busy-originals', lambda s: [s.enter_context(p.open('rb')) for p in backups])
    pair('work-products', lambda s: alter(s, [work]), [yarn,pnpm])
    pair('active-local-store-pnp', active, [obj])
    pair('missing-originals', lambda s: displace(s, False))
    pair('symlink-originals', lambda s: displace(s, True))
    pair('ancestor-config', lambda s: add(s, home/'.yarnrc.yml'), [obj])


if __name__ == '__main__':
    with tempfile.TemporaryDirectory(prefix='review-reuse-') as tmp:
        exercise(Path(tmp).resolve())
    if len(sys.argv) == 2:
        same_coverage(Path(sys.argv[1]).resolve())
