//! A single-item Shell operation in an STA. Its callback supplies the exact
//! recycled Shell item. Manual purge operates separately on a verified file handle.
use custodian_engine::{FileIdentity, PResult, PurgeResult, RecycleResult};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    ffi::OsString,
    fs::{File, OpenOptions},
    io::{self, Read},
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Path, PathBuf},
    ptr::null_mut,
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};
use windows::{
    core::{implement, Error, Ref, Result as WinResult, HRESULT, HSTRING, PCWSTR},
    Win32::{
        Foundation::{E_ABORT, E_FAIL},
        System::Com::{
            CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
            COINIT_APARTMENTTHREADED,
        },
        UI::Shell::*,
    },
};
use windows_sys::Win32::Storage::FileSystem::{
    GetDiskFreeSpaceExW, GetFileInformationByHandle, GetFinalPathNameByHandleW,
    GetVolumeInformationByHandleW, BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY,
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_NAME_NORMALIZED, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, VOLUME_NAME_DOS,
};

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn sys_err() -> String {
    err(io::Error::last_os_error())
}
fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}
fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

fn handle_info(file: &File) -> PResult<BY_HANDLE_FILE_INFORMATION> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(sys_err());
    }
    Ok(info)
}
fn key(info: &BY_HANDLE_FILE_INFORMATION) -> String {
    format!(
        "{:08x}:{:08x}{:08x}",
        info.dwVolumeSerialNumber, info.nFileIndexHigh, info.nFileIndexLow
    )
}
fn inspect_handle(file: &File) -> PResult<String> {
    let info = handle_info(file)?;
    if info.dwFileAttributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT) != 0
        || info.nNumberOfLinks != 1
    {
        return Err("文件是重解析点、目录或存在其他硬链接".into());
    }
    Ok(key(&info))
}
fn directory_handle(path: &Path) -> PResult<File> {
    let file = OpenOptions::new()
        .access_mode(0)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .map_err(err)?;
    let meta = file.metadata().map_err(err)?;
    if !meta.is_dir() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err("隔离目录包含重解析点或类型已变化".into());
    }
    Ok(file)
}
pub(super) fn directory_key(path: &Path) -> PResult<String> {
    Ok(key(&handle_info(&directory_handle(path)?)?))
}
fn open_checked(path: &Path) -> PResult<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
        .open(path)
        .map_err(err)
}
pub(super) fn file_key(path: &Path) -> PResult<String> {
    inspect_handle(&open_checked(path)?)
}

fn require_ntfs(file: &File) -> PResult<()> {
    let mut name = [0u16; 32];
    let ok = unsafe {
        GetVolumeInformationByHandleW(
            file.as_raw_handle(),
            null_mut(),
            0,
            null_mut(),
            null_mut(),
            null_mut(),
            name.as_mut_ptr(),
            name.len() as u32,
        )
    };
    if ok == 0 {
        return Err(sys_err());
    }
    let units = &name[..name.iter().position(|c| *c == 0).unwrap_or(name.len())];
    if !String::from_utf16_lossy(units).eq_ignore_ascii_case("NTFS") {
        return Err("M1 的系统文件操作需要本地 NTFS 测试卷".into());
    }
    Ok(())
}

fn verified_handle(path: &Path, expected: &FileIdentity) -> PResult<File> {
    verify_open_file(open_checked(path)?, expected)
}
fn verify_open_file(mut file: File, expected: &FileIdentity) -> PResult<File> {
    require_ntfs(&file)?;
    if inspect_handle(&file)? != expected.key
        || file.metadata().map_err(err)?.len() != expected.bytes
    {
        return Err("卷、文件编号或长度与预览不符".into());
    }
    let mut hash = Sha256::new();
    let mut buf = [0; 16384];
    loop {
        let size = file.read(&mut buf).map_err(err)?;
        if size == 0 {
            break;
        }
        hash.update(&buf[..size]);
    }
    if format!("{:x}", hash.finalize()) != expected.sha256 {
        return Err("SHA-256 与预览不符".into());
    }
    Ok(file)
}

