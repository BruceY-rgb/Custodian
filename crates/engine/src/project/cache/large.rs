//! Compare large files without mapping untrusted archives or holding them in memory.
use super::*;
use sha2::Sha512;

const MIB: u64 = 1024 * 1024;
pub(in crate::project) const LIMIT: u64 = 256 * MIB;
pub(in crate::project) const LIB_LIMIT: u64 = 512 * MIB;

#[cfg(target_os = "macos")]
fn private_bytes(file: &fs::File, meta: &fs::Metadata) -> PResult<u64> {
    use std::os::fd::AsRawFd;
    let mut attrs = libc::attrlist {
        bitmapcount: libc::ATTR_BIT_MAP_COUNT,
        reserved: 0,
        commonattr: libc::ATTR_CMN_RETURNED_ATTRS,
        volattr: 0,
        dirattr: 0,
        fileattr: 0,
        forkattr: libc::ATTR_CMNEXT_PRIVATESIZE,
    };
    // Darwin packs a u32 length, five u32 returned bitmaps, then a u64.
    // A missing attribute must never be interpreted as fully private data.
    let mut out = [0u32; 8];
    // SAFETY: the descriptor stays open, both writable buffers and lengths
    // match the attrlist ABI; no pointer survives this call.
    let status = unsafe {
        libc::fgetattrlist(
            file.as_raw_fd(),
            std::ptr::addr_of_mut!(attrs).cast(),
            out.as_mut_ptr().cast(),
            std::mem::size_of_val(&out),
            libc::FSOPT_ATTR_CMN_EXTENDED,
        )
    };
    if status != 0 || out[0] != 32 || out[5] != libc::ATTR_CMNEXT_PRIVATESIZE {
        return Err("无法核实独占空间，保留原件".into());
    }
    let private = u64::from(out[6]) | u64::from(out[7]) << 32;
    if private == 0 || private != meta.blocks() * 512 {
        return Err("存在共享数据块或独占空间不明确，保留原件".into());
    }
    Ok(private)
}

#[cfg(not(target_os = "macos"))]
fn private_bytes(_: &fs::File, _: &fs::Metadata) -> PResult<u64> {
    Err(UNKNOWN.into())
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) enum Role {
    Metadata,
    Library,
    Blob,
    Original,
    Store,
    Backing,
    Object,
    Member(String),
}

// Per Engine, bounded, in memory. A hit supplies hashes only. All permissions,
// identity checks, private bytes, process state and git checks remain live.
#[derive(Default)]
pub(crate) struct Memo {
    entries: std::collections::HashMap<(PathBuf, Role), (std::time::Instant, Proof)>,
    pub(in crate::project) reused: u64,
    pub(in crate::project) hashed: u64,
}

#[derive(Clone)]
pub(super) struct Proof {
    pub identity: FileIdentity,
    pub meta: fs::Metadata,
    pub private: u64,
    // SHA-256 of the embedded section, or SHA-512 for npm.
    pub digest: String,
}

