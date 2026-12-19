//! Only an explicit local CLI invocation creates a record. Scan, preview and
//! execution read it from the application profile, never from a checkout.
use super::*;
use crate::build_record::{parse_record, portable, Entries, Entry, Record, LIMIT, METHOD};
use std::{
    ffi::CString,
    os::unix::fs::{DirBuilderExt, MetadataExt},
    process::Command,
};

const MAX_BYTES: u64 = 128 * 1024 * 1024;
const INVALID: &str = "构建输入、产物或本机记录不一致";
fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn project_id(root: &Path) -> String {
    hash(root.as_os_str().as_encoded_bytes())
}

fn owned(path: &Path, dev: u64) -> PResult<fs::Metadata> {
    let m = path.symlink_metadata().map_err(err)?;
    use std::os::macos::fs::MetadataExt as _;
    if m.dev() != dev
        || m.uid() != unsafe { libc::geteuid() }
        || m.mode() & 0o022 != 0
        || m.st_flags() & 0x4000_0000 != 0
        || !(m.is_dir() || (m.is_file() && m.nlink() == 1))
    {
        return Err("目录共享、跨卷、含链接或无法核实所有权".into());
    }
    Ok(m)
}

// macOS supplies provenance and a backup exclusion marker on Cargo output.
// Seal their exact bytes as well. An unknown stream can be the only copy of user data.
pub(super) fn attrs(path: &Path) -> PResult<String> {
    cache_attrs(path, false)
}

// Only accept the short quarantine record seen on Antigravity cache files.
// Read and fingerprint the raw value. Never remove or rewrite the attribute.
fn quarantine(value: &[u8]) -> bool {
    let mut fields = value.split(|&b| b == b';');
    for len in [4, 8] {
        let field = fields.next().unwrap_or_default();
        if field.len() != len || !field.iter().all(u8::is_ascii_hexdigit) {
            return false;
        }
    }
    let agent = fields.next().unwrap_or_default();
    (1..=64).contains(&agent.len())
        && agent
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || b" ._-".contains(b))
        && fields.next() == Some(&[][..])
        && fields.next().is_none()
}

#[test]
fn quarantine_requires_short_system_record() {
    assert!(quarantine(b"0081;67fa0099;Sample;"));
    assert!(!quarantine(b"private notes"));
    assert!(!quarantine(b"0081;67fa0099;Sample;notes"));
    assert!(!quarantine(b"0081;67fa0099;Sample;;"));
    assert!(!quarantine(b"008x;67fa0099;Sample;"));
}

pub(super) fn cache_attrs(path: &Path, antigravity: bool) -> PResult<String> {
    let p = CString::new(path.as_os_str().as_encoded_bytes()).map_err(err)?;
    let mut names = [0u8; 1024];
    // Both buffers live for each syscall and are bounded by the lengths passed in.
    let n = unsafe {
        libc::listxattr(
            p.as_ptr(),
            names.as_mut_ptr().cast(),
            names.len(),
            libc::XATTR_NOFOLLOW,
        )
    };
    if n < 0 {
        return Err(INVALID.into());
    }
    let mut fields = std::collections::BTreeMap::new();
    for name in names[..n as usize]
        .split(|b| *b == 0)
        .filter(|s| !s.is_empty())
    {
        let marker = antigravity && name == b"com.apple.quarantine";
        if !marker
            && name != b"com.apple.provenance"
            && name != b"com.apple.metadata:com_apple_backup_excludeItem"
        {
            return Err("含额外扩展属性，保留原件".into());
        }
        let key = CString::new(name).map_err(err)?;
        let mut buf = [0u8; 1024];
        let len = unsafe {
            libc::getxattr(
                p.as_ptr(),
                key.as_ptr(),
                buf.as_mut_ptr().cast(),
                buf.len(),
                0,
                libc::XATTR_NOFOLLOW,
            )
        };
        if len < 0 {
            return Err(INVALID.into());
        }
        if marker && !quarantine(&buf[..len as usize]) {
            return Err("无法核实隔离属性，保留原件".into());
        }
        fields.insert(
            std::str::from_utf8(name).map_err(err)?,
            hash(&buf[..len as usize]),
        );
    }
    Ok(hash(&serde_json::to_vec(&fields).map_err(err)?))
}

