//! Metadata-only traversal shared by the desktop scanner and its baseline.
use sha2::{Digest, Sha256};
use std::{fs, io, path::Path, time::UNIX_EPOCH};

pub fn is_redirect(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    meta.is_symlink()
}

pub fn walk(
    root: &Path,
    mut on_file: impl FnMut(&Path, &fs::Metadata) -> io::Result<()>,
) -> io::Result<u64> {
    let mut directories = vec![root.to_owned()];
    let mut count = 0;
    while let Some(dir) = directories.pop() {
        let meta = fs::symlink_metadata(&dir)?;
        if !meta.is_dir() || is_redirect(&meta) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "scan directory replaced",
            ));
        }
        for entry in fs::read_dir(dir)? {
            let path = entry?.path();
            let meta = fs::symlink_metadata(&path)?;
            if is_redirect(&meta) {
                continue;
            }
            if meta.is_dir() {
                directories.push(path);
            } else if meta.is_file() {
                on_file(&path, &meta)?;
                count += 1;
            }
        }
    }
    Ok(count)
}

pub struct ScanSummary {
    pub count: u64,
    pub bytes: u64,
    pub fingerprint: String,
}

/// A repeatable metadata snapshot, independent of filesystem enumeration order.
pub fn snapshot(root: &Path) -> io::Result<ScanSummary> {
    let mut fingerprint = [0u8; 32];
    let mut bytes = 0;
    let count = walk(root, |path, meta| {
        let mut h = Sha256::new();
        h.update(
            path.strip_prefix(root)
                .unwrap()
                .as_os_str()
                .as_encoded_bytes(),
        );
        h.update(meta.len().to_le_bytes());
        h.update(
            meta.modified()?
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
                .to_le_bytes(),
        );
        for (slot, digest) in fingerprint.iter_mut().zip(h.finalize()) {
            *slot ^= digest
        }
        bytes += meta.len();
        Ok(())
    })?;
    Ok(ScanSummary {
        count,
        bytes,
        fingerprint: format!("{:x}", Sha256::digest(fingerprint)),
    })
}
