"""Real macOS builds in a synthetic profile. Pass a saved baseline probe for paired measurements."""
from contextlib import ExitStack
import hashlib
import json
import os
from pathlib import Path
import shutil
from statistics import median
import subprocess as sp
import sys
import tempfile
import uuid
import select

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0,str(ROOT/'acceptance/macos'))
from automatic_fixture import daily, tools, typescript, write, TSC

PROBE = ROOT/'crates/platform/target/release/examples/review_probe'


def mark(home, root):
    key = str(uuid.uuid4())
    write(home/f'codex/sessions/rollout-{key}.jsonl',
          json.dumps(dict(type='session_meta',payload=dict(id=key,cwd=str(root))))+'\n')


def digest(path):
    m = path.stat()
    return m.st_dev, m.st_ino, hashlib.sha256(path.read_bytes()).digest()


def scan(home, env, binary, expected):
    raw = sp.check_output([binary], cwd=home, env=env, timeout=420)
    rows = [json.loads(line) for line in raw.splitlines()]
    assert len(rows)==2
    for row in rows:
        items = row['items']
        paths = {Path(i['root'])/i['path'] for i in items}
        assert len(paths)==len(items) and all(i['suggested'] and i['selectable'] for i in items)
        if paths != expected:
            print('unexpected', sorted(str(p.relative_to(home)) for p in paths-expected))
            print('missing', sorted(str(p.relative_to(home)) for p in expected-paths))
            print('reasons', [i.get('reason') for i in row['kept'] if Path(i['root'])/i.get('path','') in expected])
            raise AssertionError("candidate set changed")
    ids = [sorted(i['fingerprint'] for i in row['items']) for row in rows]
    assert ids[0]==ids[1]
    return [round(row['us']/1000,1) for row in rows]


def exercise(home, env, stack):
    run = tools(home,env)
    seed = home/'normal'
    seed.mkdir()
    sp.run(['git','init','-q'],cwd=seed,env=env,check=True)
    mark(home,seed)
    mark(home,seed)
    new = daily(seed,env,home,fresh="--fresh" in sys.argv)
    # Existing supported configurations are the comparison workload.
    old = [typescript(seed,run,'tsconfig'+suffix,'') for suffix in ('','.app','.node','.build','.test','.web')]
    write(seed/'tsconfig.server.json', json.dumps(dict(compilerOptions=dict(incremental=True,
        skipLibCheck=True,noEmit=True,outDir="dist"),files=["sample.ts"])))
    run(seed,'tsc','-p','tsconfig.server.json')
    extra = seed/'dist/tsconfig.server.tsbuildinfo'
    expected = set(new+tuple(old)) | {extra}
    before = set(old)
    files = list(expected)
    for case in ('second','edited','busy','shared','extra','proof','link'):
        root = home/case
        shutil.copytree(seed,root)
        mark(home,root)
        for rule in root.glob('target/release/deps/*.d'):
            rule.write_bytes(rule.read_bytes().replace(bytes(seed),bytes(root)))
        for path in old:
            clone = root/path.name
            if case=='second':
                files.append(clone)
                before.add(clone)
                expected.add(clone)
            else:
                clone.unlink()
        emitted = root/extra.relative_to(seed)
        if case=='second':
            expected.add(emitted)
            files.append(emitted)
        else:
            emitted.unlink()
        paths = [root/p.relative_to(seed) for p in new]
        rust, node, ts, js = paths
        if case=='second':
            expected.update(paths)
        if case=='edited':
            rust.write_bytes(rust.read_bytes()[:-1]+bytes([rust.read_bytes()[-1]^1]))
            node.write_bytes(node.read_bytes()+b'\n')
            record = json.loads(ts.read_bytes())
            record["fileNames"][0] = "Important-private-notes.ts"
            ts.write_text(json.dumps(record,separators=(",",":")))
            js.write_text(js.read_text()[:-1]+',"notes":"keep"}')
        if case=='busy':
            for p in paths:
                stack.enter_context(p.open('rb'))
        if case=='shared':
            for p in paths:
                os.link(p,root/('copy-'+p.name))
        if case=='extra':
            for p in paths:
                sp.run(['/usr/bin/xattr','-w','local.cache.test','only copy',p],env=env,check=True)
        if case=='proof':
            lib = rust.with_suffix('.rlib')
            lib.write_bytes(lib.read_bytes().replace(rust.read_bytes(),b'X'*rust.stat().st_size)+rust.read_bytes())
            (root/'package-lock.json').write_text('{}')
            (root/'sample.ts').write_text('export const answer = 1')
            (root/'sample.js').write_text('export const answer = 1')
        if case=='link':
            for folder in ('dist','node_modules','target'):
                d = root/folder
                dest = root/(folder+'-kept')
                d.rename(dest)
                d.symlink_to(dest)
        files.extend(paths)
    assert len(set(files)) == 46 and expected.issubset(files)
    controls = {p:digest(p) for p in files}
    print('real files',len(files),'existing',len(before),'new',len(expected-before),'must retain',len(files)-len(expected),flush=True)
    probes = [(PROBE,expected)]
    if '--same-coverage' in sys.argv:
        probes.insert(0,(Path(sys.argv[sys.argv.index('--same-coverage')+1]).resolve(),expected))
    elif len(sys.argv)==2 and sys.argv[1]!='--fresh':
        probes.insert(0,(Path(sys.argv[1]).resolve(),before))
    timings = [[] for _ in probes]
    for i in range(5 if len(probes)>1 else 1):
        for k in (range(len(probes)) if i%2==0 else reversed(range(len(probes)))):
            ms = scan(home,env,*probes[k])
            timings[k].append(ms)
            print('pair',i+1,'expected',len(probes[k][1]),'first/repeat ms',ms,flush=True)
            assert all(digest(p)==d for p,d in controls.items())
    for times in timings:
        print('first/repeat min median max',[[min(col),median(col),max(col)] for col in zip(*times)])
    # tsc releases the file handle between rebuilds, but the project is active.
    watch = sp.Popen([shutil.which('node'),TSC,'-p','tsconfig.client.json','--watch','--preserveWatchOutput'],
                     env=env,cwd=seed,stdout=sp.PIPE,stderr=sp.STDOUT)
    try:
        output = b''
        while b'Watching for file changes' not in output:
            assert select.select([watch.stdout],[],[],90)[0] and watch.poll() is None
            output += os.read(watch.stdout.fileno(),8192)
        scan(home,env,PROBE,{p for p in expected if seed not in p.parents})
        print("PASS active watch retained entire project")
    finally:
        watch.terminate()
        watch.wait(timeout=10)
    for p in new:
        p.rename(home/('saved-'+p.name))
    run(seed,'cargo','build','--offline','--release')
    run(seed,'npm','install')
    for stem in ['lib','client']:
        run(seed,'tsc','-p','tsconfig.'+stem+'.json')
    assert all(digest(p)[-1]==controls[p][-1] for p in new)
    print('PASS all four caches regenerated with same SHA-256')


if __name__=='__main__':
    with tempfile.TemporaryDirectory(prefix='review-') as tmp, ExitStack() as stack:
        home = Path(tmp).resolve()
        env = dict(HOME=str(home), CODEX_HOME=str(home/'codex'), CLAUDE_CONFIG_DIR=str(home/'claude'),
                   PATH='/usr/bin:/bin:/usr/sbin:/sbin', GIT_CONFIG_GLOBAL='/dev/null',
                   GIT_CONFIG_NOSYSTEM='1', TMPDIR=str(home.parent), LC_ALL='C')
        exercise(home,env,stack)