pub(super) fn purge(root: &Path, path: &Path, expected: &FileIdentity) -> PResult<PurgeResult> {
    use windows_sys::Win32::{
        Foundation::GENERIC_READ,
        Storage::FileSystem::{
            FileDispositionInfo, SetFileInformationByHandle, DELETE, FILE_DISPOSITION_INFO,
        },
    };
    let _guards = scope_guards(root, path)?;
    let file = OpenOptions::new()
        .access_mode(GENERIC_READ | DELETE)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .map_err(err)?;
    let target = verify_open_file(file, expected)?;
    let before_bytes = volume_free(root)?;
    let before_ms = now_ms();
    let disposition = FILE_DISPOSITION_INFO { DeleteFile: true };
    let ok = unsafe {
        SetFileInformationByHandle(
            target.as_raw_handle(),
            FileDispositionInfo,
            (&disposition as *const FILE_DISPOSITION_INFO).cast(),
            std::mem::size_of_val(&disposition) as u32,
        )
    };
    if ok == 0 {
        return Err(sys_err());
    }
    drop(target);
    Ok(PurgeResult {
        before_bytes,
        before_ms,
        after_bytes: volume_free(root)?,
        after_ms: now_ms(),
    })
}

/// Anchor every ancestor against rename/replacement while the Shell resolves its path.
fn scope_guards(root: &Path, path: &Path) -> PResult<Vec<File>> {
    let relative = path.strip_prefix(root).map_err(err)?;
    if relative != Path::new("A/cache.bin") && relative != Path::new("B/cache.bin") {
        return Err("只能处置本轮隔离样例的独占缓存".into());
    }
    if !root.is_absolute() {
        return Err("需要隔离目录绝对路径".into());
    }
    let mut guards = Vec::new();
    for ancestor in path
        .parent()
        .ok_or("缺少父目录")?
        .ancestors()
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
    {
        // The engine supplies an absolute canonical root. The volume root itself cannot be moved.
        if ancestor.parent().is_none() {
            continue;
        }
        guards.push(directory_handle(ancestor)?);
    }
    Ok(guards)
}

fn volume_free(directory: &Path) -> PResult<u64> {
    let mut available = 0;
    if unsafe {
        GetDiskFreeSpaceExW(
            wide(directory).as_ptr(),
            &mut available,
            null_mut(),
            null_mut(),
        )
    } == 0
    {
        return Err(sys_err());
    }
    Ok(available)
}

struct Apartment;
impl Apartment {
    fn enter() -> PResult<Self> {
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED)
                .ok()
                .map_err(err)?;
        }
        Ok(Self)
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe {
            CoUninitialize();
        }
    }
}

fn in_sta<T: Send>(f: impl FnOnce() -> PResult<T> + Send) -> PResult<T> {
    std::thread::scope(|s| {
        s.spawn(|| {
            let _apt = Apartment::enter()?;
            f()
        })
        .join()
        .map_err(|_| "Shell 工作线程异常".to_owned())?
    })
}

// IShellItem must receive a DOS path; Rust canonicalize() returns verbatim paths.
fn shell_item(path: &Path) -> PResult<IShellItem> {
    use std::path::{Component, Prefix};
    let mut components = path.components();
    let shell_path = if let Some(Component::Prefix(p)) = components.next() {
        match p.kind() {
            Prefix::VerbatimDisk(letter) => {
                let mut normalized = PathBuf::from(format!("{}:\\", letter as char));
                for component in components {
                    if let Component::Normal(name) = component {
                        normalized.push(name);
                    }
                }
                normalized
            }
            Prefix::Disk(_) => path.to_owned(),
            _ => return Err("M1 仅支持本地磁盘上的隔离样例".into()),
        }
    } else {
        return Err("缺少卷路径".into());
    };
    unsafe {
        SHCreateItemFromParsingName(&HSTRING::from(shell_path.as_os_str()), None).map_err(err)
    }
}

