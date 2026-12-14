//! The only stop capability is a child's inherited pipe in this process.
//! SQLite rows, PID, matching names and matching endpoints cannot reconstruct it.
use custodian_engine::{PResult, ServiceRef};
use serde_json::{json, Value};
use std::{
    io::{self, BufRead, BufReader, Write},
    net::TcpListener,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{mpsc, Mutex},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

fn error(e: impl std::fmt::Display) -> String {
    e.to_string()
}

pub(super) fn run_listener() -> io::Result<()> {
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    writeln!(io::stdout().lock(), "{}", listener.local_addr()?.port())?;
    io::stdout().flush()?;
    let mut command = String::new();
    io::stdin().lock().read_line(&mut command)?;
    if command.is_empty() || command == "stop\n" {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid command",
        ))
    }
}

fn task(pid: u32) -> PResult<(String, String, u64)> {
    let mut out = std::mem::MaybeUninit::<libc::proc_taskallinfo>::uninit();
    let size = std::mem::size_of::<libc::proc_taskallinfo>() as i32;
    // SAFETY: uninitialized output of the requested flavor and exact size.
    let n = unsafe {
        libc::proc_pidinfo(
            pid as i32,
            libc::PROC_PIDTASKALLINFO,
            0,
            out.as_mut_ptr().cast(),
            size,
        )
    };
    if n != size {
        return Err("无法核实隔离进程".into());
    }
    // SAFETY: libproc filled the entire struct, geteuid has no preconditions.
    let (out, uid) = unsafe { (out.assume_init(), libc::geteuid()) };
    let b = out.pbsd;
    if b.pbi_pid != pid || b.pbi_ppid != std::process::id() || b.pbi_uid != uid {
        return Err("隔离进程身份或所有者已变化".into());
    }
    Ok((
        format!("{}.{:06}", b.pbi_start_tvsec, b.pbi_start_tvusec),
        uid.to_string(),
        out.ptinfo.pti_resident_size,
    ))
}

fn endpoints(port: u16) -> PResult<(Vec<u32>, bool)> {
    let out = Command::new("/usr/sbin/lsof")
        .env_clear()
        .args([
            "-nP",
            "-a",
            &format!("-iTCP:{port}"),
            "-sTCP:LISTEN",
            "-Fpn",
        ])
        .output()
        .map_err(error)?;
    if !out.stderr.is_empty() {
        return Err("监听端点观察不完整".into());
    }
    if out.status.code() == Some(1) && out.stdout.is_empty() {
        return Ok((vec![], false));
    }
    if !out.status.success() {
        return Err("无法确认监听状态".into());
    }
    let mut pids = vec![];
    let mut addresses = vec![];
    let body = std::str::from_utf8(&out.stdout).map_err(error)?;
    for line in body.lines() {
        if let Some(pid) = line.strip_prefix('p') {
            pids.push(pid.parse().map_err(error)?)
        }
        if let Some(name) = line.strip_prefix('n') {
            addresses.push(name)
        }
    }
    if pids.is_empty() || addresses.is_empty() {
        return Err("监听结果格式不明确".into());
    }
    Ok((pids, addresses == [format!("127.0.0.1:{port}")]))
}

struct Service {
    child: Child,
    id: ServiceRef,
}
impl Drop for Service {
    fn drop(&mut self) {
        // EOF requests a clean exit even when startup or inspection failed.
        drop(self.child.stdin.take());
        let _ = self.child.wait();
    }
}
impl Service {
    fn launch(root: &Path, role: &str) -> PResult<Self> {
        let child = Command::new(std::env::current_exe().map_err(error)?)
            .arg("--custodian-fixture-listener")
            .current_dir(root)
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(error)?;
        let mut s = Self {
            id: ServiceRef {
                id: role.into(),
                pid: child.id(),
                port: 0,
                started: String::new(),
                owner: String::new(),
                private: Value::Null,
            },
            child,
        };
        let stdout = s.child.stdout.take().ok_or("缺少隔离服务握手通道")?;
        let (tx, rx) = mpsc::sync_channel(1);
        thread::spawn(move || {
            let mut line = String::new();
            let result = BufReader::new(stdout)
                .read_line(&mut line)
                .map_err(error)
                .and_then(|_| line.trim().parse::<u16>().map_err(error));
            let _ = tx.send(result);
        });
        s.id.port = rx.recv_timeout(Duration::from_secs(5)).map_err(error)??;
        (s.id.started, s.id.owner, _) = task(s.id.pid)?;
        if s.inspect()?["verified"] != true {
            return Err("隔离端点无法复核".into());
        }
        Ok(s)
    }
    fn matches(&self, id: &ServiceRef) -> bool {
        let a = &self.id;
        a.id == id.id
            && a.pid == id.pid
            && a.port == id.port
            && a.owner == id.owner
            && a.started == id.started
    }
    fn inspect(&mut self) -> PResult<Value> {
        let id = &self.id;
        let (owners, local) = endpoints(id.port)?;
        let alive = self.child.try_wait().map_err(error)?.is_none();
        let mut memory = None;
        if alive {
            let (start, owner, rss) = task(id.pid)?;
            if start != id.started || owner != id.owner {
                return Err("启动时间或所有者不符".into());
            }
            memory = Some(rss);
        }
        Ok(
            json!({"verified":alive && local && owners==[id.pid],"pid":id.pid,"owner":id.owner,"started":id.started,
            "originalAlive":alive,"port":id.port,"listenerPids":owners,"loopback":local,"memoryBytes":memory,
            "memoryMetric":"resident size","observedMs":SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis()}),
        )
    }
}

