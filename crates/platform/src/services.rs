use custodian_engine::{PResult, ServiceRef};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    io::{self, BufRead, BufReader, Write},
    mem::size_of,
    net::TcpListener,
    os::windows::{
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    ptr::{null, null_mut},
    sync::{mpsc, Mutex},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::{
    Foundation::{GetLastError, ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND},
    System::Threading::{CreateMutexW, OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE},
};
use windows_sys::Win32::{
    Foundation::{
        LocalFree, ERROR_INSUFFICIENT_BUFFER, FILETIME, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT,
    },
    NetworkManagement::IpHelper::{
        GetExtendedTcpTable, MIB_TCPROW_OWNER_PID, TCP_TABLE_OWNER_PID_LISTENER,
    },
    Security::{
        Authorization::ConvertSidToStringSidW, GetTokenInformation, TokenUser, TOKEN_QUERY,
        TOKEN_USER,
    },
    System::{
        ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
        Threading::{
            GetCurrentProcess, GetProcessTimes, OpenProcessToken, WaitForSingleObject,
            CREATE_NO_WINDOW,
        },
    },
};

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn sys_err() -> String {
    io::Error::last_os_error().to_string()
}
fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}

// Every launch of the same fixture role publishes the same kernel object, even
// if a supervisor assigns a new PID and a new port. It vanishes on process exit.
fn marker_key(root: &Path, id: &str) -> String {
    let mut h = Sha256::new();
    use std::os::windows::ffi::OsStrExt;
    for u in root.as_os_str().encode_wide() {
        h.update(u.to_le_bytes());
    }
    h.update(id.as_bytes());
    format!("{:x}", h.finalize())
}
fn marker_name(key: &str) -> Vec<u16> {
    format!(r"Local\Custodian.M1.{key}")
        .encode_utf16()
        .chain([0])
        .collect()
}
fn role_active(key: &str) -> PResult<bool> {
    let raw = unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, 0, marker_name(key).as_ptr()) };
    if raw.is_null() {
        let e = io::Error::last_os_error();
        return if e.raw_os_error() == Some(ERROR_FILE_NOT_FOUND as i32) {
            Ok(false)
        } else {
            Err(err(e))
        };
    }
    drop(unsafe { OwnedHandle::from_raw_handle(raw) });
    Ok(true)
}

pub(super) fn run_listener() -> io::Result<()> {
    let key = std::env::args()
        .nth(2)
        .filter(|s| s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit()))
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "missing fixture identity"))?;
    let raw = unsafe { CreateMutexW(null(), 0, marker_name(&key).as_ptr()) };
    if raw.is_null() {
        return Err(io::Error::last_os_error());
    }
    let existed = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
    let _marker = unsafe { OwnedHandle::from_raw_handle(raw) };
    if existed {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "fixture role is already active",
        ));
    }
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    writeln!(io::stdout().lock(), "{}", listener.local_addr()?.port())?;
    io::stdout().flush()?;
    // TCP is the observable service endpoint; its control channel cannot be reached over TCP.
    let mut command = String::new();
    io::stdin().lock().read_line(&mut command)?;
    if !(command == "stop\n" || command.is_empty()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid control message",
        ));
    }
    drop(listener);
    Ok(())
}

fn creation(handle: HANDLE) -> PResult<String> {
    let (mut start, mut end, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    if unsafe { GetProcessTimes(handle, &mut start, &mut end, &mut kernel, &mut user) } == 0 {
        return Err(sys_err());
    }
    Ok((((start.dwHighDateTime as u64) << 32) | u64::from(start.dwLowDateTime)).to_string())
}

pub(super) fn user_sid(handle: HANDLE) -> PResult<String> {
    let mut raw = null_mut();
    if unsafe { OpenProcessToken(handle, TOKEN_QUERY, &mut raw) } == 0 {
        return Err(sys_err());
    }
    // OwnedHandle closes the token on all error paths.
    let token = unsafe { OwnedHandle::from_raw_handle(raw) };
    let mut bytes = 0;
    unsafe {
        GetTokenInformation(token.as_raw_handle(), TokenUser, null_mut(), 0, &mut bytes);
    }
    if bytes < size_of::<TOKEN_USER>() as u32 {
        return Err(sys_err());
    }
    let mut words = vec![0usize; (bytes as usize).div_ceil(size_of::<usize>())];
    if unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            words.as_mut_ptr().cast(),
            bytes,
            &mut bytes,
        )
    } == 0
    {
        return Err(sys_err());
    }
    let info = unsafe { &*words.as_ptr().cast::<TOKEN_USER>() };
    let mut string = null_mut();
    if unsafe { ConvertSidToStringSidW(info.User.Sid, &mut string) } == 0 {
        return Err(sys_err());
    }
    let mut len = 0;
    unsafe {
        while *string.add(len) != 0 {
            len += 1;
        }
    }
    let result =
        unsafe { String::from_utf16(std::slice::from_raw_parts(string, len)).map_err(err) };
    unsafe {
        LocalFree(string.cast());
    }
    result
}