fn shell_path(item: &IShellItem, kind: SIGDN) -> WinResult<PathBuf> {
    unsafe {
        let value = item.GetDisplayName(kind)?;
        let path = PathBuf::from(OsString::from_wide(value.as_wide()));
        CoTaskMemFree(Some(value.0.cast()));
        Ok(path)
    }
}
fn physical_path(item: &IShellItem) -> WinResult<PathBuf> {
    shell_path(item, SIGDN_FILESYSPATH).or_else(|_| shell_path(item, SIGDN_DESKTOPABSOLUTEPARSING))
}
fn final_path(file: &File) -> PResult<PathBuf> {
    let mut name = vec![0u16; 512];
    loop {
        let n = unsafe {
            GetFinalPathNameByHandleW(
                file.as_raw_handle(),
                name.as_mut_ptr(),
                name.len() as u32,
                FILE_NAME_NORMALIZED | VOLUME_NAME_DOS,
            )
        };
        if n == 0 {
            return Err(sys_err());
        }
        if (n as usize) < name.len() {
            return Ok(PathBuf::from(OsString::from_wide(&name[..n as usize])));
        }
        if n > 32768 {
            return Err("文件句柄最终路径超出系统上限".into());
        }
        name.resize(n as usize + 1, 0);
    }
}
/// NTFS M1 evidence requires the same file to be directly in the per-user
/// volume Recycle Bin. An original path or a Shell display string is insufficient.
fn is_bin_object(path: &Path) -> bool {
    use std::path::{Component, Prefix};
    let mut c = path.components();
    matches!(c.next(),Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_)|Prefix::VerbatimDisk(_)))
        && matches!(c.next(), Some(Component::RootDir))
        && matches!(c.next(),Some(Component::Normal(s)) if s.eq_ignore_ascii_case("$Recycle.Bin"))
        && matches!(c.next(),Some(Component::Normal(s)) if s.to_str().is_some_and(|v|v.starts_with("S-1-")))
        && matches!(c.next(),Some(Component::Normal(s)) if s.to_str().is_some_and(|v|v.starts_with("$R")))
        && c.next().is_none()
}
fn bin_file(location: &Path, expected: &FileIdentity) -> PResult<File> {
    if !is_bin_object(location) {
        return Err("回收站物理路径无效".into());
    }
    let f = verified_handle(location, expected)?;
    if !is_bin_object(&final_path(&f)?) {
        return Err("条目当前已离开回收站".into());
    }
    Ok(f)
}
fn current_location(
    handle: &File,
    item: &IShellItem,
    expected: &FileIdentity,
) -> PResult<(PathBuf, &'static str)> {
    // Prefer the original, verified kernel file object after IFileOperation returns.
    // Some namespace providers only expose a display name; use a Shell-derived
    // path solely if it independently resolves to the original file ID and hash.
    for (method, candidate) in [
        ("GetFinalPathNameByHandleW", final_path(handle)),
        (
            "SIGDN_FILESYSPATH",
            shell_path(item, SIGDN_FILESYSPATH).map_err(err),
        ),
        (
            "SIGDN_DESKTOPABSOLUTEPARSING",
            shell_path(item, SIGDN_DESKTOPABSOLUTEPARSING).map_err(err),
        ),
    ] {
        if let Ok(path) = candidate {
            if bin_file(&path, expected).is_ok() {
                return Ok((path, method));
            }
        }
    }
    Err("Shell 已完成操作，但无法核实原文件在回收站中的实际路径；请复查现场".into())
}
fn pidl_bytes(item: &IShellItem) -> WinResult<Vec<u8>> {
    unsafe {
        let pidl = SHGetIDListFromObject(item)?;
        let size = ILGetSize(Some(pidl));
        let bytes = if (4..=65535).contains(&size) {
            Ok(std::slice::from_raw_parts(pidl.cast(), size as usize).to_vec())
        } else {
            Err(Error::from_hresult(E_FAIL))
        };
        CoTaskMemFree(Some(pidl.cast()));
        bytes
    }
}
// Validate every variable-sized ITEMID before passing a persisted buffer to the Shell.
fn saved_pidl(value: &serde_json::Value) -> PResult<Vec<u8>> {
    let bytes: Vec<u8> =
        serde_json::from_value(value.get("pidl").ok_or("回收站凭据缺少标识")?.clone())
            .map_err(err)?;
    if !(4..=65535).contains(&bytes.len()) {
        return Err("回收站凭据长度无效".into());
    }
    let mut pos = 0;
    loop {
        let pair = bytes.get(pos..pos + 2).ok_or("回收站凭据截断")?;
        let size = u16::from_le_bytes([pair[0], pair[1]]) as usize;
        if size == 0 && pos + 2 == bytes.len() && pos > 0 {
            break;
        }
        if size < 2 {
            return Err("回收站凭据无效".into());
        }
        pos += size;
    }
    Ok(bytes)
}
fn from_pidl(bytes: &[u8]) -> PResult<IShellItem> {
    unsafe { SHCreateItemFromIDList(bytes.as_ptr().cast()).map_err(err) }
}
// Some Shell providers expose only a virtual display name. The operation callback
// captured this PIDL and the kernel handle identified its backing file at receipt
// time. Revalidate both witnesses each time. A current physical Shell path, if
// available, must also have the same identity.
fn check_binding(
    item: &IShellItem,
    pidl: &[u8],
    location: &Path,
    expected: &FileIdentity,
) -> PResult<File> {
    let current = pidl_bytes(item).map_err(err)?;
    if current.as_slice() != pidl {
        // The Shell can rehydrate an equivalent item with different PIDL bytes.
        let recorded = from_pidl(pidl)?;
        if unsafe { item.Compare(&recorded, SICHINT_CANONICAL.0 as u32) }.map_err(err)? != 0 {
            return Err("Shell 回收条目标识与回执不符".into());
        }
    }
    let file = bin_file(location, expected)?;
    for kind in [SIGDN_FILESYSPATH, SIGDN_DESKTOPABSOLUTEPARSING] {
        if let Ok(hint) = shell_path(item, kind) {
            if is_bin_object(&hint) {
                bin_file(&hint, expected)?;
            }
        }
    }
    Ok(file)
}
struct OpenEntry {
    shell: IShellItem,
    pidl: Vec<u8>,
    location: PathBuf,
    _guard: File,
}
fn open_entry(value: &serde_json::Value, expected: &FileIdentity) -> PResult<OpenEntry> {
    let pidl = saved_pidl(value)?;
    let shell = from_pidl(&pidl)?;
    let location = PathBuf::from(value["location"].as_str().ok_or("缺少回收条目的实际路径")?);
    let guard = check_binding(&shell, &pidl, &location, expected)?;
    Ok(OpenEntry {
        shell,
        pidl,
        location,
        _guard: guard,
    })
}