fn output_key(platform: &dyn Platform, target: &Path) -> PResult<String> {
    Ok(format!(
        "{}:{}:{}",
        platform.directory_key(target)?,
        target.symlink_metadata().map_err(err)?.mode(),
        attrs(target)?
    ))
}

fn snapshot(
    platform: &dyn Platform,
    dir: &Path,
    inputs: bool,
    check: &dyn Fn() -> PResult<()>,
) -> PResult<Entries> {
    let dev = dir.symlink_metadata().map_err(err)?.dev();
    if !owned(dir, dev)?.is_dir() || dir.canonicalize().map_err(err)? != dir {
        return Err(INVALID.into());
    }
    let mut pending = vec![];
    let mut result = Entries::new();
    let mut remaining = MAX_BYTES;
    if inputs {
        for other in [
            "build.rs",
            ".cargo",
            "rust-toolchain",
            "rust-toolchain.toml",
        ] {
            if !matches!(dir.join(other).symlink_metadata(), Err(e) if e.kind()==std::io::ErrorKind::NotFound)
            {
                return Err("本轮只支持没有脚本或工具覆盖的独立 Cargo 项目".into());
            }
        }
        pending.extend(["Cargo.toml", "Cargo.lock", "src"].map(|n| dir.join(n)));
    } else {
        pending.push(dir.to_owned());
    }
    while let Some(path) = pending.pop() {
        check()?;
        let rel = path
            .strip_prefix(dir)
            .map_err(err)?
            .to_str()
            .ok_or(INVALID)?;
        if path != dir && (!portable(rel) || rel.split('/').any(|s| s.eq_ignore_ascii_case(".git")))
        {
            return Err(INVALID.into());
        }
        let m = owned(&path, dev)?;
        let mut entry = if m.is_dir() {
            if matches!(rel, "Cargo.toml" | "Cargo.lock") {
                return Err(INVALID.into());
            }
            for file in fs::read_dir(&path).map_err(err)? {
                if pending.len() + result.len() >= LIMIT - 1 {
                    return Err("超出来源核验数量限制".into());
                }
                pending.push(file.map_err(err)?.path());
            }
            if path == dir {
                continue;
            }
            Entry {
                key: platform.directory_key(&path)?,
                mode: m.mode(),
                sha256: None,
                bytes: 0,
            }
        } else {
            if inputs && !(matches!(rel, "Cargo.toml" | "Cargo.lock") || rel.ends_with(".rs")) {
                return Err(INVALID.into());
            }
            remaining = remaining
                .checked_sub(m.len())
                .ok_or("超出来源核验大小限制")?;
            require_plain_data(&path)?;
            let f = identify_checked(platform, &path, check)?;
            if f.bytes != m.len() {
                return Err(INVALID.into());
            }
            Entry {
                key: f.key,
                mode: m.mode(),
                sha256: Some(f.sha256),
                bytes: f.bytes,
            }
        };
        if !inputs {
            entry.key.push_str(&format!(":{}", attrs(&path)?));
        }
        result.insert(rel.into(), entry);
    }
    Ok(result)
}

fn store(data: &Path, create: bool) -> PResult<PathBuf> {
    let path = data.join("build-records-v1");
    if create {
        match fs::DirBuilder::new().mode(0o700).create(&path) {
            Ok(()) => (),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
            Err(e) => return Err(err(e)),
        }
    }
    let m = owned(&path, data.metadata().map_err(err)?.dev())?;
    if !m.is_dir() || m.mode() & 0o077 != 0 || path.canonicalize().map_err(err)? != path {
        return Err(INVALID.into());
    }
    Ok(path)
}

fn digest(entries: &Entries) -> PResult<String> {
    Ok(hash(&serde_json::to_vec(entries).map_err(err)?))
}

pub(super) fn intact(platform: &dyn Platform, path: &Path, expected: &str) -> PResult<bool> {
    if digest(&snapshot(platform, path, false, &|| Ok(()))?)? != expected {
        // Never re-trash a restored directory that may now contain new data.
        return Err("构建目录与原清单不一致，已保留在原位".into());
    }
    Ok(true)
}

