use super::*;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    io::BufWriter,
    os::windows::process::CommandExt,
    process::Command,
    ptr,
    sync::mpsc,
    time::Duration,
};
use std::{fs::File, sync::atomic::Ordering};
use windows_sys::Win32::System::Performance::*;
const INTERVAL: Duration = Duration::from_millis(200);
const STABLE: usize = 15;
const CMD: &str = r#"
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = New-Object System.Text.UTF8Encoding($false)
$os = Get-CimInstance Win32_OperatingSystem
$pc = Get-CimInstance Win32_ComputerSystem
$cpu = Get-CimInstance Win32_Processor | Select-Object -First 1
$disk = Get-Partition -DriveLetter $env:CUSTODIAN_SAMPLE_DRIVE | Get-Disk
$volume = Get-Volume -DriveLetter $env:CUSTODIAN_SAMPLE_DRIVE
$media = @(Get-PhysicalDisk -ErrorAction SilentlyContinue | Where-Object { $_.DeviceId -eq $disk.Number } | Select-Object -Expand MediaType)
[pscustomobject]@{os=$os.Caption;build=$os.BuildNumber;hardware=$pc.Model;cpu=$cpu.Name;ramBytes=$pc.TotalPhysicalMemory;storage=$disk.FriendlyName;bus=$disk.BusType.ToString();media=$media;filesystem=$volume.FileSystem;drive=$volume.DriveLetter.ToString();appSha256=(Get-FileHash -LiteralPath $env:CUSTODIAN_APP_EXE).Hash} | ConvertTo-Json -Compress
"#;
pub fn environment(run: &Path) -> Result<Value> {
    let path = run.to_str().ok_or("测试卷路径不可读")?;
    let drive = path
        .strip_prefix(r"\\?\")
        .unwrap_or(path)
        .chars()
        .next()
        .ok_or("缺少驱动器")?;
    let p = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", CMD])
        .creation_flags(0x08000000)
        .env("CUSTODIAN_SAMPLE_DRIVE", drive.to_string())
        .env("CUSTODIAN_APP_EXE", std::env::current_exe().map_err(err)?)
        .output()
        .map_err(err)?;
    if !p.status.success() {
        return Err(format!(
            "读取测试卷或硬件信息失败：{}",
            String::from_utf8_lossy(&p.stderr)
        ));
    }
    let env: Value = serde_json::from_slice(&p.stdout).map_err(err)?;
    if env["filesystem"] != "NTFS" {
        return Err("M1 性能验收需要 NTFS 测试卷".into());
    }
    Ok(env)
}

struct Query {
    handle: PDH_HQUERY,
    counters: Vec<PDH_HCOUNTER>,
    webviews: HashSet<(u64, u64)>,
}
impl Drop for Query {
    fn drop(&mut self) {
        unsafe {
            PdhCloseQuery(self.handle);
        }
    }
}
fn check(status: u32) -> Result<()> {
    if status == 0 {
        Ok(())
    } else {
        Err(format!("PDH 错误 0x{status:08x}"))
    }
}
impl Query {
    fn new() -> Result<Self> {
        let mut handle = ptr::null_mut();
        unsafe { check(PdhOpenQueryW(ptr::null(), 0, &mut handle))? }
        let mut query = Self {
            handle,
            counters: Vec::new(),
            webviews: HashSet::new(),
        };
        for field in [
            "ID Process",
            "Creating Process ID",
            "Working Set - Private",
            "Elapsed Time",
        ] {
            let path: Vec<_> = format!(r"\Process(*)\{field}")
                .encode_utf16()
                .chain(Some(0))
                .collect();
            let mut counter = ptr::null_mut();
            unsafe {
                check(PdhAddEnglishCounterW(
                    handle,
                    path.as_ptr(),
                    0,
                    &mut counter,
                ))?
            }
            query.counters.push(counter);
        }
        Ok(query)
    }
    fn values(&self, index: usize) -> Result<HashMap<(String, usize), u64>> {
        let counter = self.counters[index];
        let (mut bytes, mut count) = (0, 0);
        unsafe {
            let s = PdhGetRawCounterArrayW(counter, &mut bytes, &mut count, ptr::null_mut());
            if s != PDH_MORE_DATA {
                check(s)?;
                return Err("PDH 返回了空计数器".into());
            }
            // Counter array contains pointers into this caller-owned and aligned buffer.
            let mut buffer = vec![0u64; (bytes as usize).div_ceil(8)];
            let items = buffer.as_mut_ptr().cast::<PDH_RAW_COUNTER_ITEM_W>();
            check(PdhGetRawCounterArrayW(
                counter, &mut bytes, &mut count, items,
            ))?;
            let mut values = HashMap::new();
            let mut occurrences = HashMap::new();
            for item in std::slice::from_raw_parts(items, count as usize) {
                if item.szName.is_null() {
                    continue;
                }
                let len = (0..).take_while(|&n| *item.szName.add(n) != 0).count();
                let name = String::from_utf16_lossy(std::slice::from_raw_parts(item.szName, len));
                let occurrence = occurrences.entry(name.clone()).or_insert(0usize);
                let key = (name, *occurrence);
                *occurrence += 1;
                if item.RawValue.CStatus <= 1 {
                    if let Ok(v) = u64::try_from(item.RawValue.FirstValue) {
                        values.insert(key, v);
                    }
                }
            }
            Ok(values)
        }
    }
    fn sample(&mut self) -> Result<(Value, u64, bool)> {
        let mut timestamp = 0;
        unsafe { check(PdhCollectQueryDataWithTime(self.handle, &mut timestamp))? }
        let ids = self.values(0)?;
        let parents = self.values(1)?;
        let sizes = self.values(2)?;
        let starts = self.values(3)?;
        let root = u64::from(std::process::id());
        let mut tree = HashSet::from([root]);
        loop {
            let old = tree.len();
            for (name, pid) in &ids {
                if name
                    .0
                    .split('#')
                    .next()
                    .unwrap_or("")
                    .eq_ignore_ascii_case("msedgewebview2")
                    && (parents
                        .get(name)
                        .is_some_and(|parent| tree.contains(parent))
                        || starts
                            .get(name)
                            .is_some_and(|birth| self.webviews.contains(&(*pid, *birth))))
                {
                    tree.insert(*pid);
                }
            }
            if tree.len() == old {
                break;
            }
        }
        let mut rows = Vec::new();
        let mut total = 0;
        let mut current_webviews = HashSet::new();
        for (name, pid) in ids.iter().filter(|(_, p)| tree.contains(p)) {
            let bytes = sizes.get(name).ok_or("缺少专用工作集计数器")?;
            let birth = starts.get(name).ok_or("缺少进程创建计数器")?;
            if *pid != root {
                current_webviews.insert((*pid, *birth));
            }
            total += *bytes;
            rows.push(json!({"pid":pid,"parentPid":parents.get(name),"instance":name.0,"instanceOccurrence":name.1,"birthCounter":birth,"role":if *pid==root{"desktop + Rust background (one process)"}else{"WebView2"},"privateWorkingSetBytes":bytes}));
        }
        if rows.len() != tree.len() {
            return Err("进程树采样不完整".into());
        }
        self.webviews = current_webviews;
        rows.sort_by_key(|r| r["pid"].as_u64());
        Ok((
            json!({"pdhFiletime100ns":timestamp,"atMs":now(),"processes":rows,"totalBytes":total}),
            total,
            tree.len() > 1,
        ))
    }
}

pub struct Sampler {
    phase: Arc<Mutex<&'static str>>,
    cancel: Arc<AtomicBool>,
    join: Option<thread::JoinHandle<Result<Value>>>,
}
impl Drop for Sampler {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release)
    }
}
impl Sampler {
    pub fn start(run: &Path, window: Arc<AtomicBool>) -> Result<Self> {
        let phase = Arc::new(Mutex::new("between"));
        let cancel = Arc::new(AtomicBool::new(false));
        let (p, c) = (phase.clone(), cancel.clone());
        let file = File::create_new(run.join("working-sets.jsonl")).map_err(err)?;
        let (tx, rx) = mpsc::sync_channel(1);
        let join = thread::spawn(move || {
            let mut query = Query::new()?;
            query.sample()?;
            tx.send(()).map_err(err)?;
            let mut writer = BufWriter::new(file);
            let mut peaks: HashMap<&str, Value> = HashMap::new();
            let mut idle = VecDeque::new();
            let mut since_closed = None;
            let mut close_wait = None;
            let mut previous_at = None;
            while !c.load(Ordering::Acquire) {
                let start = Instant::now();
                let current = *p.lock().unwrap();
                let open = window.load(Ordering::Acquire);
                let (mut row, total, has_webview) = query.sample()?;
                let still_open = window.load(Ordering::Acquire);
                if current == *p.lock().unwrap() && open == still_open {
                    row["phase"] = json!(current);
                    row["windowOpen"] = json!(open);
                    row["intervalMs"] =
                        json!(previous_at.map(|t| start.duration_since(t).as_millis()));
                    serde_json::to_writer(&mut writer, &row).map_err(err)?;
                    writeln!(writer).map_err(err)?;
                    writer.flush().map_err(err)?;
                    previous_at = Some(start);
                    if matches!(current, "first" | "rescan") && open && has_webview {
                        if peaks
                            .get(current)
                            .and_then(|v| v["totalBytes"].as_u64())
                            .unwrap_or(0)
                            < total
                        {
                            peaks.insert(current, row.clone());
                        }
                    }
                    if current == "idle" {
                        if close_wait.get_or_insert(start).elapsed() > Duration::from_secs(900) {
                            return Err("等待关窗稳定样本超时".into());
                        }
                        if open {
                            since_closed = None;
                            idle.clear()
                        } else if since_closed.get_or_insert(start).elapsed()
                            >= Duration::from_secs(10)
                        {
                            idle.push_back(total);
                            if idle.len() > STABLE {
                                idle.pop_front();
                            }
                            if idle.len() == STABLE {
                                let mut sorted: Vec<u64> = idle.iter().copied().collect();
                                sorted.sort_unstable();
                                let median = sorted[STABLE / 2];
                                if sorted[STABLE - 1] - sorted[0] <= (median / 20).max(1 << 20) {
                                    if peaks.len() != 2 {
                                        return Err(
                                            "扫描期间专用工作集采样不足。原始时点已留存，请重测"
                                                .into(),
                                        );
                                    }
                                    return Ok(
                                        json!({"firstPeak":peaks["first"],"rescanPeak":peaks["rescan"],
                                        "scanPeakBytes":peaks.values().filter_map(|x|x["totalBytes"].as_u64()).max(),
                                        "idleMedianBytes":median,"lastIdleSample":row,"idleSamplesBytes":idle,
                                        "requestedIntervalMs":INTERVAL.as_millis(),"metric":"PDH Process(*) Working Set - Private, bytes; totals from one PDH query timestamp",
                                        "stability":"window destroyed >=10s then 15 samples, range <= max(1MiB,5% of median)"}),
                                    );
                                }
                            }
                        }
                    }
                }
                thread::sleep(INTERVAL.saturating_sub(start.elapsed()));
            }
            Err("采样已结束".into())
        });
        if rx.recv().is_err() {
            return Err(join
                .join()
                .ok()
                .and_then(|r| r.err())
                .unwrap_or_else(|| "采样器启动失败".into()));
        }
        Ok(Self {
            phase,
            cancel,
            join: Some(join),
        })
    }
    pub fn phase(&self, p: &'static str) {
        *self.phase.lock().unwrap() = p
    }
    pub fn finish(mut self) -> Result<Value> {
        self.phase("idle");
        self.join
            .take()
            .unwrap()
            .join()
            .map_err(|_| "采样线程退出".to_string())?
    }
}
