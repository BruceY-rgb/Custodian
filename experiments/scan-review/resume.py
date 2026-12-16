"""Counterfactual offline rebuilds, using only files created in this temporary lab."""
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess as sp
import tempfile
import time

TSC = Path(__file__).resolve().parents[2] / 'node_modules/typescript/bin/tsc'


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def run(home):
    env = dict(PATH=os.environ['PATH'], HOME=str(home), TMPDIR=str(home))
    repo = home / 'project'
    package = repo / 'node_modules/lab'
    package.mkdir(parents=True)
    (package / 'index.d.ts').write_text('export declare const n: number;')
    (repo / 'index.ts').write_text('import { n } from "lab"; export const x = n + 1;')
    (repo / 'tsconfig.json').write_text(json.dumps(dict(compilerOptions=dict(
        incremental=True, module='commonjs', skipLibCheck=True), files=['index.ts'])))
    cache = repo / 'tsconfig.tsbuildinfo'

    def build(expect=True):
        start = time.monotonic()
        job = sp.run(['node', TSC, '-p', '.', '--pretty', 'false'], cwd=repo, env=env,
                     capture_output=True, text=True, timeout=30)
        ms = round(1000 * (time.monotonic() - start))
        if expect:
            assert job.returncode == 0 and cache.is_file(), job.stdout
        else:
            assert job.returncode != 0 and 'TS2307' in job.stdout, job.stdout
        return ms

    build()
    expected = digest(repo / 'index.js')
    for i in range(5):
        for remove_dep in ([False, True] if i % 2 == 0 else [True, False]):
            # Same-volume holding area, not Finder Trash. Rebuild from scratch.
            holder = home / f'held-{i}-{remove_dep}'
            holder.mkdir()
            size, blocks = cache.stat().st_size, cache.stat().st_blocks * 512
            before = shutil.disk_usage(repo).free
            cache.rename(holder / cache.name)
            delta = shutil.disk_usage(repo).free - before
            assert (holder / cache.name).stat().st_blocks * 512 == blocks
            (repo / 'index.js').rename(holder / 'index.js')
            if remove_dep:
                package.rename(holder / 'lab')
            ms = build(not remove_dep)
            if remove_dep:
                (holder / 'lab').rename(package)
                build()
            assert digest(repo / 'index.js') == expected
            print('cache+dependency' if remove_dep else 'cache', ms,
                  'TS2307' if remove_dep else 'rebuilt', 'logical', size,
                  'allocated', blocks, 'free_delta', delta, 'recovered_equal', True)


with tempfile.TemporaryDirectory(prefix='review-resume-') as temp:
    run(Path(temp).resolve())