/// The only lookup key comes from the verified Git root. Receipt strings are never opened.
pub(super) fn verify(
    platform: &dyn Platform,
    data: &Path,
    root: &Path,
    check: &dyn Fn() -> PResult<()>,
) -> PResult<(String, String)> {
    let project = project_id(root);
    let file = store(data, false)?.join(&project);
    let dev = data.metadata().map_err(err)?.dev();
    let meta = owned(&file, dev)?;
    if !meta.is_file() || meta.len() > 2 * 1024 * 1024 || meta.mode() & 0o077 != 0 {
        return Err(INVALID.into());
    }
    let raw = fs::read(&file).map_err(err)?;
    let r = parse_record(&raw)?;
    let target = root.join("target");
    if r.project != project
        || r.root_key != platform.directory_key(root)?
        || r.target_key != output_key(platform, &target)?
        || !owned(&target, dev)?.is_dir()
        || snapshot(platform, root, true, check)? != r.inputs
        || snapshot(platform, &target, false, check)? != r.outputs
    {
        return Err(INVALID.into());
    }
    Ok((hash(&raw), digest(&r.outputs)?))
}

fn validate_package(dir: &Path) -> PResult<()> {
    let manifest = fs::read_to_string(dir.join("Cargo.toml"))
        .map_err(err)?
        .parse::<toml::Table>()
        .map_err(err)?;
    let package = manifest
        .get("package")
        .and_then(toml::Value::as_table)
        .ok_or(INVALID)?;
    if package.keys().any(|k| {
        !matches!(
            k.as_str(),
            "name" | "version" | "edition" | "rust-version" | "description" | "license" | "authors"
        )
    }) || manifest.iter().any(|(k, v)| {
        k != "package" && !(k == "dependencies" && v.as_table().is_some_and(|t| t.is_empty()))
    }) || !(dir.join("src/lib.rs").is_file() || dir.join("src/main.rs").is_file())
    {
        return Err("仅支持标准入口、无依赖和构建脚本的独立 Cargo 包".into());
    }
    Ok(())
}

fn copy_inputs(root: &Path, dest: &Path, inputs: &Entries) -> PResult<()> {
    for (name, entry) in inputs {
        let path = dest.join(name);
        if let Some(expected) = &entry.sha256 {
            let bytes = fs::read(root.join(name)).map_err(err)?;
            if hash(&bytes) != *expected {
                return Err(INVALID.into());
            }
            fs::File::create_new(path)
                .map_err(err)?
                .write_all(&bytes)
                .map_err(err)?;
        } else {
            fs::create_dir(path).map_err(err)?;
        }
    }
    validate_package(dest)
}

fn publish(from: &Path, to: &Path) -> PResult<()> {
    let a = CString::new(from.as_os_str().as_encoded_bytes()).map_err(err)?;
    let b = CString::new(to.as_os_str().as_encoded_bytes()).map_err(err)?;
    // Both strings stay alive across renamex_np. Never replace a concurrent target.
    if unsafe { libc::renamex_np(a.as_ptr(), b.as_ptr(), libc::RENAME_EXCL) } != 0 {
        return Err(err(std::io::Error::last_os_error()));
    }
    Ok(())
}

// Cargo 1.92 binary dep-info v1. Only workspace-relative files without checksums
// and an empty environment list are supported. Unknown encodings fail closed.
// Cargo writes this set in random order. Compare sorted entries between runs,
// then seal the untouched bytes of the second file for every subsequent check.
fn dependencies(mut raw: &[u8], inputs: &Entries) -> PResult<Vec<String>> {
    fn number(bytes: &mut &[u8]) -> PResult<usize> {
        let mut n = [0; 4];
        bytes.read_exact(&mut n).map_err(err)?;
        Ok(u32::from_le_bytes(n) as usize)
    }
    raw = raw.strip_prefix(&[1, 0, 0, 0, 255, 1]).ok_or(INVALID)?;
    let count = number(&mut raw)?;
    if count == 0 || count > inputs.len() {
        return Err(INVALID.into());
    }
    let mut paths = vec![];
    for _ in 0..count {
        raw = raw.strip_prefix(&[0]).ok_or("构建引用了外部输入，保留")?;
        let n = number(&mut raw)?;
        let (name, rest) = raw.split_at_checked(n).ok_or(INVALID)?;
        let path = std::str::from_utf8(name).map_err(err)?;
        if !path.starts_with("src/") || !inputs.get(path).is_some_and(|e| e.sha256.is_some()) {
            return Err(INVALID.into());
        }
        paths.push(path.to_string());
        raw = rest.strip_prefix(&[0]).ok_or(INVALID)?;
    }
    paths.sort();
    if raw != [0, 0, 0, 0] || paths.windows(2).any(|p| p[0] == p[1]) {
        return Err(INVALID.into());
    }
    Ok(paths)
}