/// Native IPv4 listener table. A refused connect alone cannot identify a port owner.
fn listener_owners(port: u16) -> PResult<Vec<u32>> {
    let mut bytes = 0u32;
    let mut buffer = Vec::<u32>::new();
    for _ in 0..8 {
        let ptr = if buffer.is_empty() {
            null_mut()
        } else {
            buffer.as_mut_ptr().cast()
        };
        let code =
            unsafe { GetExtendedTcpTable(ptr, &mut bytes, 0, 2, TCP_TABLE_OWNER_PID_LISTENER, 0) };
        if code == ERROR_INSUFFICIENT_BUFFER {
            buffer.resize((bytes as usize).div_ceil(4), 0);
            continue;
        }
        if code != 0 {
            return Err(err(io::Error::from_raw_os_error(code as i32)));
        }
        let count = *buffer.first().ok_or("TCP 表缺失")? as usize;
        if count > (buffer.len() - 1) * 4 / size_of::<MIB_TCPROW_OWNER_PID>() {
            return Err("TCP 表不完整".into());
        }
        let rows = unsafe {
            std::slice::from_raw_parts(buffer.as_ptr().add(1).cast::<MIB_TCPROW_OWNER_PID>(), count)
        };
        let mut pids: Vec<_> = rows
            .iter()
            .filter(|r| {
                u16::from_be(r.dwLocalPort as u16) == port
                    && (r.dwLocalAddr == 0 || r.dwLocalAddr.to_ne_bytes() == [127, 0, 0, 1])
            })
            .map(|r| r.dwOwningPid)
            .collect();
        pids.sort_unstable();
        pids.dedup();
        return Ok(pids);
    }
    Err("监听表持续变化，无法核验".into())
}

struct Service {
    child: Child,
    identity: ServiceRef,
}

impl Service {
    fn spawn(root: &Path, id: &str) -> PResult<Self> {
        let mut child = Command::new(std::env::current_exe().map_err(err)?)
            .arg("--custodian-fixture-listener")
            .arg(marker_key(root, id))
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(err)?;
        let stdout = child.stdout.take().ok_or("子进程握手失败")?;
        let (tx, rx) = mpsc::sync_channel(1);
        thread::spawn(move || {
            let mut line = String::new();
            let result = BufReader::new(stdout)
                .read_line(&mut line)
                .map_err(err)
                .and_then(|_| line.trim().parse::<u16>().map_err(err));
            let _ = tx.send(result);
        });
        let port = rx.recv_timeout(Duration::from_secs(5)).map_err(err)??;
        let handle = child.as_raw_handle();
        let owner = user_sid(handle)?;
        if owner != user_sid(unsafe { GetCurrentProcess() })? {
            return Err("样例服务用户不匹配".into());
        }
        let identity = ServiceRef {
            id: id.into(),
            pid: child.id(),
            started: creation(handle)?,
            port,
            owner,
            private: Value::Null,
        };
        let service = Self { child, identity };
        if service.inspect()?["verified"] != true {
            return Err("样例监听进程无法独立核验".into());
        }
        Ok(service)
    }

    fn matches(&self, candidate: &ServiceRef) -> bool {
        let ours = &self.identity;
        ours.id == candidate.id
            && ours.started == candidate.started
            && ours.pid == candidate.pid
            && ours.owner == candidate.owner
            && ours.port == candidate.port
    }
    fn inspect(&self) -> PResult<Value> {
        let handle = self.child.as_raw_handle();
        let id = &self.identity;
        let alive = match unsafe { WaitForSingleObject(handle, 0) } {
            WAIT_OBJECT_0 => false,
            WAIT_TIMEOUT => true,
            _ => return Err(sys_err()),
        };
        let same_start = creation(handle)? == id.started;
        let same_owner = if alive {
            user_sid(handle)? == id.owner && user_sid(unsafe { GetCurrentProcess() })? == id.owner
        } else {
            false
        };
        let owners = listener_owners(id.port)?;
        let size = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        let mut memory = PROCESS_MEMORY_COUNTERS {
            cb: size,
            ..Default::default()
        };
        let has_sample =
            alive && unsafe { K32GetProcessMemoryInfo(handle, &mut memory, size) } != 0;
        Ok(
            json!({"verified":alive && same_start && same_owner && owners == [id.pid], "id":id.id,
            "pid":id.pid, "started":id.started, "owner":id.owner, "port":id.port, "originalAlive":alive && same_start,
            "memoryBytes":has_sample.then_some(memory.WorkingSetSize), "memoryMetric":"WorkingSetSize",
            "listenerPids":owners,"observedMs":now_ms()}),
        )
    }
}

