"""Isolated npm registry evidence. Optional --cache must be a throwaway npm ci cache."""
import argparse
from contextlib import contextmanager
import json
import os
from pathlib import Path
import shutil
from statistics import median
import subprocess as sp
import sys
import tempfile

ROOT=Path(__file__).resolve().parents[2]
sys.path.insert(0,str(ROOT/'acceptance/macos'))
from shared_fixture import shared, session, write
from space_fixture import npm, digest

PROBE=ROOT/'crates/platform/target/release/examples/review_probe'


def proof(path):
    st=path.stat()
    return st.st_dev,st.st_ino,st.st_size,digest(path)


def scan(label, expected, count, probe=PROBE,refs=2):
    lines=sp.check_output([probe],cwd=home,env=env,timeout=120).splitlines()
    assert len(lines)==2
    times=[]
    fingerprints=[]
    for line in lines:
        row=json.loads(line)
        items=row['items']
        actual={Path(i['root'])/i['path']:i['bytes'] for i in items}
        assert all(i['suggested'] and i['selectable'] and i['provenance']=='npm-registry-copy-v1' for i in items)
        assert len(actual)==len(items) and actual=={p:p.stat().st_blocks*512 for p in expected},(label,'wanted',len(expected),'actual',len(items),[r.get('reason') for r in row['kept']][:6])
        assert not any(p.is_relative_to(home/'.npm') for p in actual)
        held=[r for r in row['kept'] if r['kind']=='npm 全局缓存']
        assert len(held)==count and all(f'核实 {refs} 个项目' in r['reason'] for r in held),(label,len(held))
        assert len({r['location'] for r in held})==count
        times.append(round(row['us']/1000,1))
        fingerprints.append(sorted(i['fingerprint'] for i in items))
    assert fingerprints[0]==fingerprints[1]
    print(label,'local',len(actual),'bytes',sum(actual.values()),'global retained',count,'ms',times,flush=True)
    return times


@contextmanager
def damaged(path):
    data=path.read_bytes()
    try:
        path.write_bytes(data[:-1]+bytes([data[-1]^1]))
        yield
    finally:
        path.write_bytes(data)


def controls():
    targets,(original,)=shared(home,env)
    a,b=targets
    root=home/'0/App'
    if args.before:
        scan('old',[],0,args.before)
    scan('two-projects-three-sessions',targets,1)
    idx=next(f for f in (home/'.npm/_cacache/index-v5').rglob('*') if f.is_file())
    local=next(f for f in (root/'.npm/_cacache/index-v5').rglob('*') if f.is_file())
    for path,label in [(original,'global change'),(idx,'global index')]:
        with damaged(path):
            scan(label,[],0)
        with path.open('rb'):
            scan(label+' held',[],0)
    for path,label in [(a,'local change'),(local,'local index'),(root/'package-lock.json','lock')]:
        with damaged(path):
            scan(label,[b],1,refs=1 if label=='lock' else 2)
    for path in [root/'.npmrc',home/'.npmrc',root/'npm-shrinkwrap.json']:
        write(path,'cache=.npm')
        scan('override',[] if path.parent==home else [b],0 if path.parent==home else 1,refs=1)
        path.unlink()
    env['npm_config_cache']=str(root/'.npm')
    scan('environment',[],0)
    del env['npm_config_cache']
    saved={}
    for i in range(2):
        for filename in ('package.json','package-lock.json'):
            p=home/str(i)/'App'/filename
            saved[p]=p.read_bytes()
            data=json.loads(saved[p])
            del (data if filename=='package.json' else data['packages'][''])['dependencies']
            p.write_text(json.dumps(data))
    scan('orphaned lock records',[],0)
    for p,data in saved.items():
        p.write_bytes(data)
    alias=home/'alias'
    os.link(original,alias)
    scan('hardlink',[],0)
    alias.unlink()
    cache=home/'.npm'
    cache.rename(alias)
    scan('missing global',[],0)
    cache.symlink_to(alias)
    scan('symlink global',[],0)
    cache.unlink()
    alias.rename(cache)
    sp.run(['git','add','-f',a],cwd=root,env=env,check=True)
    scan('tracked ignored file',[b],1)
    for i,p in enumerate(targets):
        p.rename(home/str(i)/'removed')
    scan('no local copies',[],1)
    initial=proof(original)
    for i in range(2):
        project=home/str(i)/'App'
        npm(project,env,'ci')
        assert digest(project/'node_modules/fixture-kit/data.bin')==digest(home/'seed/kit/data.bin')
    assert proof(original)==initial
    print('PASS offline ci twice, installed payloads and global identity intact')


