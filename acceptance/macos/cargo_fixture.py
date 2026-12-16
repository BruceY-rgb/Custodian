"""Only called with newly created acceptance roots, never with a user's checkout."""
from pathlib import Path
import hashlib
import os
import subprocess
import time


def seed(root, name="lab", source="pub fn f() -> u32 { 42 }"):
    (root / "src").mkdir()
    (root / "src/lib.rs").write_text(source)
    (root / "Cargo.toml").write_text(f'[package]\nname="{name}"\nversion="0.1.0"\nedition="2021"\n\n[dependencies]\n')
    (root / "Cargo.lock").write_text(f'version = 4\n\n[[package]]\nname = "{name}"\nversion = "0.1.0"\n')
    with (root / ".gitignore").open("a") as f:
        f.write("target/\n")


def build(binary, env, root, success=True):
    tool = Path(subprocess.check_output(["rustup", "which", "rustc"], text=True).strip()).parent
    p = subprocess.run([binary, "--cargo-check", tool], cwd=root, env=env, capture_output=True, text=True, timeout=45)
    if (p.returncode == 0) != success:
        raise RuntimeError("Unexpected provenance result: " + p.stderr[-600:])
    return root / "target"


def settle(target):
    old = time.time() - 3600
    for p in [*target.rglob("*"), target]:
        os.utime(p, (old, old), follow_symlinks=False)


def proof(target):
    def entry(p):
        st = p.lstat()
        data = os.readlink(p) if p.is_symlink() else hashlib.sha256(p.read_bytes()).hexdigest() if p.is_file() else None
        return str(p.relative_to(target)), st.st_dev, st.st_ino, data
    return [entry(p) for p in [target, *sorted(target.rglob("*"))]]