enum Action {
    Recycle,
    Restore { pidl: Vec<u8>, location: PathBuf },
}
#[implement(IFileOperationProgressSink)]
struct Sink {
    action: Action,
    path: PathBuf,
    expected: FileIdentity,
    result: Arc<Mutex<Option<PResult<String>>>>,
}
fn abort(message: impl AsRef<str>) -> Error {
    Error::new(E_ABORT, message.as_ref())
}
type Item<'a> = Ref<'a, IShellItem>;
#[allow(non_snake_case)]
impl IFileOperationProgressSink_Impl for Sink_Impl {
    fn StartOperations(&self) -> WinResult<()> {
        Ok(())
    }
    fn FinishOperations(&self, hr: HRESULT) -> WinResult<()> {
        hr.ok()
    }
    fn PreDeleteItem(&self, flags: u32, item: Item) -> WinResult<()> {
        if !matches!(self.action, Action::Recycle)
            || flags & TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32 == 0
        {
            return Err(abort("系统没有为本项提供回收操作"));
        }
        let resolved = physical_path(item.ok()?)?;
        verified_handle(&resolved, &self.expected).map_err(abort)?;
        Ok(())
    }
    fn PostDeleteItem(&self, _: u32, _: Item, hr: HRESULT, created: Item) -> WinResult<()> {
        let result = (|| {
            hr.ok().map_err(err)?;
            let item = created
                .ok()
                .map_err(|_| "Shell 未返回可定位的回收站条目".to_owned())?;
            let pidl = pidl_bytes(item).map_err(err)?;
            Ok(json!({"pidl":pidl}).to_string())
        })();
        *self
            .result
            .lock()
            .map_err(|_| Error::from_hresult(E_FAIL))? = Some(result);
        Ok(())
    }
    fn PreMoveItem(&self, _: u32, item: Item, _: Item, _: &PCWSTR) -> WinResult<()> {
        let Action::Restore { pidl, location } = &self.action else {
            return Err(abort("意外的移动操作"));
        };
        check_binding(item.ok()?, pidl, location, &self.expected).map_err(abort)?;
        require_vacant(&self.path).map_err(abort)?;
        Ok(())
    }
    fn PostMoveItem(
        &self,
        _: u32,
        _: Item,
        _: Item,
        _: &PCWSTR,
        hr: HRESULT,
        created: Item,
    ) -> WinResult<()> {
        let result = (|| {
            hr.ok().map_err(err)?;
            let actual = physical_path(created.ok().map_err(err)?).map_err(err)?;
            if actual.canonicalize().map_err(err)? != self.path.canonicalize().map_err(err)? {
                return Err(format!(
                    "恢复时出现路径冲突，Shell 保存于 {}",
                    actual.display()
                ));
            }
            verified_handle(&self.path, &self.expected)?;
            Ok(String::new())
        })();
        *self
            .result
            .lock()
            .map_err(|_| Error::from_hresult(E_FAIL))? = Some(result);
        Ok(())
    }
    fn PreRenameItem(&self, _: u32, _: Item, _: &PCWSTR) -> WinResult<()> {
        Err(abort("意外的重命名操作"))
    }
    fn PostRenameItem(&self, _: u32, _: Item, _: &PCWSTR, hr: HRESULT, _: Item) -> WinResult<()> {
        hr.ok()
    }
    fn PreCopyItem(&self, _: u32, _: Item, _: Item, _: &PCWSTR) -> WinResult<()> {
        Err(abort("意外的复制操作"))
    }
    fn PostCopyItem(
        &self,
        _: u32,
        _: Item,
        _: Item,
        _: &PCWSTR,
        hr: HRESULT,
        _: Item,
    ) -> WinResult<()> {
        hr.ok()
    }
    fn PreNewItem(&self, _: u32, _: Item, _: &PCWSTR) -> WinResult<()> {
        Err(abort("意外的新建操作"))
    }
    fn PostNewItem(
        &self,
        _: u32,
        _: Item,
        _: &PCWSTR,
        _: &PCWSTR,
        _: u32,
        hr: HRESULT,
        _: Item,
    ) -> WinResult<()> {
        hr.ok()
    }
    fn UpdateProgress(&self, _: u32, _: u32) -> WinResult<()> {
        Ok(())
    }
    fn ResetTimer(&self) -> WinResult<()> {
        Ok(())
    }
    fn PauseTimer(&self) -> WinResult<()> {
        Ok(())
    }
    fn ResumeTimer(&self) -> WinResult<()> {
        Ok(())
    }
}
fn require_vacant(path: &Path) -> PResult<()> {
    match path.symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Ok(_) => Err("原路径已被占用，保留现有对象".into()),
        Err(e) => Err(err(e)),
    }
}
fn perform(op: &IFileOperation, outcome: Arc<Mutex<Option<PResult<String>>>>) -> PResult<String> {
    unsafe {
        op.PerformOperations().map_err(err)?;
        if op.GetAnyOperationsAborted().map_err(err)?.as_bool() {
            return Err("Shell 已取消，需复查现场".into());
        }
    }
    outcome
        .lock()
        .map_err(err)?
        .take()
        .ok_or("Shell 未返回逐项结果".to_owned())?
}
pub(super) fn recycle(root: &Path, path: &Path, expected: &FileIdentity) -> PResult<RecycleResult> {
    in_sta(|| {
        let _guards = scope_guards(root, path)?;
        let target = verified_handle(path, expected)?;
        let source = shell_item(path)?;
        let outcome = Arc::new(Mutex::new(None));
        let sink: IFileOperationProgressSink = Sink {
            action: Action::Recycle,
            path: path.into(),
            expected: expected.clone(),
            result: outcome.clone(),
        }
        .into();
        let op: IFileOperation =
            unsafe { CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER) }.map_err(err)?;
        unsafe {
            op.SetOperationFlags(
                FOF_ALLOWUNDO | FOFX_RECYCLEONDELETE | FOFX_EARLYFAILURE | FOF_NO_UI,
            )
            .map_err(err)?;
            op.DeleteItem(&source, &sink).map_err(err)?;
        }
        let before_bytes = volume_free(root)?;
        let before_ms = now_ms();
        let result = perform(&op, outcome)?;
        let mut token: serde_json::Value = serde_json::from_str(&result).map_err(err)?;
        let pidl = saved_pidl(&token)?;
        let recycled = from_pidl(&pidl)?;
        let (location, method) = current_location(&target, &recycled, expected)?;
        check_binding(&recycled, &pidl, &location, expected)?;
        token["location"] = json!(location);
        token["locationMethod"] = json!(method);
        token["rootKey"] = json!(directory_key(root)?);
        token["parentKey"] = json!(directory_key(path.parent().ok_or("缺少父目录")?)?);
        let token = token.to_string();
        if path.try_exists().map_err(err)? {
            return Err("回收后原路径仍存在，需复核".into());
        }
        let after_bytes = volume_free(root)?;
        Ok(RecycleResult {
            token,
            before_bytes,
            after_bytes,
            before_ms,
            after_ms: now_ms(),
        })
    })
}
pub(super) fn restore(
    root: &Path,
    path: &Path,
    expected: &FileIdentity,
    token: &str,
) -> PResult<()> {
    in_sta(|| {
        let _guards = scope_guards(root, path)?;
        require_vacant(path)?;
        let value: serde_json::Value = serde_json::from_str(token).map_err(err)?;
        if value["rootKey"] != directory_key(root)?
            || value["parentKey"] != directory_key(path.parent().ok_or("缺少父目录")?)?
        {
            return Err("恢复目录与回收时登记的卷或目录编号不符".into());
        }
        let entry = open_entry(&value, expected)?;
        let parent = shell_item(path.parent().ok_or("缺少父目录")?)?;
        let name = HSTRING::from(path.file_name().ok_or("缺少文件名")?);
        let outcome = Arc::new(Mutex::new(None));
        let sink: IFileOperationProgressSink = Sink {
            action: Action::Restore {
                pidl: entry.pidl,
                location: entry.location,
            },
            path: path.into(),
            expected: expected.clone(),
            result: outcome.clone(),
        }
        .into();
        let op: IFileOperation =
            unsafe { CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER) }.map_err(err)?;
        unsafe {
            // If another process creates the destination after the pre-check, never overwrite it.
            op.SetOperationFlags(FOFX_EARLYFAILURE | FOF_NO_UI | FOF_RENAMEONCOLLISION)
                .map_err(err)?;
            op.MoveItem(&entry.shell, &parent, &name, &sink)
                .map_err(err)?;
        }
        perform(&op, outcome).map(|_| ())
    })
}

pub(super) fn locate(root: &Path, expected: &FileIdentity, token: &str) -> PResult<()> {
    in_sta(|| {
        let value: serde_json::Value = serde_json::from_str(token).map_err(err)?;
        if value["rootKey"] != directory_key(root)? {
            return Err("隔离目录身份已变化".into());
        }
        let entry = open_entry(&value, expected)?;
        // A null child list asks Explorer to select this fully qualified item in its parent.
        unsafe { SHOpenFolderAndSelectItems(entry.pidl.as_ptr().cast(), None, 0) }.map_err(err)
    })
}
