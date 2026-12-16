"""Disposable offline projects only. No hooks, network, or project-local tool executables."""
from pathlib import Path
import json
import os
import shutil
import subprocess as sp
import time

ROOT = Path(__file__).resolve().parents[2]
TSC = ROOT / 'node_modules/typescript/bin/tsc'


def write(path, body):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(body)


def tools(home, env):
    node = shutil.which('node')
    npm = Path(shutil.which('npm')).resolve()
    cargo = Path(sp.check_output(['rustup', 'which','cargo'], text=True).strip())
    def run(root, kind, *args):
        cmd = {'cargo':[cargo], 'tsc':[node,TSC], 'npm':[node,npm,'--offline','--ignore-scripts',
            '--no-audit','--no-fund','--cache',home/'npm-cache']}[kind]
        child = dict(env, RUSTC=str(cargo.with_name('rustc')), CARGO_HOME=str(home/'cargo-home'),
                     PATH='/usr/bin:/bin:/usr/sbin:/sbin')
        p=sp.run([*cmd,*args],env=child,cwd=root,text=True,capture_output=True,timeout=120)
        if p.returncode:
            raise RuntimeError(kind+' failed '+(p.stderr+p.stdout)[-500:])
    return run


def typescript(root,run,stem='tsconfig.lib',out='dist',js=False):
    source='sample.js' if js else 'sample.ts'
    write(root/source,'export const answer = 42;\n')
    opts=dict(incremental=True,skipLibCheck=True,noEmit=True)
    path=(out+'/' if out else '')+stem+'.tsbuildinfo'
    if out:
        opts['tsBuildInfoFile']=path
    if js:
        opts['allowJs']=True
    write(root/(stem+'.json'),json.dumps(dict(compilerOptions=opts,files=[source])))
    run(root,'tsc','-p',stem+'.json')
    return root/path


def daily(root,env,home,*,fresh=False):
    run=tools(home,env)
    with (root/'.gitignore').open('a') as ignore:
        ignore.write('target/\nnode_modules/\ndist/\n*.tsbuildinfo\n')
    write(root/'src/main.rs','fn main(){println!("{}",kit::answer())}')
    write(root/'Cargo.toml','[package]\nname="daily"\nversion="1.0.0"\nedition="2021"\n[dependencies]\nkit={path="kit"}\n')
    write(root/'kit/Cargo.toml','[package]\nname="kit"\nversion="1.0.0"\nedition="2021"\n')
    write(root/'kit/src/lib.rs','pub fn answer()->u32{42}')
    run(root,'cargo','build','--release','--offline')
    rust=next(root.glob('target/release/deps/libkit-*.rmeta'))
    assert rust.stat().st_nlink==1 and rust.read_bytes() in rust.with_suffix('.rlib').read_bytes()
    write(root/'local/package.json','{"name":"sample-kit","version":"1.0.0"}')
    write(root/'package.json','{"name":"daily","version":"1.0.0","dependencies":{"sample-kit":"file:sample-kit-1.0.0.tgz"}}')
    run(root,'npm','pack','./local')
    run(root,'npm','install')
    node=root/'node_modules/.package-lock.json'
    ts=typescript(root,run)
    js=typescript(root,run,'tsconfig.client','node_modules/.cache',True)
    if not fresh:
        old = time.time() - 3600
        for p in (rust, node, ts, js):
            os.utime(p, (old, old))
    return rust,node,ts,js