// lib.rmeta can survive a truncated object later in the library. Check
// every ar extent with positional reads, without loading member bodies.
fn check_archive(
    file: &fs::File,
    size: u64,
    object: Option<&str>,
    check: &dyn Fn() -> PResult<()>,
) -> PResult<std::ops::Range<usize>> {
    let mut found = None;
    use std::os::unix::fs::FileExt;
    let mut next = 8u64;
    let mut header = [0u8; 60];
    for _ in 0..16384 {
        check()?;
        file.read_exact_at(&mut header, next).map_err(|_| UNKNOWN)?;
        let field = std::str::from_utf8(&header[48..58])
            .map_err(|_| UNKNOWN)?
            .trim_end();
        if header[58..] != *b"`\n" || !field.bytes().all(|b| b.is_ascii_digit()) {
            return Err(UNKNOWN.into());
        }
        let len = field.parse::<u64>().map_err(|_| UNKNOWN)?;
        if let Some(prefix) = object {
            let n = std::str::from_utf8(&header[..16])
                .map_err(|_| UNKNOWN)?
                .trim_end()
                .strip_prefix("#1/")
                .ok_or(UNKNOWN)?
                .parse::<usize>()
                .map_err(|_| UNKNOWN)?;
            if n > 256 || n as u64 >= len {
                return Err(UNKNOWN.into());
            }
            let mut name = [0; 256];
            file.read_exact_at(&mut name[..n], next + 60)
                .map_err(|_| UNKNOWN)?;
            let name = std::str::from_utf8(&name[..n])
                .map_err(|_| UNKNOWN)?
                .trim_end_matches('\0');
            if let Some(salt) = name
                .strip_prefix(prefix)
                .and_then(|t| t.strip_suffix(".rcgu.o"))
            {
                if found.is_some()
                    || salt.len() != 7
                    || !salt
                        .bytes()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
                {
                    return Err(UNKNOWN.into());
                }
                found = Some((next + 60 + n as u64) as usize..(next + 60 + len) as usize);
            }
        }
        // Ten decimal digits plus a bounded library length cannot overflow u64.
        next += 60 + len + len % 2;
        if len == 0 || next > size {
            return Err(UNKNOWN.into());
        }
        if next == size {
            return if object.is_some() {
                found.ok_or_else(|| UNKNOWN.into())
            } else {
                Ok(0..0)
            };
        }
    }
    Err(UNKNOWN.into())
}

pub(super) fn stream(
    memo: &mut Memo,
    platform: &dyn Platform,
    path: &Path,
    base: &fs::Metadata,
    role: Role,
    check: &dyn Fn() -> PResult<()>,
) -> PResult<Proof> {
    let limit = if matches!(role, Role::Library | Role::Member(_)) {
        LIB_LIMIT
    } else {
        LIMIT
    };
    let (key, mut file, meta) = open_checked(platform, path, base, limit, check)?;
    let private = if matches!(
        role,
        Role::Metadata | Role::Blob | Role::Object | Role::Store
    ) {
        private_bytes(&file, &meta)?
    } else {
        0
    };
    let cache_key = (path.to_owned(), role.clone());
    if let Some((at, prior)) = memo.entries.get(&cache_key) {
        let stamp = |m: &fs::Metadata| {
            (
                m.dev(),
                m.ino(),
                m.len(),
                m.ctime(),
                m.ctime_nsec(),
                m.mtime(),
                m.mtime_nsec(),
                m.mode(),
                m.uid(),
                m.gid(),
                m.nlink(),
            )
        };
        if at.elapsed().as_secs() < 120
            && prior.identity.key == key
            && prior.private == private
            && stamp(&prior.meta) == stamp(&meta)
        {
            still_same(platform, path, &key, &meta, meta.len())?;
            check()?;
            memo.reused += meta.len();
            return Ok(prior.clone());
        }
    }
    let mut range = match &role {
        Role::Library => check_archive(&file, meta.len(), None, check)?,
        Role::Member(prefix) => check_archive(&file, meta.len(), Some(prefix), check)?,
        _ => 0..0,
    };
    let mut sha = Sha256::new();
    let mut archive = Sha256::new();
    let mut integrity = Sha512::new();

    let mut buf = vec![0u8; 256 * 1024];
    let size = meta.len() as usize;
    let mut at = 0;
    while at < size {
        check()?;
        let end = size.min(at + buf.len());
        let part = &mut buf[..end - at];
        file.read_exact(part).map_err(err)?;
        sha.update(&*part);
        match role {
            Role::Library | Role::Member(_) => {
                if at == 0 {
                    let metadata = automatic::rust_metadata_range(part, size).ok_or(UNKNOWN)?;
                    if role == Role::Library {
                        range = metadata
                    } else if range.start < metadata.end || part.get(..8) != Some(b"!<arch>\n") {
                        return Err(UNKNOWN.into());
                    }
                }
                let start = range.start.max(at);
                let stop = range.end.min(end);
                if start < stop {
                    archive.update(&part[start - at..stop - at]);
                }
            }
            Role::Blob | Role::Original => {
                if at == 0 && !part.starts_with(&[0x1f, 0x8b, 8]) {
                    return Err(UNKNOWN.into());
                }
                integrity.update(&*part);
            }
            Role::Store | Role::Backing => integrity.update(&*part),
            Role::Object => {
                if at == 0
                    && (!part.starts_with(&[0xcf, 0xfa, 0xed, 0xfe])
                        || part.get(12..16) != Some(&[1, 0, 0, 0]))
                {
                    return Err(UNKNOWN.into());
                }
            }
            Role::Metadata => (),
        }
        at = end;
    }
    still_same(platform, path, &key, &meta, at as u64)?;
    let digest = match role {
        Role::Library | Role::Member(_) => format!("{:x}", archive.finalize()),
        Role::Store | Role::Backing | Role::Blob | Role::Original => {
            format!("{:x}", integrity.finalize())
        }
        Role::Metadata | Role::Object => String::new(),
    };
    let proof = Proof {
        identity: FileIdentity {
            key,
            bytes: meta.len(),
            sha256: format!("{:x}", sha.finalize()),
        },
        meta,
        private,
        digest,
    };
    memo.hashed += proof.identity.bytes;
    if memo.entries.len() >= 128 {
        memo.entries.clear();
    }
    memo.entries
        .insert(cache_key, (std::time::Instant::now(), proof.clone()));
    Ok(proof)
}

