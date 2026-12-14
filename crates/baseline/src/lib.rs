//! A desktop-initiated two-pass scan. Sample files and evidence live in separate directories.
use serde_json::{json, Value};
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{atomic::AtomicBool, Arc, Mutex},
    thread,
    time::{Instant, SystemTime, UNIX_EPOCH},
};
#[cfg(windows)]
mod windows;
pub type Result<T> = std::result::Result<T, String>;
const GROUPS: u32 = 100;
const PER_GROUP: u32 = 1000;
pub(crate) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

#[derive(Clone)]
pub struct Baseline {
    base: PathBuf,
    state: Arc<Mutex<Value>>,
    pub window_open: Arc<AtomicBool>,
}
impl Baseline {
    pub fn open(data: &Path) -> Self {
        let base = data.join("baselines");
        let latest = fs::read_dir(&base)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let dir=entry.path();
                if !entry.file_type().ok()?.is_dir() || uuid::Uuid::parse_str(&entry.file_name().to_string_lossy()).is_err(){return None}
                let created=entry.metadata().ok()?.created().ok()?;
                Some((created,dir))
            })
            .max_by_key(|(time, _)| *time)
            .map(|(_, dir)| {
                fs::read(dir.join("report.json")).ok().and_then(|raw|serde_json::from_slice(&raw).ok()).unwrap_or_else(||json!({
                    "status":"error","evidence":{"runDirectory":dir,"error":"上次测量未留下完整报告","partialEvidence":dir.join("scans.json")}
                }))
            });
        Self {
            base,
            state: Arc::new(Mutex::new(
                latest.unwrap_or_else(|| json!({"status":"idle","evidence":{}})),
            )),
            window_open: Arc::new(AtomicBool::new(true)),
        }
    }
    pub fn state(&self) -> Value {
        self.state.lock().unwrap().clone()
    }
    fn publish(&self, run: &Path, status: &str, evidence: Value) -> Result<()> {
        let s = json!({"status":status,"evidence":evidence});
        // Only terminal reports are loaded after a full application restart.
        if matches!(status, "complete" | "error") {
            let tmp = run.join("report.tmp");
            fs::write(&tmp, serde_json::to_vec_pretty(&s).map_err(err)?).map_err(err)?;
            fs::rename(tmp, run.join("report.json")).map_err(err)?;
        }
        *self.state.lock().unwrap() = s;
        Ok(())
    }
    pub fn prepare(&self) -> Result<()> {
        let mut s = self.state.lock().unwrap();
        if matches!(
            s["status"].as_str(),
            Some("preparing" | "scanning" | "awaiting_close" | "ready")
        ) {
            return Err("已有样本或测量正在进行".into());
        }
        let run = self.base.join(uuid::Uuid::new_v4().to_string());
        fs::create_dir_all(&self.base).map_err(err)?;
        fs::create_dir(&run).map_err(err)?;
        *s = json!({"status":"preparing","evidence":{"runDirectory":run}});
        let this = self.clone();
        thread::spawn(
            move || match prepare_corpus(&run.join("corpus"), GROUPS, PER_GROUP) {
                Ok(()) => {
                    let _ = this.publish(
                        &run,
                        "ready",
                        json!({"runDirectory":run,"fileCount":GROUPS*PER_GROUP,"bytesPerFile":32}),
                    );
                }
                Err(e) => this.fail(&run, e.to_string()),
            },
        );
        Ok(())
    }
    fn fail(&self, run: &Path, message: String) {
        let e =
            json!({"runDirectory":run,"error":message,"partialEvidence":run.join("scans.json")});
        if self.publish(run, "error", e.clone()).is_err() {
            *self.state.lock().unwrap() = json!({"status":"error","evidence":e});
        }
    }
    pub fn start(&self) -> Result<()> {
        let mut state = self.state.lock().unwrap();
        if state["status"] != "ready" {
            return Err("请先准备十万份测试文件".into());
        }
        let run = PathBuf::from(
            state["evidence"]["runDirectory"]
                .as_str()
                .ok_or("缺少样例目录")?,
        );
        state["status"] = json!("scanning");
        let this = self.clone();
        thread::spawn(move || {
            if let Err(e) = this.measure(&run) {
                this.fail(&run, e)
            }
        });
        Ok(())
    }
    fn measure(&self, run: &Path) -> Result<()> {
        #[cfg(windows)]
        let environment_result = windows::environment(run);
        #[cfg(windows)]
        let environment = environment_result
            .as_ref()
            .cloned()
            .unwrap_or_else(|e| json!({"error":e}));
        #[cfg(not(windows))]
        let environment =
            json!({"os":std::env::consts::OS,"arch":std::env::consts::ARCH,"memoryMetric":null});
        let mut evidence = json!({"runDirectory":run,"fileCount":GROUPS*PER_GROUP,
            "bytesPerFile":32,"appVersion":env!("CARGO_PKG_VERSION"),"debugBuild":cfg!(debug_assertions),
            "method":"metadata traversal; relative path, size, modification time fingerprint; same newly prepared corpus, OS cache retained",
            "environment":environment,"startedMs":now()});
        #[cfg(windows)]
        let sampler = windows::Sampler::start(run, self.window_open.clone());
        let mut scans = Vec::new();
        for phase in ["first", "rescan"] {
            #[cfg(windows)]
            if let Ok(sampler) = &sampler {
                sampler.phase(phase);
            }
            let mut result = scan_corpus(&run.join("corpus"), u64::from(GROUPS * PER_GROUP))?;
            result["phase"] = json!(phase);
            scans.push(result);
            #[cfg(windows)]
            if let Ok(sampler) = &sampler {
                sampler.phase("between");
            }
        }
        if scans[0]["fingerprint"] != scans[1]["fingerprint"] {
            return Err("两次采样的文件元数据已改变".into());
        }
        evidence["scans"] = json!(scans);
        fs::write(
            run.join("scans.json"),
            serde_json::to_vec_pretty(&evidence).map_err(err)?,
        )
        .map_err(err)?;
        #[cfg(windows)]
        {
            let sampler = sampler?;
            self.publish(run, "awaiting_close", evidence.clone())?;
            evidence["workingSet"] = sampler.finish()?;
            if let Err(e) = environment_result {
                evidence["error"] = json!(e);
                return self.publish(run, "error", evidence);
            }
        }
        #[cfg(not(windows))]
        {
            evidence["scope"] = json!("仅本机扫描耗时；Windows 专用工作集待原生采样");
        }
        self.publish(run, "complete", evidence)
    }
}
fn prepare_corpus(root: &Path, groups: u32, per_group: u32) -> io::Result<()> {
    fs::create_dir(root)?;
    for i in 0..groups {
        let dir = root.join(format!("bucket-{i:03}"));
        fs::create_dir(&dir)?;
        for j in 0..per_group {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(dir.join(format!("{j:04}.bin")))?;
            file.write_all(&[0x43; 32])?;
        }
    }
    Ok(())
}
fn scan_corpus(root: &Path, expected: u64) -> Result<Value> {
    let wall = now();
    let start = Instant::now();
    let summary = custodian_scan::snapshot(root).map_err(err)?;
    let count = summary.count;
    let bytes = summary.bytes;
    if count != expected || bytes != expected * 32 {
        return Err(format!("样本不完整：{count} 文件，{bytes} 字节"));
    }
    Ok(
        json!({"startedMs":wall,"endedMs":now(),"elapsedMs":start.elapsed().as_secs_f64()*1000.0,
        "count":count,"bytes":bytes,"fingerprint":summary.fingerprint}),
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unchanged_and_missing_files() {
        let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        prepare_corpus(&root, 2, 4).unwrap();
        let a = scan_corpus(&root, 8).unwrap();
        assert_eq!(
            a["fingerprint"],
            scan_corpus(&root, 8).unwrap()["fingerprint"]
        );
        fs::remove_file(root.join("bucket-001/0002.bin")).unwrap();
        assert!(scan_corpus(&root, 8).is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