fn reproducible(
    dir: &Path,
    outputs: &Entries,
    inputs: &Entries,
) -> PResult<std::collections::BTreeMap<String, Vec<String>>> {
    let mut deps = std::collections::BTreeMap::new();
    for (path, entry) in outputs {
        let parts = path.split('/').collect::<Vec<_>>();
        if let ["debug", ".fingerprint", _, name] = parts.as_slice() {
            if name.starts_with("dep-") {
                let raw = fs::read(dir.join(path)).map_err(err)?;
                if Some(hash(&raw)) != entry.sha256 {
                    return Err(INVALID.into());
                }
                deps.insert(path.clone(), dependencies(&raw, inputs)?);
            }
        }
    }
    if deps.is_empty() || deps.len() != outputs.keys().filter(|s| s.ends_with(".rmeta")).count() {
        return Err(INVALID.into());
    }
    Ok(deps)
}

fn equivalent(
    a: &Entries,
    b: &Entries,
    deps: &std::collections::BTreeMap<String, Vec<String>>,
) -> bool {
    a.len() == b.len()
        && a.iter().all(|(k, v)| {
            b.get(k).is_some_and(|w| {
                (v.mode, v.bytes) == (w.mode, w.bytes)
                    && (v.sha256 == w.sha256 || deps.contains_key(k))
            })
        })
}

