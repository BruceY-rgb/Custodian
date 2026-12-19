//! Foundation Trash and descriptor-relative, no-clobber file operations for fixtures and project artifacts.
use custodian_engine::{FileIdentity, PResult, Platform, PurgeResult, RecycleResult};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    ffi::{CStr, CString, OsStr, OsString},
    fs::{File, OpenOptions},
    io,
    os::unix::{
        ffi::{OsStrExt, OsStringExt},
        fs::{MetadataExt, OpenOptionsExt},
        io::{AsRawFd, FromRawFd},
    },
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

extern "C" {
    fn custodian_mac_trash(
        path: *const libc::c_char,
        fd: libc::c_int,
        directory: libc::c_int,
        result: *mut libc::c_char,
        capacity: usize,
        error: *mut libc::c_char,
        error_capacity: usize,
    ) -> libc::c_int;
    fn custodian_mac_reveal(path: *const libc::c_char) -> libc::c_int;
}
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}
fn c(name: &OsStr) -> PResult<CString> {
    CString::new(name.as_bytes()).map_err(err)
}
fn checked(rc: i32) -> PResult<i32> {
    if rc < 0 {
        Err(err(io::Error::last_os_error()))
    } else {
        Ok(rc)
    }
}
fn directory(path: &Path) -> PResult<File> {
    // Search-only directory descriptor. Locating an exact receipt never needs permission
    // to list other users' discarded documents.
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_SEARCH)
        .open(path)
        .map_err(err)
}
fn open_at(dir: &File, name: &CStr, flags: i32) -> PResult<File> {
    let fd = checked(unsafe {
        libc::openat(
            dir.as_raw_fd(),
            name.as_ptr(),
            flags | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    })?;
    Ok(unsafe { File::from_raw_fd(fd) })
}
fn key(file: &File) -> PResult<String> {
    let m = file.metadata().map_err(err)?;
    Ok(format!("{}:{}", m.dev(), m.ino()))
}
fn selected(root: &Path, path: &Path) -> PResult<(File, CString)> {
    let relative = path.strip_prefix(root).map_err(err)?;
    if !matches!(relative.to_str(), Some("A/cache.bin" | "B/cache.bin"))
        || root.canonicalize().map_err(err)? != root
    {
        return Err("只能操作当前隔离根的独占缓存".into());
    }
    let source = relative.parent().ok_or("缺少来源")?;
    let parent = open_at(
        &directory(root)?,
        &c(source.as_os_str())?,
        libc::O_DIRECTORY | libc::O_RDONLY,
    )?;
    Ok((parent, c(OsStr::new("cache.bin"))?))
}
fn verify(dir: &File, name: &CStr, expected: &FileIdentity) -> PResult<File> {
    verify_file(
        open_at(dir, name, libc::O_RDONLY | libc::O_NONBLOCK)?,
        expected,
    )
}
fn verify_file(mut file: File, expected: &FileIdentity) -> PResult<File> {
    let meta = file.metadata().map_err(err)?;
    if !meta.is_file()
        || meta.nlink() != 1
        || key(&file)? != expected.key
        || meta.len() != expected.bytes
    {
        return Err("卷、文件编号、链接数或长度已变化".into());
    }
    let mut hash = Sha256::new();
    io::copy(&mut file, &mut hash).map_err(err)?;
    if format!("{:x}", hash.finalize()) != expected.sha256 {
        return Err("内容哈希已变化".into());
    }
    Ok(file)
}
fn available(dir: &File) -> PResult<u64> {
    let mut fs = std::mem::MaybeUninit::<libc::statfs>::uninit();
    checked(unsafe { libc::fstatfs(dir.as_raw_fd(), fs.as_mut_ptr()) })?;
    let fs = unsafe { fs.assume_init() };
    fs.f_bavail
        .checked_mul(fs.f_bsize as u64)
        .ok_or("卷读数溢出".into())
}
fn move_exclusive(from: &File, name: &CStr, to: &File, new: &CStr) -> PResult<()> {
    checked(unsafe {
        libc::renameatx_np(
            from.as_raw_fd(),
            name.as_ptr(),
            to.as_raw_fd(),
            new.as_ptr(),
            libc::RENAME_EXCL,
        )
    })?;
    Ok(())
}

pub(super) fn recycle(
    platform: &dyn Platform,
    root: &Path,
    path: &Path,
    expected: &FileIdentity,
) -> PResult<RecycleResult> {
    let (parent, name) = selected(root, path)?;
    recycle_selected(platform, root, path, expected, parent, name)
}

fn artifact(root: &Path, path: &Path) -> PResult<(File, CString)> {
    if root.parent().is_none() || root.canonicalize().map_err(err)? != root {
        return Err("项目目录已变化".into());
    }
    let relative = path.strip_prefix(root).map_err(err)?;
    let parent = relative.parent().ok_or("缺少项目目录")?;
    let filename = relative.file_name().ok_or("缺少文件名")?;
    if !(parent == Path::new("release") && relative.extension() == Some(OsStr::new("dmg")))
        && !relative.to_str().is_some_and(custodian_engine::automatic::cache_path)
        && !relative.to_str().is_some_and(|s| custodian_engine::tool_cache_path(root, s))
    {
        return Err("文件超出限定目录".into());
    }
    let mut dir = directory(root)?;
    for part in parent.iter() {
        dir = open_at(&dir, &c(part)?, libc::O_DIRECTORY | libc::O_RDONLY)?;
    }
    Ok((dir, c(filename)?))
}

pub(super) fn recycle_release(
    platform: &dyn Platform,
    root: &Path,
    path: &Path,
    expected: &FileIdentity,
    root_key: &str,
    parent_key: &str,
) -> PResult<RecycleResult> {
    let (parent, name) = artifact(root, path)?;
    if platform.directory_key(root)? != root_key || key(&parent)? != parent_key {
        return Err("项目或输出目录已变化".into());
    }
    recycle_selected(platform, root, path, expected, parent, name)
}

fn recycle_selected(
    platform: &dyn Platform,
    root: &Path,
    path: &Path,
    expected: &FileIdentity,
    parent: File,
    name: CString,
) -> PResult<RecycleResult> {
    let file = verify(&parent, &name, expected)?;
    let root_key = platform.directory_key(root)?;
    let parent_key = key(&parent)?;
    trash(platform, path, &parent, &file, false, root_key, parent_key)
}

fn trash(
    platform: &dyn Platform,
    path: &Path,
    parent: &File,
    file: &File,
    folder: bool,
    root_key: String,
    parent_key: String,
) -> PResult<RecycleResult> {
    let before_bytes = available(parent)?;
    let before_ms = now();
    let mut location = [0i8; libc::PATH_MAX as usize];
    let mut error = [0i8; 2048];
    let result = unsafe {
        custodian_mac_trash(
            c(path.as_os_str())?.as_ptr(),
            file.as_raw_fd(),
            folder.into(),
            location.as_mut_ptr(),
            location.len(),
            error.as_mut_ptr(),
            error.len(),
        )
    };
    if result != 0 {
        return Err(unsafe { CStr::from_ptr(error.as_ptr()) }
            .to_string_lossy()
            .into_owned());
    }
    let location = PathBuf::from(OsString::from_vec(
        unsafe { CStr::from_ptr(location.as_ptr()) }
            .to_bytes()
            .to_vec(),
    ));
    let trash_dir = location.parent().ok_or("系统废纸篓未返回父路径")?;
    let token = json!({"location":location,"trashDirectoryKey":platform.directory_key(trash_dir)?,
        "rootKey":root_key,"parentKey":parent_key,"sourcePath":path,"platform":"macos"})
    .to_string();
    Ok(RecycleResult {
        token,
        before_bytes,
        before_ms,
        after_bytes: available(parent)?,
        after_ms: now(),
    })
}

/// Only known output folders, managed worktrees marked extension versions and known graphics stores.
fn folder_entry(root: &Path, path: &Path) -> PResult<(File, CString)> {
    if root.parent().is_none() || root.canonicalize().map_err(err)? != root {
        return Err("项目目录已变化".into());
    }
    let relative = path.strip_prefix(root).map_err(err)?;
    let name = relative.file_name().ok_or("缺少文件夹名")?;
    let agent = path.ancestors().skip(1).take(2).any(|p| {
        p.file_name() == Some(OsStr::new("worktrees"))
            && p.parent()
                .and_then(Path::file_name)
                .is_some_and(|n| n == ".claude" || n == ".codex")
    });
    let build = matches!(name.to_str(), Some("target" | ".next"));
    let tool = relative.to_str().is_some_and(|s| custodian_engine::obsolete_extension_path(root,s)
        || custodian_engine::graphics_cache_path(root,s));
    if !tool && !build && !(agent && relative.components().count() == 1) {
        return Err("文件夹超出限定范围".into());
    }
    let mut dir = directory(root)?;
    for part in relative.parent().ok_or("缺少项目目录")?.iter() {
        dir = open_at(&dir, &c(part)?, libc::O_DIRECTORY | libc::O_RDONLY)?;
    }
    Ok((dir, c(name)?))
}

pub(super) fn recycle_folder(
    platform: &dyn Platform,
    root: &Path,
    path: &Path,
    expected: &str,
    root_key: &str,
    parent_key: &str,
) -> PResult<RecycleResult> {
    let (parent, name) = folder_entry(root, path)?;
    let relative=path.strip_prefix(root).map_err(err)?.to_str().ok_or("目录路径无效")?;
    if custodian_engine::obsolete_extension_path(root,relative) {
        custodian_engine::verify_obsolete_marker(platform, root, relative)?;
    }
    let folder = open_at(&parent, &name, libc::O_DIRECTORY | libc::O_RDONLY)?;
    if platform.directory_key(root)? != root_key
        || key(&parent)? != parent_key
        || key(&folder)? != expected
    {
        return Err("文件夹或所在目录已变化".into());
    }
    trash(
        platform,
        path,
        &parent,
        &folder,
        true,
        root_key.into(),
        parent_key.into(),
    )
}

pub(super) fn restore_folder(
    platform: &dyn Platform,
    root: &Path,
    path: &Path,
    expected: &str,
    token: &str,
) -> PResult<()> {
    let (parent, name) = folder_entry(root, path)?;
    let token: Value = serde_json::from_str(token).map_err(err)?;
    let location = PathBuf::from(token["location"].as_str().ok_or("缺少废纸篓位置")?);
    if token["platform"] != "macos"
        || token["rootKey"] != platform.directory_key(root)?
        || token["parentKey"] != key(&parent)?
        || token["sourcePath"] != json!(path)
        || token["trashDirectoryKey"]
            != platform.directory_key(location.parent().ok_or("缺少废纸篓目录")?)?
    {
        return Err("恢复目的地与回执不符".into());
    }
    if platform.directory_key(&location)? != expected {
        return Err("废纸篓中的文件夹已变化".into());
    }
    checked(unsafe {
        libc::renameatx_np(
            libc::AT_FDCWD,
            c(location.as_os_str())?.as_ptr(),
            parent.as_raw_fd(),
            name.as_ptr(),
            libc::RENAME_EXCL,
        )
    })?;
    if key(&open_at(&parent, &name, libc::O_DIRECTORY | libc::O_RDONLY)?)? != expected {
        return Err("恢复后的文件夹身份不符，请手动核对".into());
    }
    Ok(())
}

/// Metadata only: macOS may deny listing the Trash but still answers for one path.
pub(super) fn entry_present(path: &Path, expected: &str) -> PResult<bool> {
    match path.symlink_metadata() {
        Ok(m) => Ok(format!("{}:{}", m.dev(), m.ino()) == expected),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(err(e)),
    }
}

/// APFS clones share blocks. Only the private part is freed with this file.
pub(super) fn exclusive_bytes(path: &Path) -> Option<u64> {
    #[repr(C)]
    struct Request {
        count: u16,
        reserved: u16,
        groups: [u32; 5],
    }
    const PRIVATE_SIZE: u32 = 0x8; // ATTR_CMNEXT_PRIVATESIZE
    const NO_FOLLOW: u64 = 0x1; // FSOPT_NOFOLLOW
    const EXTENDED: u64 = 0x20; // FSOPT_ATTR_CMN_EXTENDED
    let mut request = Request {
        count: 5,
        reserved: 0,
        groups: [0, 0, 0, 0, PRIVATE_SIZE],
    };
    let mut reply = [0u8; 16];
    let name = c(path.as_os_str()).ok()?;
    let rc = unsafe {
        libc::getattrlist(
            name.as_ptr(),
            (&mut request as *mut Request).cast(),
            reply.as_mut_ptr().cast(),
            reply.len(),
            (NO_FOLLOW | EXTENDED) as _,
        )
    };
    if rc != 0 || u32::from_ne_bytes(reply[..4].try_into().ok()?) < 12 {
        return None;
    }
    u64::try_from(i64::from_ne_bytes(reply[4..12].try_into().ok()?)).ok()
}

struct Entry {
    _verified: File,
    location: PathBuf,
    token: Value,
}
fn entry(
    platform: &dyn Platform,
    root: &Path,
    expected: &FileIdentity,
    token: &str,
) -> PResult<Entry> {
    let token: Value = serde_json::from_str(token).map_err(err)?;
    if token["platform"] != "macos" || token["rootKey"] != platform.directory_key(root)? {
        return Err("废纸篓回执与隔离根不符".into());
    }
    let location = PathBuf::from(token["location"].as_str().ok_or("缺少废纸篓位置")?);
    if token["trashDirectoryKey"]
        != platform.directory_key(location.parent().ok_or("缺少废纸篓目录")?)?
    {
        return Err("废纸篓目录身份已变化".into());
    }
    // Open only the specific returned Trash URL; reading or enumerating Trash itself
    // requests a broader macOS privacy permission than this operation requires.
    let verified = verify_file(
        OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(&location)
            .map_err(err)?,
        expected,
    )?;
    Ok(Entry {
        _verified: verified,
        location,
        token,
    })
}
pub(super) fn restore(
    platform: &dyn Platform,
    root: &Path,
    path: &Path,
    expected: &FileIdentity,
    token: &str,
) -> PResult<()> {
    let (parent, name) = selected(root, path)?;
    restore_selected(platform, root, path, expected, token, parent, name)
}
pub(super) fn restore_release(
    platform: &dyn Platform,
    root: &Path,
    path: &Path,
    expected: &FileIdentity,
    token: &str,
) -> PResult<()> {
    let (parent, name) = artifact(root, path)?;
    restore_selected(platform, root, path, expected, token, parent, name)
}
fn restore_selected(
    platform: &dyn Platform,
    root: &Path,
    path: &Path,
    expected: &FileIdentity,
    token: &str,
    parent: File,
    name: CString,
) -> PResult<()> {
    let entry = entry(platform, root, expected, token)?;
    if entry.token["parentKey"] != key(&parent)? || entry.token["sourcePath"] != json!(path) {
        return Err("恢复目的地与回执不符".into());
    }
    let src = c(entry.location.as_os_str())?;
    checked(unsafe {
        libc::renameatx_np(
            libc::AT_FDCWD,
            src.as_ptr(),
            parent.as_raw_fd(),
            name.as_ptr(),
            libc::RENAME_EXCL,
        )
    })?;
    verify(&parent, &name, expected)?;
    Ok(())
}
pub(super) fn locate(
    platform: &dyn Platform,
    root: &Path,
    expected: &FileIdentity,
    token: &str,
) -> PResult<()> {
    let entry = entry(platform, root, expected, token)?;
    checked(unsafe { custodian_mac_reveal(c(entry.location.as_os_str())?.as_ptr()) })?;
    Ok(())
}
pub(super) fn purge(
    _platform: &dyn Platform,
    root: &Path,
    path: &Path,
    expected: &FileIdentity,
) -> PResult<PurgeResult> {
    let (parent, name) = selected(root, path)?;
    let _guard = verify(&parent, &name, expected)?;
    let before_bytes = available(&parent)?;
    let before_ms = now();
    // Darwin has no unlink-by-handle. Claim one entry atomically in a private
    // staging directory, then recheck that entry before unlinking. Never take over
    // a leftover directory from an interrupted attempt.
    let stage_name = c".custodian-purge-pending";
    let leaf = c"selected";
    checked(unsafe { libc::mkdirat(parent.as_raw_fd(), stage_name.as_ptr(), 0o700) })?;
    let stage = open_at(&parent, stage_name, libc::O_RDONLY | libc::O_DIRECTORY)?;
    let removal = (|| -> PResult<()> {
        move_exclusive(&parent, &name, &stage, leaf)?;
        let delete = (|| -> PResult<()> {
            let _verified = verify(&stage, leaf, expected)?;
            checked(unsafe { libc::unlinkat(stage.as_raw_fd(), leaf.as_ptr(), 0) })?;
            Ok(())
        })();
        if let Err(reason) = delete {
            move_exclusive(&stage, leaf, &parent, &name).map_err(|e| {
                format!(
                    "{reason}。现场保留于 .custodian-purge-pending/selected，返回原路径失败：{e}"
                )
            })?;
            return Err(reason);
        }
        Ok(())
    })();
    let cleanup = checked(unsafe {
        libc::unlinkat(parent.as_raw_fd(), stage_name.as_ptr(), libc::AT_REMOVEDIR)
    });
    removal?;
    cleanup?;
    drop(_guard);
    Ok(PurgeResult {
        before_bytes,
        before_ms,
        after_bytes: available(&parent)?,
        after_ms: now(),
    })
}
