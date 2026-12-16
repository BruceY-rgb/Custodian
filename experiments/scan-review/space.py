"""macOS, isolated real builds. Optional argument is the prior release review_probe."""
from contextlib import contextmanager
import json
import os
from pathlib import Path
from statistics import median
import subprocess as sp
import sys
import tempfile
import uuid

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT/'acceptance/macos'))
from space_fixture import large, digest, npm, tools, write, MIB

PROBE = ROOT/'crates/platform/target/release/examples/review_probe'


def proof(path):
    st = path.stat()
    return st.st_dev, st.st_ino, st.st_size, digest(path)


@contextmanager
def changed(path):
    saved = path.read_bytes()
    try:
        yield saved
    finally:
        path.write_bytes(saved)


def exercise(home, before):
    env = dict(HOME=str(home), TMPDIR=str(home.parent), CODEX_HOME=str(home/'codex'),
               CLAUDE_CONFIG_DIR=str(home/'claude'), PATH='/usr/bin:/bin:/usr/sbin:/sbin',
               GIT_CONFIG_GLOBAL='/dev/null', GIT_CONFIG_NOSYSTEM='1')
    root = home/'My Project'
    sp.run(['git','init','-q',root],env=env,check=True)
    for _ in range(2):
        key = str(uuid.uuid4())
        write(home/f'codex/sessions/rollout-{key}.jsonl',
              json.dumps(dict(type='session_meta',payload=dict(id=key,cwd=str(root))))+'\n')
    (rust, blob), (lib, original) = large(root, env, home)
    index = next(p for p in (root/'.npm/_cacache/index-v5').rglob('*') if p.is_file())
    keep = (lib, original, index, root/'package-lock.json', root/'pkg/data.bin', root/'src/main.rs',
            root/'node_modules/big-kit/data.bin', root/'target/release/large')
    truth = {p:proof(p) for p in (rust, blob, *keep)}
    targets = {rust,blob}
    allocated = {p:p.stat().st_blocks*512 for p in targets}
    assert sum(allocated.values()) >= 32*MIB
    print('logical/allocated', [(p.stat().st_size,allocated[p]) for p in (rust,blob)], flush=True)

    def scan(label, expected, probe=PROBE):
        lines = sp.check_output([probe], cwd=home, env=env, timeout=120).splitlines()
        assert len(lines)==2
        times = []
        ids = []
        for line in lines:
            row = json.loads(line)
            assert len(row['rows'])==2
            selected = row['items']
            actual = {Path(i['root'])/i['path']:i['bytes'] for i in selected}
            assert len(actual)==len(selected) and all(i['suggested'] and i['selectable'] for i in selected)
            assert actual == {p:allocated[p] for p in expected}, (label, [i.get('provenance') for i in selected])
            times.append(round(row['us']/1000,1))
            ids.append(sorted(i['fingerprint'] for i in selected))
        assert ids[0] == ids[1]
        print(label,'count',len(expected),'bytes',sum(allocated[p] for p in expected),'ms',times,flush=True)
        return times

    probes=[('new', targets, PROBE)]
    if before:
        probes.insert(0, ('prior', set(), before))
    results = {label:[] for label,_,_ in probes}
    for i in range(5 if before else 1):
        for label, expected, binary in (reversed(probes) if i%2 else probes):
            results[label].append(scan(label+str(i+1),expected,binary))
            assert all(proof(p)==v for p,v in truth.items())
    for label,times in results.items():
        print(label,'first/repeat min median max',[(min(c),median(c),max(c)) for c in zip(*times)])

    with changed(lib) as data, changed(index) as line:
        lib.write_bytes(data[:-MIB])
        index.write_bytes(b'\n'+b'0'*40+b'\t'+line.split(b'\t',1)[1])
        scan('truncated-library-and-invalid-index',set())
    with changed(rust) as r, changed(blob) as b:
        for p,data in [(rust,r),(blob,b)]:
            p.write_bytes(data[:-1]+bytes([data[-1]^1]))
        scan('same-size-edit',set())
    with original.open('r+b'),lib.open('r+b'):
        scan('busy-backups',set())
    with rust.open('rb'), blob.open('rb'):
        scan('busy-targets',set())
    for i,p in enumerate([rust,blob]):
        os.link(p,home/f'link{i}')
    scan('hardlinks',set())
    for i in range(2):
        (home/f'link{i}').unlink()
    with changed(root/'package-lock.json') as lock:
        (root/'package-lock.json').write_bytes(lock.replace(b'file:big-kit',b'file:../big-kit'))
        scan('lock-mismatch', {rust})
    original.rename(home/'backup')
    scan('only-offline-copy',{rust})
    (home/'backup').rename(original)
    cache=root/'.npm'
    cache.rename(root/'redirected')
    cache.symlink_to(root/'redirected')
    scan('linked-cache-parent',{rust})
    cache.unlink()
    (root/'redirected').rename(cache)
    for p in [rust,blob]:
        sp.run(['/usr/bin/xattr','-w','local.cache.test','note',p],env=env,check=True)
    scan('extra-data',set())
    for p in [rust,blob]:
        sp.run(['/usr/bin/xattr','-d','local.cache.test',p],env=env,check=True)
    assert all(proof(p)==v for p,v in truth.items())
    scan('intact',targets)
    for i,p in enumerate([rust,blob]):
        sp.run(['/bin/cp','-c',p,home/f'clone{i}'],env=env,check=True)
    scan('apfs-clones',set())
    for p in [rust,blob]:
        p.rename(home/p.name)
    tools(home,env)(root,'cargo','build','--offline','--release')
    npm(root,env,'ci')
    assert all(digest(p)==truth[p][-1] for p in [rust,blob,original,root/'node_modules/big-kit/data.bin'])
    print('PASS offline rebuild and reinstall, hashes identical')


if __name__=='__main__':
    with tempfile.TemporaryDirectory(prefix='review-') as d:
        exercise(Path(d).resolve(),Path(sys.argv[1]).resolve() if len(sys.argv)>1 else None)
