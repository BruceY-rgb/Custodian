"""Isolated, offline npm cache fixture. No network or existing user cache."""
import base64
import hashlib
import json
from pathlib import Path
import random
import shutil
import subprocess as sp
import uuid

from automatic_fixture import write, tools


def session(root,home,env):
    root.mkdir(parents=True,exist_ok=True)
    sp.run(['git','init','-q',root],env=env,check=True)
    key=str(uuid.uuid4())
    path=home/f'codex/sessions/rollout-{key}.jsonl'
    write(path,json.dumps(dict(type='session_meta',payload=dict(id=key,cwd=str(root))))+'\n')
    return path


def shared(home,env,n=2):
    assert not (home/'.npm/_cacache').exists()
    seed=home/'seed'
    write(seed/'kit/package.json','{"name":"fixture-kit","version":"1.0.0"}')
    (seed/'kit/data.bin').write_bytes(random.Random(781).randbytes(2*1024**2))
    tools(home,env)(seed,'npm','pack','./kit')
    source=seed/'fixture-kit-1.0.0.tgz'
    digest=hashlib.sha512(source.read_bytes()).digest()
    h=digest.hex()
    sri='sha512-'+base64.b64encode(digest).decode()
    url='https://registry.npmjs.org/fixture-kit/-/fixture-kit-1.0.0.tgz'
    key='make-fetch-happen:request-cache:'+url
    manifest=dict(name='app',version='1.0.0',dependencies={'fixture-kit':'1.0.0'})
    packages={'':manifest,'node_modules/fixture-kit':dict(version='1.0.0',integrity=sri,resolved=url)}
    lock=dict(name='app',version='1.0.0',requires=True,lockfileVersion=3,packages=packages)
    roots=[home/str(i)/'App' for i in range(n)]
    dirs=[home/'.npm']
    for i,root in enumerate(roots):
        session(root,home,env)
        write(root/'package.json',json.dumps(manifest))
        write(root/'package-lock.json',json.dumps(lock))
        write(root/'.gitignore','.npm/\n.npm-cache/\n')
        dirs.append(root/('.npm-cache' if i%2 else '.npm'))
    session(roots[0],home,env)
    # Seed real cacache buckets with a generated tarball and a public registry-shaped key.
    script="""
const [npm,source,key,url,...caches]=process.argv.slice(1)
const cc=require(require.resolve('cacache',{paths:[npm]}))
const bytes=require('fs').readFileSync(source)
const metadata={url,reqHeaders:{},resHeaders:{'content-type':'application/octet-stream'},time:Date.now(),options:{compress:true}}
;(async()=>{for(const c of caches)await cc.put(c,key,bytes,{metadata})})().catch(e=>{console.error(e);process.exit(1)})
"""
    sp.run([shutil.which('node'),'-e',script,Path(shutil.which('npm')).resolve(),source,key,url,
            *(d/'_cacache' for d in dirs)],cwd=home,env=env,check=True)
    paths=[d/'_cacache/content-v2/sha512'/h[:2]/h[2:4]/h[4:] for d in dirs]
    assert all(p.read_bytes()==source.read_bytes() for p in paths)
    return paths[1:], [paths[0]]