fn tarballs(
    platform: &dyn Platform,
    root: &Path,
    base: &fs::Metadata,
    check: &dyn Fn() -> PResult<()>,
) -> PResult<(FileIdentity, FileIdentity, Vec<automatic::Tarball>)> {
    if std::env::home_dir().is_none_or(|home| home == root) {
        return Err(UNKNOWN.into());
    }
    let (manifest, package, _) = read(platform, &root.join("package.json"), base, MIB, check)?;
    let (lock, bytes, _) = read(
        platform,
        &root.join("package-lock.json"),
        base,
        8 * MIB,
        check,
    )?;
    let entries = automatic::locked_tarballs(&package, &bytes).ok_or(UNKNOWN)?;
    Ok((manifest, lock, entries))
}

// No recursive search and no configured cache paths. Check each directory
// before looking at its child, including for the index sidecar.
pub(in crate::project) fn confined(
    root: &Path,
    relative: &str,
    base: &fs::Metadata,
) -> PResult<PathBuf> {
    let mut path = root.to_owned();
    for part in Path::new(relative).parent().ok_or(UNKNOWN)? {
        path.push(part);
        let m = path.symlink_metadata().map_err(|_| UNKNOWN)?;
        if !m.is_dir()
            || m.dev() != base.dev()
            || m.uid() != base.uid()
            || !matches!(path.join(".git").symlink_metadata(),Err(e) if e.kind()==std::io::ErrorKind::NotFound)
        {
            return Err(UNKNOWN.into());
        }
    }
    Ok(root.join(relative))
}

pub(in crate::project) fn discover(
    platform: &dyn Platform,
    root: &Path,
    base: &fs::Metadata,
    check: &dyn Fn() -> PResult<()>,
    scan: &mut shared::Scan,
    usage: &folder::Usage,
) -> PResult<Vec<PathBuf>> {
    scan.local.clear();
    let dirs: Vec<_> = automatic::NPM_ROOTS
        .into_iter()
        .filter(|s| root.join(s).symlink_metadata().is_ok_and(|m| m.is_dir()))
        .collect();
    let global = shared::default_home(root, base)
        .is_ok_and(|h| h.join(".npm").symlink_metadata().is_ok_and(|m| m.is_dir()));
    if (dirs.is_empty() && !global)
        || !root
            .join("package-lock.json")
            .symlink_metadata()
            .is_ok_and(|m| m.is_file())
    {
        return Ok(vec![]);
    }
    let (manifest, lock, entries) = tarballs(platform, root, base, check)?;
    let mut seen = HashSet::new();
    for entry in entries {
        check()?;
        if !seen.insert(entry.digest.clone()) {
            continue;
        }
        let min = match entry.source {
            automatic::Origin::File(_) => MIB,
            automatic::Origin::Registry(_) => {
                if !global || !scan.observe(platform, root, base, &entry, usage, check)? {
                    continue;
                }
                shared::MIN
            }
        };
        for dir in &dirs {
            let Ok(path) = confined(root, &entry.content(dir), base) else {
                continue;
            };
            if path
                .symlink_metadata()
                .is_ok_and(|m| m.is_file() && (min..=LIMIT).contains(&m.len()))
            {
                scan.local
                    .insert(path, (manifest.clone(), lock.clone(), entry.clone()));
            }
        }
    }
    Ok(scan.local.keys().cloned().collect())
}

