//! The native boundary for Custodian's isolated desktop acceptance fixtures.
use std::path::Path;

use custodian_engine::{FileIdentity, PResult, Platform, PurgeResult, RecycleResult, ServiceRef};
use serde_json::Value;

#[cfg(target_os = "macos")]
pub mod docker;

#[cfg(any(windows, target_os = "macos"))]
mod session_processes;

#[cfg(windows)]
mod files;
#[cfg(target_os = "macos")]
mod mac_files;
#[cfg(windows)]
mod services;
#[cfg(target_os = "macos")]
#[path = "mac_services.rs"]
mod services;

#[derive(Default)]
pub struct NativePlatform {
    #[cfg(any(windows, target_os = "macos"))]
    services: services::Services,
}

/// Called before any application or single-instance setup. The helper listens only
/// on loopback and exits on either its parent's private pipe command or EOF.
pub fn dispatch_fixture_service() -> Option<i32> {
    if std::env::args_os().nth(1).as_deref()
        != Some(std::ffi::OsStr::new("--custodian-fixture-listener"))
    {
        return None;
    }
    #[cfg(any(windows, target_os = "macos"))]
    {
        Some(services::run_listener().map_or(1, |_| 0))
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        Some(1)
    }
}

#[cfg(windows)]
impl Platform for NativePlatform {
    #[cfg(any(windows, target_os = "macos"))]
    fn session_processes(
        &self,
        rows: &[Value],
        scope: &[String],
    ) -> PResult<Vec<custodian_engine::ProcessReading>> {
        session_processes::sample(rows, scope)
    }
    fn directory_key(&self, path: &Path) -> PResult<String> {
        files::directory_key(path)
    }
    fn locate(&self, root: &Path, expected: &FileIdentity, token: &str) -> PResult<()> {
        files::locate(root, expected, token)
    }
    fn file_key(&self, path: &Path) -> PResult<String> {
        files::file_key(path)
    }
    fn recycle(&self, root: &Path, path: &Path, expected: &FileIdentity) -> PResult<RecycleResult> {
        files::recycle(root, path, expected)
    }
    fn purge(&self, root: &Path, path: &Path, expected: &FileIdentity) -> PResult<PurgeResult> {
        files::purge(root, path, expected)
    }
    fn restore(
        &self,
        root: &Path,
        path: &Path,
        expected: &FileIdentity,
        token: &str,
    ) -> PResult<()> {
        files::restore(root, path, expected, token)
    }
    fn start_services(&self, root: &Path) -> PResult<Vec<ServiceRef>> {
        self.services.start(root)
    }
    fn inspect_service(&self, root: &Path, service: &ServiceRef) -> PResult<Value> {
        self.services.inspect(root, service)
    }
    fn stop_service(&self, root: &Path, service: &ServiceRef) -> PResult<Value> {
        self.services.stop(root, service)
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
fn unavailable<T>() -> PResult<T> {
    Err("此动作需在原生 Windows 上运行。".into())
}

#[cfg(not(windows))]
impl Platform for NativePlatform {
    #[cfg(any(windows, target_os = "macos"))]
    fn session_processes(
        &self,
        rows: &[Value],
        scope: &[String],
    ) -> PResult<Vec<custodian_engine::ProcessReading>> {
        session_processes::sample(rows, scope)
    }
    fn directory_key(&self, path: &Path) -> PResult<String> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let meta = path.symlink_metadata().map_err(|e| e.to_string())?;
            if !meta.is_dir() {
                return Err("隔离目录身份无效".into());
            }
            Ok(format!("{}:{}", meta.dev(), meta.ino()))
        }
        #[cfg(not(unix))]
        {
            let _ = path;
            unavailable()
        }
    }
    fn file_key(&self, path: &Path) -> PResult<String> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let meta = path.symlink_metadata().map_err(|e| e.to_string())?;
            if !meta.is_file() || meta.nlink() != 1 {
                return Err("需要独占的普通文件".into());
            }
            Ok(format!("{}:{}", meta.dev(), meta.ino()))
        }
        #[cfg(not(unix))]
        {
            let _ = path;
            unavailable()
        }
    }
    #[cfg(target_os = "macos")]
    fn recycle_release(
        &self,
        root: &Path,
        path: &Path,
        expected: &FileIdentity,
        root_key: &str,
        parent_key: &str,
    ) -> PResult<RecycleResult> {
        mac_files::recycle_release(self, root, path, expected, root_key, parent_key)
    }
    #[cfg(target_os = "macos")]
    fn restore_release(
        &self,
        root: &Path,
        path: &Path,
        expected: &FileIdentity,
        token: &str,
    ) -> PResult<()> {
        mac_files::restore_release(self, root, path, expected, token)
    }
    #[cfg(target_os = "macos")]
    fn recycle_folder(
        &self,
        root: &Path,
        path: &Path,
        key: &str,
        root_key: &str,
        parent_key: &str,
    ) -> PResult<RecycleResult> {
        mac_files::recycle_folder(self, root, path, key, root_key, parent_key)
    }
    #[cfg(target_os = "macos")]
    fn restore_folder(&self, root: &Path, path: &Path, key: &str, token: &str) -> PResult<()> {
        mac_files::restore_folder(self, root, path, key, token)
    }
    #[cfg(target_os = "macos")]
    fn entry_present(&self, path: &Path, key: &str) -> PResult<bool> {
        mac_files::entry_present(path, key)
    }
    #[cfg(target_os = "macos")]
    fn exclusive_bytes(&self, path: &Path) -> Option<u64> {
        mac_files::exclusive_bytes(path)
    }
    #[cfg(target_os = "macos")]
    fn recycle(&self, root: &Path, path: &Path, expected: &FileIdentity) -> PResult<RecycleResult> {
        mac_files::recycle(self, root, path, expected)
    }
    #[cfg(target_os = "macos")]
    fn locate(&self, root: &Path, expected: &FileIdentity, token: &str) -> PResult<()> {
        mac_files::locate(self, root, expected, token)
    }
    #[cfg(target_os = "macos")]
    fn purge(&self, root: &Path, path: &Path, expected: &FileIdentity) -> PResult<PurgeResult> {
        mac_files::purge(self, root, path, expected)
    }
    #[cfg(target_os = "macos")]
    fn restore(
        &self,
        root: &Path,
        path: &Path,
        expected: &FileIdentity,
        token: &str,
    ) -> PResult<()> {
        mac_files::restore(self, root, path, expected, token)
    }
    #[cfg(not(target_os = "macos"))]
    fn recycle(&self, _: &Path, _: &Path, _: &FileIdentity) -> PResult<RecycleResult> {
        unavailable()
    }
    #[cfg(not(target_os = "macos"))]
    fn restore(&self, _: &Path, _: &Path, _: &FileIdentity, _: &str) -> PResult<()> {
        unavailable()
    }
    #[cfg(target_os = "macos")]
    fn start_services(&self, root: &Path) -> PResult<Vec<ServiceRef>> {
        self.services.start(root)
    }
    #[cfg(not(target_os = "macos"))]
    fn start_services(&self, _: &Path) -> PResult<Vec<ServiceRef>> {
        unavailable()
    }
    #[cfg(target_os = "macos")]
    fn inspect_service(&self, root: &Path, service: &ServiceRef) -> PResult<Value> {
        self.services.inspect(root, service)
    }
    #[cfg(not(target_os = "macos"))]
    fn inspect_service(&self, _: &Path, _: &ServiceRef) -> PResult<Value> {
        unavailable()
    }
    #[cfg(target_os = "macos")]
    fn stop_service(&self, root: &Path, service: &ServiceRef) -> PResult<Value> {
        self.services.stop(root, service)
    }
    #[cfg(not(target_os = "macos"))]
    fn stop_service(&self, _: &Path, _: &ServiceRef) -> PResult<Value> {
        unavailable()
    }
}

#[cfg(target_os = "macos")]
pub fn choose_project() -> PResult<Option<String>> {
    use std::ffi::{c_char, CStr};
    extern "C" {
        fn custodian_choose_project(result: *mut c_char, capacity: usize) -> i32;
    }
    let mut path = [0u8; libc::PATH_MAX as usize];
    match unsafe { custodian_choose_project(path.as_mut_ptr().cast(), path.len()) } {
        0 => Ok(None),
        1 => CStr::from_bytes_until_nul(&path)
            .ok()
            .and_then(|s| s.to_str().ok())
            .map(|s| Some(s.to_owned()))
            .ok_or_else(|| "文件夹名称无法读取".into()),
        _ => Err("无法打开文件夹选择窗口，请重试".into()),
    }
}
