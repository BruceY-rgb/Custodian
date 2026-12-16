"""Compare the same real, disposable Cargo check outputs with the P0 and current scanners."""
from pathlib import Path
import tempfile
import os
import json
import hashlib
import time
import subprocess as sp
import sys
import uuid
from contextlib import ExitStack
from bench import ROOT, PROBE, write
sys.path.insert(0, str(ROOT / 'acceptance/macos'))
from cargo_fixture import seed, build, settle, proof

POSITIVE = ('solo', 'team', 'module')
NEGATIVE = ('notes', 'same_size', 'fork', 'link', 'hard', 'tracked', 'active', 'held', 'src',
            'replaced', 'no_record', 'corrupt', 'copy', 'empty_dir', 'config', 'late_script', 'shadow', 'file_attr', 'dir_attr', 'root_attr', 'version_edit')


def run(home, stack, binary, before):
    env = dict(HOME=str(home), CODEX_HOME=str(home/'codex'), CLAUDE_CONFIG_DIR=str(home/'claude'),
               PATH='/usr/bin:/bin:/usr/sbin:/sbin', TMPDIR=str(home.parent),
               GIT_CONFIG_GLOBAL='/dev/null', GIT_CONFIG_NOSYSTEM='1', LC_ALL='C')
    state = home/'Library/Application Support/local.custodian.m1'
    evidence = state/'build-records-v1'
    start = time.monotonic()
    cases = {}
    for i, name in enumerate(POSITIVE + NEGATIVE + ('preexisting', 'script', 'failure', 'dependency', 'external')):
        root = home/name
        root.mkdir()
        def git(*args):
            sp.run(['/usr/bin/git', *args], cwd=root, env=env, check=True)
        git('init','-q')
        seed(root, 'lab'+str(i), 'mod sub;' if name == 'module' else 'pub fn f() -> u32 { 42 }')
        if name == 'module':
            write(root/'src/sub.rs','pub const OK: usize = 2;')
        if name == 'preexisting':
            write(root/'target/notes.md','only copy')
        if name == 'failure':
            write(root/'src/lib.rs','syntax error')
        if name == 'dependency':
            with (root/'Cargo.toml').open('a') as f:
                f.write('example="1"\n')
        if name == 'external':
            write(home/'outside.bin','original')
            write(root/'src/lib.rs',f'pub const EXTRA: &[u8] = include_bytes!("{home}/outside.bin");')
        if name == 'script':
            write(root/'build.rs','fn main(){std::fs::write("unexpected", b"test").unwrap();}')
        accept = name in POSITIVE + NEGATIVE
        target = build(binary, env, root, accept)
        record = evidence/hashlib.sha256(os.fsencode(root)).hexdigest()
        if not accept:
            assert not record.exists() and not (root/'unexpected').exists()
            assert (target/'notes.md').read_text()=='only copy' if name=='preexisting' else not target.exists()
            continue
        assert record.is_file() and record.stat().st_mode & 0o077 == 0
        entries = json.loads(record.read_bytes())['outputs']
        assert sorted(entries)==sorted(str(p.relative_to(target)) for p in target.rglob('*'))
        for rel, e in entries.items():
            p = target/rel
            if p.is_file():
                assert e['sha256']==hashlib.sha256(p.read_bytes()).hexdigest()
        data = next(target.glob('debug/deps/*.rmeta'))
        if name=='notes': write(target/'debug/deps/note.o','handwritten')
        if name=='same_size': data.write_bytes(b'Y'*data.stat().st_size)
        if name=='fork': Path(str(data)+'/..namedfork/rsrc').write_bytes(b'mine')
        if name=='link': (target/'extra').symlink_to(root/'src')
        if name=='hard': os.link(data,root/'survivor')
        if name.endswith('_attr'):
            attr_path = dict(file_attr=data, dir_attr=target/'debug', root_attr=target)[name]
            sp.run(['/usr/bin/xattr','-w','org.example.note','only copy',attr_path],env=env,check=True)
        if name=='tracked': git('add','-f',str(data))
        if name=='held': stack.enter_context(data.open('rb'))
        if name=='src': write(root/'src/lib.rs','pub fn f() -> u32 { 43 }')
        if name=='replaced':
            old=data.rename(root/'old')
            data.write_bytes(old.read_bytes())
        if name=='no_record': record.rename(root/'local-record')
        if name=='corrupt': record.write_bytes(b'{')
        if name=='version_edit':
            record.write_bytes(record.read_bytes().replace(b'cargo 1.', b'cargo 9.',1))
            assert b'cargo 9.' in record.read_bytes()
        if name=='copy': record.write_bytes((evidence/hashlib.sha256(os.fsencode(home/'solo')).hexdigest()).read_bytes())
        if name=='empty_dir': (target/'empty').mkdir()
        if name=='config': write(root/'Cargo.lock','changed')
        if name=='late_script': write(root/'build.rs','fn main(){}')
        if name=='shadow': write(target/'.DS_Store', 'note')
        if name!='active': settle(target)
        cases[name] = proof(target)
        key = str(uuid.uuid4())
        write(home/f'codex/sessions/rollout-{key}.jsonl',json.dumps(dict(type='session_meta',payload=dict(id=key,cwd=str(root))))+'\n')
        if name=='team':
            write(home/f'claude/projects/lab/{key}.jsonl',json.dumps(dict(type='custom-title',sessionId=key,cwd=str(root),customTitle='QA'))+'\n')
    print('issuance', len(cases), 'rejected',5,'setup_seconds',round(time.monotonic()-start,2),flush=True)
    # The standalone review probe uses HOME/db as application profile.
    state.rename(home/'db')
    for i in range(5):
        for probe in ([before,PROBE] if i%2==0 else [PROBE,before]):
            if probe is None: continue
            rows = sp.check_output([probe], cwd=home, env=env, text=True).splitlines()
            assert len(rows)==2
            prints = []
            for row in rows:
                report = json.loads(row)
                selected = [Path(x['root']).name for x in report['items']]
                assert sorted(selected)==(sorted(POSITIVE) if probe==PROBE else []), (selected, [(Path(r['root']).name,r.get('reason')) for r in report['kept'] if Path(r['root']).name in POSITIVE])
                assert all(x['path']=='target' and x['suggested'] and x['provenance']=='cargo-check-frozen-twice-v1' for x in report['items'])
                prints.append(sorted(x['fingerprint'] for x in report['items']))
            assert prints[0]==prints[1]
            assert all(proof(home/k/'target')==v for k,v in cases.items())
            print('after' if probe==PROBE else 'before',i, 'selected',sorted(selected),'first_repeat_us',*[json.loads(row)['us'] for row in rows],flush=True)


if __name__=='__main__':
    with tempfile.TemporaryDirectory(prefix='review-') as d, ExitStack() as stack:
        run(Path(d).resolve(),stack,Path(sys.argv[1]).resolve(),Path(sys.argv[2]).resolve() if len(sys.argv)>2 else None)
