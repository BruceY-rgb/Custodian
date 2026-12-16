"""Real local builds for the large-file tests. Only call in a new throwaway Git repository."""
import base64
import hashlib
import json
import os
from pathlib import Path
import random
import shutil
import subprocess as sp

from automatic_fixture import tools, write

MIB = 1024**2


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def npm(root, env, *args, success=True):
    cli = Path(shutil.which("npm")).resolve()
    child = dict(env, npm_config_userconfig=os.devnull,
                 PATH="/usr/bin:/bin:/usr/sbin:/sbin")
    proc = sp.run([shutil.which("node"), cli, "--ignore-scripts", "--no-audit", "--no-fund",
                   "--offline", *args], env=child, cwd=root, capture_output=True, timeout=90)
    assert (proc.returncode == 0) == success, (args, proc.returncode, proc.stderr[-400:])


def large(root, env, home):
    assert root.is_relative_to(home) and set(p.name for p in root.iterdir()) == {".git"}
    # Do not ignore the installed tree. Its index is a retained control here.
    write(root/".gitignore", "target/\n.npm/\n")
    write(root/"Cargo.toml", '[package]\nname="large"\nversion="1.0.0"\nedition="2021"\n'
          '[dependencies]\nkit={path="kit"}\n')
    write(root/"src/main.rs", "fn main(){println!(\"{}\",kit::BIG[0]);}")
    write(root/"kit/Cargo.toml", '[package]\nname="kit"\nversion="1.0.0"\nedition="2021"\n')
    write(root/"kit/src/lib.rs", 'pub const BIG:&[u8]=include_bytes!("blob"); pub static DATA:&[u8]=BIG;')
    rng = random.Random(471)
    (root/"kit/src/blob").write_bytes(rng.randbytes(10*MIB))
    run = tools(home, env)
    run(root, "cargo", "build", "--offline", "--release")
    rust = next(root.glob("target/release/deps/libkit-*.rmeta"))
    assert rust.stat().st_size > 8*MIB and rust.read_bytes() in rust.with_suffix(".rlib").read_bytes()
    write(root/".npmrc", "cache=.npm\n")
    write(root/"pkg/package.json", '{"name":"big-kit","version":"1.0.0"}')
    (root/"pkg/data.bin").write_bytes(rng.randbytes(9*MIB))
    write(root/"package.json", '{"name":"large","version":"1.0.0","dependencies":{"big-kit":"file:big-kit-1.0.0.tgz"}}')
    # Pack outside the project's cache, so only installation populates it.
    run(root, "npm", "pack", "./pkg")
    npm(root, env, "install")
    lock = json.loads((root/"package-lock.json").read_bytes())
    sri = lock["packages"]["node_modules/big-kit"]["integrity"]
    sha = base64.b64decode(sri.removeprefix("sha512-")).hex()
    content = root/".npm/_cacache/content-v2/sha512"/sha[:2]/sha[2:4]/sha[4:]
    archive = root/"big-kit-1.0.0.tgz"
    assert digest(content) == digest(archive) and hashlib.sha512(content.read_bytes()).hexdigest() == sha
    return (rust, content), (rust.with_suffix(".rlib"), archive)