pub(super) fn npm_evidence(
    platform: &dyn Platform,
    root: &Path,
    relative: &str,
    base: &fs::Metadata,
    identity: &FileIdentity,
    hash: &str,
    usage: &folder::Usage,
    check: &dyn Fn() -> PResult<()>,
    scan: Option<&mut shared::Scan>,
) -> PResult<(Evidence, bool)> {
    let dir = relative.split('/').next().ok_or(UNKNOWN)?;
    let mut fresh = shared::Scan::default();
    fresh.ceiling = LIMIT;
    let (manifest, lock, entry, cache) = if let Some(scan) = scan {
        let (m, l, e) = scan.local.remove(&root.join(relative)).ok_or(UNKNOWN)?;
        (m, l, e, scan)
    } else {
        let (m, l, entries) = tarballs(platform, root, base, check)?;
        let e = entries
            .into_iter()
            .find(|e| e.content(dir) == relative && e.digest == hash)
            .ok_or(UNKNOWN)?;
        (m, l, e, &mut fresh)
    };
    if entry.digest != hash || entry.content(dir) != relative {
        return Err(UNKNOWN.into());
    }
    let index = shared::record(
        platform,
        root,
        dir,
        base,
        &entry,
        identity.bytes,
        usage,
        check,
    )?;
    let mut sources = vec![lock, index];
    let registry = matches!(entry.source, automatic::Origin::Registry(_));
    let original = match &entry.source {
        automatic::Origin::Registry(_) => {
            let (record, blob) = cache.verify(platform, root, base, &entry, usage, check)?;
            sources.push(record);
            blob
        }
        automatic::Origin::File(file) => {
            let source = root.join(file);
            if identity.bytes < MIB
                || usage.inside(&source)
                || source.symlink_metadata().map_err(|_| UNKNOWN)?.len() != identity.bytes
            {
                return Err(UNKNOWN.into());
            }
            let original = stream(
                &mut cache.memo,
                platform,
                &source,
                base,
                Role::Original,
                check,
            )?;
            if original.digest != hash {
                return Err(UNKNOWN.into());
            }
            original.identity
        }
    };
    if original.key == identity.key
        || original.sha256 != identity.sha256
        || original.bytes != identity.bytes
    {
        return Err("离线副本缺失或不一致，保留依赖缓存".into());
    }
    sources.push(original);
    Ok(((manifest, sources), registry))
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn cancellation_between_chunks_never_returns_partial_evidence() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let path = root.join("original.tgz");
    let mut bytes = vec![0; MIB as usize];
    bytes[..3].copy_from_slice(&[0x1f, 0x8b, 8]);
    fs::write(&path, &bytes).unwrap();
    let platform = crate::tests::TestPlatform::default();
    let owner = root.metadata().unwrap();
    let calls = std::cell::Cell::new(0);
    let result = stream(
        &mut Memo::default(),
        &platform,
        &path,
        &owner,
        Role::Original,
        &|| {
            calls.set(calls.get() + 1);
            // Open and read the first chunk, then cancel before the second.
            if calls.get() >= 3 {
                return Err("cancelled".into());
            }
            Ok(())
        },
    );
    assert!(matches!(result, Err(s) if s == "cancelled"));
    assert_eq!(calls.get(), 3);
    assert_eq!(fs::read(&path).unwrap(), bytes);
    let full = stream(
        &mut Memo::default(),
        &platform,
        &path,
        &owner,
        Role::Original,
        &|| Ok(()),
    )
    .unwrap();
    assert_eq!(full.digest, format!("{:x}", Sha512::digest(bytes)));
}
