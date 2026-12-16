//! Only a named Rust object also stored verbatim in the corresponding Darwin library.
use super::*;

const MIN: u64 = 256 * 1024;
fn entries(
    dir: &Path,
    base: &fs::Metadata,
    max: usize,
    check: &dyn Fn() -> PResult<()>,
) -> PResult<Vec<PathBuf>> {
    let m = dir.symlink_metadata().map_err(err)?;
    if !m.is_dir()
        || m.dev() != base.dev()
        || m.uid() != base.uid()
        || !matches!(dir.join(".git").symlink_metadata(),Err(e) if e.kind()==std::io::ErrorKind::NotFound)
    {
        return Err(UNKNOWN.into());
    }
    let mut out = vec![];
    for p in fs::read_dir(dir).map_err(err)? {
        check()?;
        if out.len() >= max {
            return Err(UNKNOWN.into());
        }
        out.push(p.map_err(err)?.path());
    }
    Ok(out)
}

pub(in crate::project) fn discover(
    root: &Path,
    base: &fs::Metadata,
    check: &dyn Fn() -> PResult<()>,
) -> PResult<Vec<PathBuf>> {
    let top = large::confined(root, "target/debug/incremental/sample", base)?
        .parent()
        .ok_or(UNKNOWN)?
        .to_owned();
    let mut list = vec![];
    let mut left = 4096usize;
    for krate in entries(&top, base, 64, check)? {
        for session in entries(&krate, base, 16, check)? {
            if session.extension().is_some_and(|v| v == "lock") {
                continue;
            }
            if session
                .file_name()
                .is_some_and(|v| v.to_string_lossy().ends_with("-working"))
            {
                return Err(UNKNOWN.into());
            }
            for obj in entries(&session, base, left, check)? {
                left -= 1;
                if obj
                    .strip_prefix(root)
                    .ok()
                    .and_then(Path::to_str)
                    .and_then(automatic::incremental)
                    .is_some()
                    && obj.symlink_metadata().is_ok_and(|m| {
                        m.is_file() && m.nlink() == 1 && (MIN..=large::LIMIT).contains(&m.len())
                    })
                {
                    list.push(obj)
                }
            }
        }
    }
    Ok(list)
}

pub(in crate::project) fn library(
    root: &Path,
    relative: &str,
    base: &fs::Metadata,
    check: &dyn Fn() -> PResult<()>,
) -> PResult<PathBuf> {
    let name = automatic::incremental(relative).ok_or(UNKNOWN)?;
    let dir = large::confined(root, "target/debug/deps/sample", base)?
        .parent()
        .ok_or(UNKNOWN)?
        .to_owned();
    let prefix = format!("lib{name}-");
    let mut libs = entries(&dir, base, 4096, check)?.into_iter().filter(|p| {
        p.file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.strip_prefix(&prefix))
            .and_then(|s| s.strip_suffix(".rlib"))
            .is_some_and(|s| s.len() == 16 && s.bytes().all(|c| c.is_ascii_hexdigit()))
    });
    let path = libs.next().ok_or(UNKNOWN)?;
    if libs.next().is_some() {
        return Err(UNKNOWN.into());
    }
    Ok(path)
}

pub(super) fn evidence(
    platform: &dyn Platform,
    root: &Path,
    relative: &str,
    base: &fs::Metadata,
    identity: &FileIdentity,
    usage: &folder::Usage,
    check: &dyn Fn() -> PResult<()>,
    memo: &mut large::Memo,
) -> PResult<Evidence> {
    let path = root.join(relative);
    let lib = library(root, relative, base, check)?;
    let session = path.parent().ok_or(UNKNOWN)?;
    let krate = session.parent().ok_or(UNKNOWN)?;
    let (id, _) = session
        .file_name()
        .and_then(|s| s.to_str())
        .and_then(|s| s.rsplit_once('-'))
        .ok_or(UNKNOWN)?;
    let lock = krate.join(format!("{id}.lock"));
    let m = lock.symlink_metadata().map_err(err)?;
    if identity.bytes < MIN
        || !m.is_file()
        || m.len() != 0
        || m.nlink() != 1
        || m.uid() != base.uid()
        || m.dev() != base.dev()
        || usage.inside(&lib)
        || usage.inside(krate)
        || entries(krate, base, 16, check)?
            .iter()
            .any(|p| p != session && p != &lock)
    {
        return Err("增量编译会话正在使用或存在多份记录，保留对象".into());
    }
    let (work, bytes, _) = read(
        platform,
        &session.join("work-products.bin"),
        base,
        4 * 1024 * 1024,
        check,
    )?;
    let object = path.file_stem().and_then(|s| s.to_str()).ok_or(UNKNOWN)?;
    let marker = format!("\x1b{object}.o");
    if !bytes.starts_with(b"RSIC")
        || !bytes.ends_with(b"rust-end-file")
        || !bytes
            .windows(marker.len() + 1)
            .any(|w| w.starts_with(marker.as_bytes()) && w.last() == Some(&0xc1))
    {
        return Err(UNKNOWN.into());
    }
    let tag = lib
        .file_stem()
        .and_then(|s| s.to_str())
        .and_then(|s| s.strip_prefix("lib"))
        .ok_or(UNKNOWN)?;
    let role = large::Role::Member(format!("{tag}.{object}."));
    let (manifest, mut sources) = cargo_evidence(
        platform,
        root,
        &lib.with_extension("rmeta"),
        base,
        identity,
        check,
        memo,
        role,
    )?;
    sources.push(work);
    Ok((manifest, sources))
}