#[derive(Default)]
pub(super) struct Services {
    pairs: Mutex<HashMap<PathBuf, Vec<Service>>>,
}

impl Services {
    pub(super) fn start(&self, root: &Path) -> PResult<Vec<ServiceRef>> {
        let root = root.canonicalize().map_err(err)?;
        let mut pairs = self.pairs.lock().map_err(err)?;
        if let Some(pair) = pairs.get(&root) {
            return Ok(pair.iter().map(|s| s.identity.clone()).collect());
        }
        let pair = vec![
            Service::spawn(&root, "target")?,
            Service::spawn(&root, "control")?,
        ];
        let refs = pair.iter().map(|s| s.identity.clone()).collect();
        pairs.insert(root, pair);
        Ok(refs)
    }
    pub(super) fn inspect(&self, root: &Path, id: &ServiceRef) -> PResult<Value> {
        let root = root.canonicalize().map_err(err)?;
        let pairs = self.pairs.lock().map_err(err)?;
        let Some(service) = pairs
            .get(&root)
            .and_then(|p| p.iter().find(|s| s.matches(id)))
        else {
            return Ok(
                json!({"verified":false,"reason":"本进程没有该隔离服务的启动句柄","listenerPids":listener_owners(id.port)?}),
            );
        };
        service.inspect()
    }
    pub(super) fn stop(&self, root: &Path, id: &ServiceRef) -> PResult<Value> {
        if id.id != "target" {
            return Err("对照服务必须保留".into());
        }
        let root = root.canonicalize().map_err(err)?;
        let mut pairs = self.pairs.lock().map_err(err)?;
        let pair = pairs.get_mut(&root).ok_or("找不到隔离样例服务")?;
        let idx = pair
            .iter()
            .position(|s| s.matches(id))
            .ok_or("样例归属或进程身份已变化")?;
        let other = 1 - idx;
        let control_before = pair[other].inspect()?;
        let target = &mut pair[idx];
        let before = target.inspect()?;
        if before["verified"] != true {
            return Err("执行前 PID、启动时间、归属或端点发生变化".into());
        }
        let started = Instant::now();
        let handle = target.child.as_raw_handle();
        target
            .child
            .stdin
            .as_mut()
            .ok_or("正常退出通道不可用")?
            .write_all(b"stop\n")
            .map_err(err)?;
        // This handle still identifies the exact original kernel process after its PID exits.
        let wait = unsafe { WaitForSingleObject(handle, 9800) };
        let early = target.inspect().unwrap_or_else(|e| json!({"error":e}));
        let early_elapsed = started.elapsed().as_millis();
        thread::sleep(Duration::from_secs(30).saturating_sub(started.elapsed()));
        let late = target.inspect().unwrap_or_else(|e| json!({"error":e}));
        let control_after = pair[other].inspect().unwrap_or_else(|e| json!({"error":e}));
        let role = role_active(&marker_key(&root, &id.id));
        let restarted = role
            .as_ref()
            .ok()
            .map(|active| *active && late["originalAlive"] == false);
        let status = if role.is_err()
            || early.get("error").is_some()
            || late.get("error").is_some()
            || ![WAIT_TIMEOUT, WAIT_OBJECT_0].contains(&wait)
        {
            "unverifiable"
        } else if late["originalAlive"] == true {
            "still_running"
        } else if restarted == Some(true) {
            "restarted"
        } else if late["listenerPids"]
            .as_array()
            .is_some_and(|p| !p.is_empty())
        {
            "port_taken"
        } else {
            "stopped"
        };
        Ok(
            json!({"status":status,"before":before,"firstCheck":early,"firstCheckMs":early_elapsed,
            "lateCheck":late,"lateCheckMs":started.elapsed().as_millis(), "controlBefore":control_before,
            "controlAfter":control_after,"restarted":restarted,"roleProbeError":role.err(),"processExitedWithin10s":wait==WAIT_OBJECT_0 && early_elapsed<=10000,
            "method":"inherited pipe / GetProcessTimes / GetTokenInformation / GetExtendedTcpTable"}),
        )
    }
}