/// Caller explicitly selects the trusted, installed toolchain directory.
/// No command, tool path, config or build script is taken from a scan result.
pub fn cargo_check(platform: &dyn Platform, data: &Path, root: &Path, bin: &Path) -> PResult<()> {
    let dev = inventory::root_check(root)?;
    let target = root.join("target");
    if !matches!(target.symlink_metadata(),Err(e) if e.kind()==std::io::ErrorKind::NotFound) {
        return Err("已有 target，保留原目录，不予登记".into());
    }
    check_directory(&root.join(".git"))?;
    let root_key = platform.directory_key(root)?;
    if !bin.is_absolute() || bin.canonicalize().map_err(err)? != bin || bin.starts_with(root) {
        return Err("请指定项目外可信 Rust 工具链的绝对 bin 路径".into());
    }
    let inputs = snapshot(platform, root, true, &|| Ok(()))?;
    fs::create_dir_all(data).map_err(err)?;
    let data = data.canonicalize().map_err(err)?;
    if data.starts_with(root) || !owned(&data, dev)?.is_dir() {
        return Err(INVALID.into());
    }
    let records = store(&data, true)?;
    // Cargo also searches ancestors of the current working directory.
    for parent in records.ancestors() {
        for name in [".cargo/config", ".cargo/config.toml", "Cargo.toml"] {
            if !matches!(parent.join(name).symlink_metadata(),Err(e) if e.kind()==std::io::ErrorKind::NotFound)
            {
                return Err("暂存路径存在外部 Cargo 配置".into());
            }
        }
    }
    let stage = tempfile::tempdir_in(&records).map_err(err)?;
    let work = stage.path().join("package");
    fs::create_dir(&work).map_err(err)?;
    copy_inputs(root, &work, &inputs)?;
    let command = |name: &str| -> PResult<Command> {
        let exe = bin.join(name);
        if !exe.symlink_metadata().map_err(err)?.is_file() {
            return Err(INVALID.into());
        }
        let mut c = Command::new(exe);
        c.current_dir(&work)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", stage.path())
            .env("CARGO_HOME", stage.path().join("home"))
            .env("RUSTC", bin.join("rustc"))
            .env("CARGO_INCREMENTAL", "0")
            .env("CARGO_CACHE_RUSTC_INFO", "0");
        Ok(c)
    };
    let version = |name: &str| -> PResult<String> {
        let v = command(name)?.arg("--version").output().map_err(err)?;
        if !v.status.success() {
            return Err(INVALID.into());
        }
        Ok(String::from_utf8(v.stdout).map_err(err)?.trim().into())
    };
    let cargo = version("cargo")?;
    let rustc = version("rustc")?;
    let staged = work.join("target");
    let build = || -> PResult<Entries> {
        if !command("cargo")?
            .args(["check", "--frozen"])
            .status()
            .map_err(err)?
            .success()
        {
            return Err("离线检查失败，未登记".into());
        }
        snapshot(platform, &staged, false, &|| Ok(()))
    };
    let first = build()?;
    let deps = reproducible(&staged, &first, &inputs)?;
    fs::rename(&staged, stage.path().join("reference")).map_err(err)?;
    let outputs = build()?;
    if deps != reproducible(&staged, &outputs, &inputs)?
        || !equivalent(&first, &outputs, &deps)
        || !outputs.keys().any(|s| s.ends_with(".rmeta"))
        || inputs != snapshot(platform, root, true, &|| Ok(()))?
        || root_key != platform.directory_key(root)?
    {
        return Err(INVALID.into());
    }
    let project = project_id(root);
    let mut record = Record {
        method: METHOD.into(),
        platform: "macos".into(),
        project: project.clone(),
        root_key,
        target_key: output_key(platform, &staged)?,
        cargo,
        rustc,
        inputs,
        outputs,
        checksum: String::new(),
    };
    record.checksum = record.checksum()?;
    let bytes = serde_json::to_vec(&record).map_err(err)?;
    parse_record(&bytes)?;
    let mut temp = tempfile::NamedTempFile::new_in(&records).map_err(err)?;
    temp.write_all(&bytes).map_err(err)?;
    temp.as_file().sync_all().map_err(err)?;
    publish(&staged, &target)?;
    if snapshot(platform, &target, false, &|| Ok(()))? != record.outputs {
        return Err(INVALID.into());
    }
    temp.persist(records.join(project)).map_err(err)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn entry() -> Entry {
        Entry {
            key: "k".into(),
            mode: 0,
            bytes: 1,
            sha256: Some("a".repeat(64)),
        }
    }
    fn info(paths: &[&str]) -> Vec<u8> {
        let mut bytes = vec![1, 0, 0, 0, 255, 1];
        bytes.extend_from_slice(&(paths.len() as u32).to_le_bytes());
        for p in paths {
            bytes.push(0);
            bytes.extend_from_slice(&(p.len() as u32).to_le_bytes());
            bytes.extend_from_slice(p.as_bytes());
            bytes.push(0);
        }
        bytes.extend_from_slice(&[0; 4]);
        bytes
    }
    #[test]
    fn only_local_dependencies_may_change_order() {
        let inputs = Entries::from([("src/a.rs".into(), entry()), ("src/b.rs".into(), entry())]);
        let good = info(&["src/a.rs", "src/b.rs"]);
        let expected = dependencies(&good, &inputs).unwrap();
        assert_eq!(
            dependencies(&info(&["src/b.rs", "src/a.rs"]), &inputs).unwrap(),
            expected
        );
        for n in 0..good.len() {
            assert!(dependencies(&good[..n], &inputs).is_err());
        }
        for bad in [
            info(&["src/other.rs"]),
            info(&["/etc/external"]),
            info(&["src/a.rs", "src/a.rs"]),
            [good, vec![0]].concat(),
        ] {
            assert!(dependencies(&bad, &inputs).is_err());
        }
    }
    #[test]
    fn injected_extra_never_compares_equal() {
        let first = Entries::from([("lib.rmeta".into(), entry())]);
        let mut second = Entries::from([("lib.rmeta".into(), entry())]);
        let deps = std::collections::BTreeMap::new();
        assert!(equivalent(&first, &second, &deps));
        second.insert("note.o".into(), entry());
        assert!(!equivalent(&first, &second, &deps));
        second.remove("note.o");
        second.get_mut("lib.rmeta").unwrap().sha256 = Some("b".repeat(64));
        assert!(!equivalent(&first, &second, &deps));
    }
    #[test]
    fn exclusive_publish_does_not_replace_even_an_empty_directory() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("stage");
        let dest = dir.path().join("target");
        fs::create_dir(&source).unwrap();
        fs::create_dir(&dest).unwrap();
        let id = dest.metadata().unwrap().ino();
        assert!(publish(&source, &dest).is_err());
        assert_eq!(dest.metadata().unwrap().ino(), id);
        assert!(source.exists());
    }
}
