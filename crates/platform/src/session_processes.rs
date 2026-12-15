use custodian_engine::{PResult, ProcessReading};
use serde_json::Value;
use std::path::Path;

fn agent(executable: &Path, scope: &[String]) -> Option<String> {
    let name = executable.file_name()?.to_str()?.trim_end_matches(".exe");
    let source = match name {
        "codex" | "codex-code-mode-host" | "codex-app-server" => "Codex",
        "claude" => "Claude Code",
        _ => return None,
    };
    scope.iter().find(|s| s.as_str() == source).cloned()
}

#[cfg(target_os = "macos")]
pub use mac::sample;

#[cfg(target_os = "macos")]
mod mac {
    use super::*;
    use std::{
        collections::{BTreeSet, HashMap},
        ffi::{c_char, c_void, CStr, OsStr},
        os::unix::ffi::OsStrExt,
        path::PathBuf,
    };

    struct Collector {
        files: HashMap<(u64, u64), Vec<String>>,
        projects: HashMap<PathBuf, String>,
        scope: Vec<String>,
        pending: BTreeSet<String>,
        readings: Vec<ProcessReading>,
    }
    extern "C" {
        fn custodian_mac_listeners(
            pid: i32,
            seconds: u64,
            micros: u64,
            ports: *mut u16,
            capacity: i32,
        ) -> i32;
        fn custodian_mac_footprint(pid: i32, seconds: u64, micros: u64) -> u64;
        fn custodian_mac_processes(
            ctx: *mut c_void,
            file: extern "C" fn(*mut c_void, u64, u64),
            process: extern "C" fn(*mut c_void, i32, u64, *const c_char, *const c_char, u64, u64),
        ) -> i32;
    }
    extern "C" fn file(ctx: *mut c_void, device: u64, inode: u64) {
        // Both callbacks are synchronous and run on the calling thread.
        let c = unsafe { &mut *ctx.cast::<Collector>() };
        if let Some(paths) = c.files.get(&(device, inode)) {
            c.pending.extend(paths.iter().cloned());
        }
    }
    extern "C" fn process(
        ctx: *mut c_void,
        pid: i32,
        rss_bytes: u64,
        exe: *const c_char,
        cwd: *const c_char,
        seconds: u64,
        micros: u64,
    ) {
        let c = unsafe { &mut *ctx.cast::<Collector>() };
        let files = std::mem::take(&mut c.pending)
            .into_iter()
            .collect::<Vec<_>>();
        if pid <= 0 {
            return;
        }
        let executable = Path::new(OsStr::from_bytes(unsafe { CStr::from_ptr(exe) }.to_bytes()));
        let directory = Path::new(OsStr::from_bytes(unsafe { CStr::from_ptr(cwd) }.to_bytes()));
        let project = directory
            .ancestors()
            .find_map(|p| c.projects.get(p))
            .cloned();
        let agent = agent(executable, &c.scope);
        if !files.is_empty() || project.is_some() || agent.is_some() {
            c.readings.push(ProcessReading {
                pid: pid as u32,
                rss_bytes,
                footprint_bytes: Some(unsafe { custodian_mac_footprint(pid, seconds, micros) })
                    .filter(|&n| n > 0),
                files,
                project: project.clone(),
                agent,
                started_micros: (seconds > 0 && micros < 1_000_000)
                    .then(|| seconds.checked_mul(1_000_000)?.checked_add(micros))
                    .flatten(),
                listening_ports: project.as_ref().and_then(|_| {
                    let mut ports = [0u16; 32];
                    let count = unsafe {
                        custodian_mac_listeners(
                            pid,
                            seconds,
                            micros,
                            ports.as_mut_ptr(),
                            ports.len() as i32,
                        )
                    };
                    let mut found = ports.get(..usize::try_from(count).ok()?)?.to_vec();
                    found.sort_unstable();
                    found.dedup();
                    Some(found)
                }),
                name: executable
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
            });
        }
    }
    pub fn sample(rows: &[Value], scope: &[String]) -> PResult<Vec<ProcessReading>> {
        let mut c = Collector {
            files: HashMap::new(),
            projects: HashMap::new(),
            pending: BTreeSet::new(),
            readings: vec![],
            scope: scope.to_vec(),
        };
        let home = std::env::home_dir();
        for row in rows {
            if let Some(path) = row["path"].as_str() {
                // Report one stable session reference even when a process opens
                // several of its physical records. The callback deduplicates it.
                let others = row["additionalFileIdentities"]
                    .as_array()
                    .into_iter()
                    .flatten();
                for key in std::iter::once(&row["fileIdentity"]).chain(others) {
                    if let (Some(dev), Some(ino)) = (key[0].as_u64(), key[1].as_u64()) {
                        c.files.entry((dev, ino)).or_default().push(path.to_owned());
                    }
                }
            }
            if let Some(project) = row["projectPath"].as_str() {
                let path = Path::new(project);
                if path.is_absolute()
                    && path.parent().is_some()
                    && !home.as_ref().is_some_and(|h| h.starts_with(path))
                    && !c.projects.contains_key(path)
                {
                    if let Ok(resolved) = path.canonicalize() {
                        if resolved.parent().is_some()
                            && !home.as_ref().is_some_and(|h| h.starts_with(&resolved))
                        {
                            c.projects.insert(resolved, project.to_owned());
                        }
                    }
                }
            }
        }
        if unsafe { custodian_mac_processes((&mut c as *mut Collector).cast(), file, process) } < 0
        {
            return Err("macOS 未返回当前用户的可读进程".into());
        }
        c.readings.sort_by_key(|p| std::cmp::Reverse(p.rss_bytes));
        Ok(c.readings)
    }
}