def real():
    # Read only an explicit temporary cache populated using this repo's lock.
    src=args.cache.resolve()
    assert src.is_relative_to(Path(tempfile.gettempdir()).resolve()) and src.name=='_cacache'
    def clone(dest):
        # Write distinct files rather than clone shared APFS extents.
        for name in ('content-v2','index-v5'):
            for f in (src/name).rglob('*'):
                assert not f.is_symlink()
                if f.is_file():
                    out=dest/f.relative_to(src)
                    out.parent.mkdir(parents=True,exist_ok=True)
                    out.write_bytes(f.read_bytes())
    global_cache=home/'.npm/_cacache'
    clone(global_cache)
    roots=[home/str(i)/'Custodian' for i in range(2)]
    for r in roots:
        session(r,home,env)
        for f in ('package.json','package-lock.json'):
            shutil.copyfile(ROOT/f,r/f)
        write(r/'.gitignore','.npm/\n')
        npm(r,env,'ci')
    session(roots[0],home,env)
    content=global_cache/'content-v2'
    all_files=[p for p in content.rglob('*') if p.is_file()]
    eligible=[p for p in all_files if p.stat().st_size>=256*1024]
    print('global blobs',len(all_files),'logical',sum(p.stat().st_size for p in all_files),
          'eligible',len(eligible),'allocated',sum(p.stat().st_blocks*512 for p in eligible),flush=True)
    assert eligible
    default_probes=[('default-new',PROBE,len(eligible))]
    if args.before:
        default_probes.insert(0,('default-old',args.before,0))
    default_times={k:[] for k,_,_ in default_probes}
    for i in range(args.rounds):
        for label,probe,count in (default_probes if i%2==0 else reversed(default_probes)):
            default_times[label].append(scan(label+str(i),[],count,probe))
    for label,times in default_times.items():
        print(label,'first/repeat min median max',[(min(c),median(c),max(c)) for c in zip(*times)])
    for r in roots:
        clone(r/'.npm/_cacache')
    targets=[r/'.npm/_cacache'/p.relative_to(global_cache) for r in roots for p in eligible]
    truth={p:proof(p) for p in home.rglob('*') if p.is_file() and '_cacache' in p.parts}
    universe=[p for p in truth if 'content-v2' in p.parts and not p.is_relative_to(global_cache)]
    print('local content count/allocated',len(universe),sum(p.stat().st_blocks*512 for p in universe),
          'eligible logical',sum(p.stat().st_size for p in targets),flush=True)
    versions=[('new',PROBE)]
    if args.before:versions.insert(0,('old',args.before))
    if args.unbatched:versions.insert(1,('individual',args.unbatched))
    results={k:[] for k,_ in versions}
    for i in range(args.rounds):
        for label,probe in (versions if i%2==0 else reversed(versions)):
            results[label].append(scan(label+str(i),targets if label!='old' else [],
                                       len(eligible) if label!='old' else 0,probe))
        assert all(proof(p)==v for p,v in truth.items())
    for k,v in results.items():
        print(k,'first/repeat min median max',[(min(col),median(col),max(col)) for col in zip(*v)])
    installed={p:digest(p) for r in roots for p in (r/'node_modules').rglob('*') if p.is_file()}
    for i,p in enumerate(targets):
        p.rename(home/f'moved-{i}')
    for r in roots:
        npm(r,env,'ci')
    assert installed=={p:digest(p) for r in roots for p in (r/'node_modules').rglob('*') if p.is_file()}
    assert all(proof(p)==v for p,v in truth.items() if p not in targets and 'content-v2' in p.parts)
    print('PASS offline ci, installed files equal',len(installed))


if __name__=='__main__':
    parser=argparse.ArgumentParser()
    for name in ('before','unbatched','cache'):
        parser.add_argument('--'+name,type=Path)
    parser.add_argument('--rounds',type=int,default=5)
    args=parser.parse_args()
    with tempfile.TemporaryDirectory(prefix='review-') as tmp:
        home=Path(tmp).resolve()
        env=dict(HOME=str(home),TMPDIR=str(home.parent),PATH='/usr/bin:/bin:/usr/sbin:/sbin',
                 CODEX_HOME=str(home/'codex'),CLAUDE_CONFIG_DIR=str(home/'claude'),
                 GIT_CONFIG_GLOBAL='/dev/null',GIT_CONFIG_NOSYSTEM='1')
        if args.cache:real()
        else:controls()
