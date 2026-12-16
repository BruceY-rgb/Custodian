"""Offline, disposable store records and real cargo output. Never read user caches."""
import base64
import hashlib
import io
import json
import random
import zipfile

from automatic_fixture import write, tools
from shared_fixture import session


def reuse(home, env):
    rust, yarn, pnpm = [home / d for d in ('Rust', 'Yarn', 'Pnpm')]
    for root in (rust, yarn, pnpm):
        session(root, home, env)
        write(root/'.gitignore', '.yarn/cache/\n.pnpm-store/\nnode_modules/\ntarget/\n')
    blob = random.Random(17).randbytes(1024**2)
    write(rust/'Cargo.toml', '[package]\nname="starter"\nversion="0.1.0"\nedition="2021"\n[profile.dev]\ndebug=0\n')
    write(rust/'src/lib.rs', 'pub static ITEM: &[u8] = include_bytes!("blob");pub fn test() -> u32 {0}')
    (rust/'src/blob').write_bytes(blob)
    tools(home, env)(rust, 'cargo', 'build', '--offline')
    obj = next(p for p in rust.glob('target/debug/incremental/*/*/*.o') if p.stat().st_size >= len(blob))
    lib = next(rust.glob('target/debug/deps/libstarter-*.rlib'))

    for root in (pnpm, yarn):
        write(root/'package.json', '{"name":"sample","dependencies":{"kit":"1.0.0"}}')
    archive = io.BytesIO()
    with zipfile.ZipFile(archive, 'w') as z:
        z.writestr(zipfile.ZipInfo('node_modules/kit/index.js'), blob)
    content = archive.getvalue()
    checksum = hashlib.sha512(content).hexdigest()
    ident = hashlib.sha512(b'kit').hexdigest()
    locator = hashlib.sha512((ident+'npm:1.0.0').encode()).hexdigest()[:10]
    stem = 'kit-npm-1.0.0-'+locator
    write(yarn/'.yarnrc.yml', 'nodeLinker: node-modules\n')
    write(yarn/'yarn.lock', f'''# fixture
__metadata:
  version: 8
  cacheKey: 10c0

"kit@npm:1.0.0":
  version: 1.0.0
  resolution: "kit@npm:1.0.0"
  checksum: 10c0/{checksum}
  linkType: hard

"sample@workspace:.":
  dependencies:
    kit: "npm:1.0.0"
''')
    write(yarn/'node_modules/.yarn-state.yml', '__metadata:\n  nmMode: classic\n\n"kit@npm:1.0.0":\n  locations:\n    - "node_modules/kit"\n')
    local = yarn/f'.yarn/cache/{stem}-{checksum[:10]}.zip'
    backup = home/f'.yarn/berry/cache/{stem}-10c0.zip'
    for path in (local, backup):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(content)

    stores = [pnpm/'.pnpm-store/v10', home/'Library/pnpm/store/v10']
    write(pnpm/'node_modules/.modules.yaml', f'# fixture\nnodeLinker: isolated\npackageManager: pnpm@10.20.0\nstoreDir: {stores[1]}\n')
    def sri(data):
        return 'sha512-'+base64.b64encode(hashlib.sha512(data).digest()).decode()
    write(pnpm/'pnpm-lock.yaml', f"""lockfileVersion: '9.0'
importers:

  .:
    dependencies:
      kit:
        specifier: 1.0.0
        version: 1.0.0

packages:

  kit@1.0.0:
    resolution: {{integrity: {sri(content)}}}

snapshots:

  kit@1.0.0: {{}}
""")
    entry = dict(size=len(blob), integrity=sri(blob), mode=420)
    index = dict(name='kit', version='1.0.0', requiresBuild=False, files={'index.js':entry})
    digest = hashlib.sha512(blob).hexdigest()
    file = f'files/{digest[:2]}/{digest[2:]}'
    for store in stores:
        write(store/f'index/{checksum[:2]}/{checksum[2:64]}-kit@1.0.0.json', json.dumps(index))
        (store/file).parent.mkdir(parents=True, exist_ok=True)
        (store/file).write_bytes(blob)
    return [obj, local, stores[0]/file], [lib, backup, stores[1]/file]
