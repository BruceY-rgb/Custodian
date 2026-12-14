"""Create an old database with the supplied engine, then open with current code."""
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT=Path(__file__).resolve().parents[2]
CODE=r"""
use custodian_engine::Engine;
use custodian_platform::NativePlatform;
use std::{path::Path,sync::Arc};
fn main(){
    let mut engine=Engine::open(Path::new("profile"),Arc::new(NativePlatform::default())).unwrap();
    if std::env::args().nth(1).unwrap()=="before"{
        engine.set_background(true).unwrap();
        engine.create_fixture().unwrap();
        engine.set_source("B",false).unwrap();
        let scan=engine.scan_workspace(vec!["Codex".into(),"隔离样例".into()]).unwrap();
        assert_eq!(scan["scans"][0]["version"],3);
        assert_eq!(scan["scans"][0]["rows"].as_array().unwrap().len(),1);
        return
    }
    let old=engine.workspace().unwrap()["scans"][0].clone();
    assert_eq!(old["version"],3);
    let state=engine.state().unwrap();
    assert_eq!(state["background"],true);
    assert_eq!(state["sources"][1]["enabled"],false);
    let scan=engine.scan_workspace(vec!["Codex".into(),"隔离样例".into()]).unwrap();
    assert_eq!(scan["scans"][1],old);
    let now=&scan["scans"][0];
    assert_eq!(now["version"],4);
    assert_eq!(now["rows"].as_array().unwrap().len(),1);
    assert_eq!(now["rows"][0]["nativeId"],"10000000-0000-4000-a000-000000000001");
    assert_eq!(engine.state().unwrap()["receipts"].as_array().unwrap().len(),0);
    println!("PASS old snapshot intact, new v4 row, preserved settings and revocation");
}
"""
if __name__=='__main__':
    if len(sys.argv)!=2:
        sys.exit('usage: upgrade.py BASELINE_SOURCE')
    with tempfile.TemporaryDirectory(prefix='custodian-upgrade-') as folder:
        tmp=Path(folder).resolve()
        profile=tmp/'codex/sessions'
        profile.mkdir(parents=True)
        row=profile/'rollout-2026-12-10T10-00-00-10000000-0000-4000-a000-000000000001.jsonl'
        original=b'{"type":"session_meta","payload":{"name":"Lab","id":"10000000-0000-4000-a000-000000000001"}}\n'
        row.write_bytes(original)
        for step,src in [('before',Path(sys.argv[1])),('after',ROOT)]:
            dest=tmp/step/'crates'
            shutil.copytree(src/'crates',dest,ignore=shutil.ignore_patterns('target','.git'))
            example=dest/'platform/examples'
            example.mkdir(exist_ok=True)
            (example/'upgrade.rs').write_text(CODE)
            subprocess.run(['cargo','build','-q','--locked','--offline','--example','upgrade'],
                cwd=dest/'platform',check=True,env=dict(os.environ,CARGO_TARGET_DIR=str(tmp/step/'target')))
            subprocess.run([tmp/step/'target/debug/examples/upgrade',step],cwd=tmp,check=True,
                env=dict(HOME=str(tmp),CODEX_HOME=str(tmp/'codex'),PATH='/usr/bin:/bin:/usr/sbin:/sbin'))
            if row.read_bytes()!=original:
                raise RuntimeError('test record modified')
