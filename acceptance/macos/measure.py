"""Offline paired Release measurements. Inputs are copied to temporary build trees."""
import hashlib, json, os, re, shutil, statistics, subprocess, sys, tempfile, uuid
from pathlib import Path

root=Path(__file__).resolve().parents[2]
program=r'''
use custodian_engine::Engine;
use custodian_platform::NativePlatform;
use std::{path::Path,sync::Arc,time::Instant};
fn main(){
    let mut e=Engine::open(Path::new("db"),Arc::new(NativePlatform::default())).unwrap();
    for _ in 0..2 {
        let t=Instant::now();
        BODY
        println!("{} {}",t.elapsed().as_micros(),count);
    }
}
'''
history='''
let w=e.scan_workspace(vec!["Codex".into()]).unwrap();
let scan=&w["scans"][0];
assert!(scan["errors"].as_array().unwrap().is_empty());
assert!(!scan["unverified"].as_array().is_some_and(|u| !u.is_empty()));
let count=scan["rows"].as_array().unwrap().len();
'''
project='''
let w=e.project_inventory(std::env::var("PROJECT").unwrap()).unwrap();
assert!(w["warnings"].as_array().unwrap().is_empty());
let count=w["bytes"].as_u64().unwrap();
'''
def compile_probe(src, dest, extra=False):
    shutil.copytree(src/"crates",dest/"crates",ignore=shutil.ignore_patterns('target','.git'))
    crate=dest/'crates/platform'
    examples=crate/'examples'
    examples.mkdir(exist_ok=True)
    result={}
    for name,code in [('records',history)]+([('inventory',project)] if extra else []):
        (examples/(name+'.rs')).write_text(program.replace('BODY',code))
        subprocess.run(['cargo','build','-q','--offline','--locked','--release','--example',name],
                       cwd=crate,check=True,env=dict(os.environ,CARGO_TARGET_DIR=str(crate/'target')))
        result[name]=crate/'target/release/examples'/name
    return result
def sample(exe,folder,expected):
    folder.mkdir()
    result=subprocess.run(['/usr/bin/time','-l',exe],cwd=folder,capture_output=True,text=True,check=True,
        env=dict(HOME=str(folder),CODEX_HOME=str(tmp/'codex'),PROJECT=str(tmp/'project'),
                 DEVELOPER_DIR=os.environ.get("DEVELOPER_DIR","/Library/Developer/CommandLineTools"), PATH='/usr/bin:/bin:/usr/sbin:/sbin'))
    rows=[list(map(int,line.split())) for line in result.stdout.splitlines()]
    assert len(rows)==2 and all(n==expected for _,n in rows),rows
    peak=int(re.search(r'(\d+)\s+maximum resident',result.stderr)[1])
    cpu=sum(map(float,re.search(r'real\s+([0-9.]+) user\s+([0-9.]+) sys',result.stderr).groups()))
    size=sum(p.stat().st_size for p in (folder/'db').glob('*.sqlite3*'))
    return [rows[0][0]/1000,rows[1][0]/1000,round(peak/1048576,2),cpu,size]
def report(name,samples):
    print(name, json.dumps(dict(columns=['first_ms','again_ms','peak_MiB','cpu_seconds','db_bytes'],
        median=list(map(statistics.median,zip(*samples))),runs=samples)),flush=True)
if __name__=='__main__':
    if len(sys.argv)!=2 or sys.platform!='darwin':
        sys.exit('usage on macOS: measure.py BASELINE_SOURCE')
    with tempfile.TemporaryDirectory(prefix='custodian-bench-') as directory:
        tmp=Path(directory).resolve()
        a=compile_probe(Path(sys.argv[1]),tmp/'before')
        b=compile_probe(root,tmp/'after',True)
        sessions=tmp/'codex/sessions'
        sessions.mkdir(parents=True)
        h=hashlib.sha256()
        for i in range(1000):
            key=str(uuid.UUID(int=i+1,version=4))
            line=json.dumps(dict(type='session_meta',payload=dict(id=key,name="Entry"))).encode()
            (sessions/f'rollout-2026-12-01T01-00-00-{key}.jsonl').write_bytes(line)
            h.update(line)
        print('dataset',h.hexdigest(),flush=True)
        pairs=[[],[]]
        for i in range(5):
            for j in (i%2,1-i%2):
                pairs[j].append(sample((a,b)[j]['records'],tmp/f'run{i}-{j}',1000))
        for k,v in zip(('before','after'),pairs): report(k,v)
        expected=0
        for i in range(100):
            d=tmp/f'project/node_modules/pkg{i}'
            d.mkdir(parents=True)
            for f in range(1000):
                path=d/str(f)
                path.write_bytes(b'x')
                expected+=path.stat().st_blocks*512
            if i in (9,99):
                report(str((i+1)*1000),[sample(b['inventory'],tmp/f'project{i}-{j}',expected) for j in range(5)])