#[derive(Default)]
pub(super) struct Services {
    pair: Mutex<Option<(PathBuf, [Service; 2])>>,
}
impl Services {
    pub(super) fn start(&self, root: &Path) -> PResult<Vec<ServiceRef>> {
        let root = root.canonicalize().map_err(error)?;
        let mut slot = self.pair.lock().map_err(error)?;
        if slot.is_some() {
            return Err("已有隔离服务登记".into());
        }
        let pair = [
            Service::launch(&root, "target")?,
            Service::launch(&root, "control")?,
        ];
        let refs = pair.iter().map(|s| s.id.clone()).collect();
        *slot = Some((root, pair));
        Ok(refs)
    }
    pub(super) fn inspect(&self, root: &Path, id: &ServiceRef) -> PResult<Value> {
        let root = root.canonicalize().map_err(error)?;
        let mut slot = self.pair.lock().map_err(error)?;
        match slot
            .as_mut()
            .filter(|(p, _)| *p == root)
            .and_then(|(_, pair)| pair.iter_mut().find(|s| s.matches(id)))
        {
            Some(s) => s.inspect(),
            None => Ok(json!({"verified":false,"reason":"本进程未持有对应隔离服务的启动句柄"})),
        }
    }
    pub(super) fn stop(&self, root: &Path, id: &ServiceRef) -> PResult<Value> {
        let root = root.canonicalize().map_err(error)?;
        let mut slot = self.pair.lock().map_err(error)?;
        let (_, [target, control]) = slot
            .as_mut()
            .filter(|(p, _)| *p == root)
            .ok_or("隔离目录未登记")?;
        if id.id != "target" || !target.matches(id) {
            return Err("目标身份不匹配".into());
        }
        let other = control.inspect()?;
        let before = target.inspect()?;
        if before["verified"] != true || other["verified"] != true {
            return Err("服务身份或监听端点已变化".into());
        }
        let start = Instant::now();
        target
            .child
            .stdin
            .as_mut()
            .ok_or("缺少专用管道")?
            .write_all(b"stop\n")
            .map_err(error)?;
        while start.elapsed() < Duration::from_millis(9500)
            && target.child.try_wait().map_err(error)?.is_none()
        {
            thread::sleep(Duration::from_millis(25));
        }
        let early = target.inspect().unwrap_or_else(|e| json!({"error":e}));
        let elapsed = start.elapsed().as_millis();
        thread::sleep(Duration::from_secs(30).saturating_sub(start.elapsed()));
        let late = target.inspect().unwrap_or_else(|e| json!({"error":e}));
        let after = control.inspect().unwrap_or_else(|e| json!({"error":e}));
        let status = if early.get("error").is_some()
            || late.get("error").is_some()
            || after["verified"] != true
        {
            "unverifiable"
        } else if late["originalAlive"] == true {
            "still_running"
        } else if late["listenerPids"] != json!([])
            || (early["originalAlive"] == false && early["listenerPids"] != json!([]))
        {
            "port_taken"
        } else {
            "stopped"
        };
        Ok(
            json!({"status":status,"before":before,"firstCheck":early,"firstCheckMs":elapsed,"lateCheck":late,
            "lateCheckMs":start.elapsed().as_millis(),"controlBefore":other,"controlAfter":after,
            "processExitedWithin10s":early["originalAlive"]==false && elapsed<=10000,
            "method":"inherited pipe / libproc / lsof"}),
        )
    }
}