#[cfg(windows)]
pub fn sample(_: &[Value], scope: &[String]) -> PResult<Vec<ProcessReading>> {
    use std::{
        mem::size_of,
        os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    };
    use windows_sys::Win32::System::{
        ProcessStatus::{K32EnumProcesses, K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
        Threading::{
            GetCurrentProcess, OpenProcess, QueryFullProcessImageNameW,
            PROCESS_QUERY_LIMITED_INFORMATION,
        },
    };
    let current = crate::services::user_sid(unsafe { GetCurrentProcess() })?;
    let mut pids = vec![0u32; 1024];
    let mut used = 0;
    loop {
        let capacity = (pids.len() * size_of::<u32>()) as u32;
        if unsafe { K32EnumProcesses(pids.as_mut_ptr(), capacity, &mut used) } == 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        if used < capacity {
            break;
        }
        pids.resize(pids.len() * 2, 0);
    }
    let mut readings = vec![];
    for &pid in &pids[..used as usize / size_of::<u32>()] {
        let raw = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if raw.is_null() {
            continue;
        }
        let h = unsafe { OwnedHandle::from_raw_handle(raw) };
        let mut path = vec![0u16; 32768];
        let mut len = path.len() as u32;
        if unsafe { QueryFullProcessImageNameW(h.as_raw_handle(), 0, path.as_mut_ptr(), &mut len) }
            == 0
        {
            continue;
        }
        let path = String::from_utf16_lossy(&path[..len as usize]);
        let exe = Path::new(&path);
        let Some(source) = agent(exe, scope) else {
            continue;
        };
        if crate::services::user_sid(h.as_raw_handle()).ok().as_ref() != Some(&current) {
            continue;
        }
        let mut counters: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
        counters.cb = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        if unsafe {
            K32GetProcessMemoryInfo(
                h.as_raw_handle(),
                &mut counters,
                size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
            )
        } != 0
        {
            readings.push(ProcessReading {
                pid,
                name: exe
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
                rss_bytes: counters.WorkingSetSize as u64,
                footprint_bytes: None,
                files: vec![],
                project: None,
                agent: Some(source),
                listening_ports: None,
                started_micros: None,
            });
        }
    }
    readings.sort_by_key(|p| std::cmp::Reverse(p.rss_bytes));
    Ok(readings)
}
