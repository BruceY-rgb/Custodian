//! Times the real chain: session history scan -> process sample -> store, plus the 5 s snapshot path.
//! usage: chain_probe [iterations] [scope,comma,separated]  (uses a throwaway database; reads the real session roots read-only)
use custodian_engine::Engine;
use custodian_platform::NativePlatform;
use sha2::{Digest, Sha256};
use std::{cell::RefCell, path::Path, sync::Arc, time::Instant};

fn cpu_micros() -> u64 {
    let mut u: libc::rusage = unsafe { std::mem::zeroed() };
    unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut u) };
    let t = |v: libc::timeval| v.tv_sec as u64 * 1_000_000 + v.tv_usec as u64;
    t(u.ru_utime) + t(u.ru_stime)
}

fn main() {
    let n: usize = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(5);
    let scope: Vec<String> = std::env::args()
        .nth(2)
        .map(|s| s.split(',').map(str::to_owned).collect())
        .unwrap_or_else(|| vec!["Codex".into(), "Claude Code".into()]);
    let dir = std::env::temp_dir().join(format!("custodian-chain-{}", std::process::id()));
    let mut e = Engine::open(&dir, Arc::new(NativePlatform::default())).unwrap();
    for i in 0..n {
        let marks = RefCell::new(Vec::<(String, u128)>::new());
        let (t0, c0) = (Instant::now(), cpu_micros());
        let w = e
            .scan_workspace_checked(
                scope.clone(),
                &|| Ok(()),
                &|v| {
                    if v["stage"] == "processes" {
                        marks.borrow_mut().push(("processes_begin".into(), t0.elapsed().as_micros()));
                    }
                },
            )
            .unwrap();
        let total = t0.elapsed().as_micros();
        let cpu = cpu_micros() - c0;
        let begin = marks.borrow().first().map(|m| m.1).unwrap_or(0);
        let scan = &w["scans"][0];
        if let Some(dir) = std::env::var_os("CHAIN_DUMP") {
            std::fs::write(Path::new(&dir).join(format!("rows-{i}.json")), scan["rows"].to_string()).unwrap();
        }
        let (t1, c1) = (Instant::now(), cpu_micros());
        let _ = e.state().unwrap();
        let _ = e.history_receipts().unwrap();
        let _ = e.watch_status().unwrap();
        println!(
            "{{\"i\":{i},\"scan_total_us\":{total},\"history_us\":{begin},\"process_and_store_us\":{},\"scan_cpu_us\":{cpu},\"snapshot_us\":{},\"snapshot_cpu_us\":{},\"rows\":{},\"procs\":{},\"git_hash\":\"{}\",\"git_known\":{},\"agent_pids\":{}}}",
            total - begin,
            t1.elapsed().as_micros(),
            cpu_micros() - c1,
            scan["rows"].as_array().map_or(0, Vec::len),
            scan["processSample"]["processes"].as_array().map_or(0, Vec::len),
            hex(&Sha256::digest(git_view(&scan["rows"]))),
            scan["rows"].as_array().map_or(0, |r| r.iter().filter(|x| !x["git"].is_null()).count()),
            scan["processSample"]["processes"].as_array().into_iter().flatten().filter(|p| p["agent"].is_string()).map(|p| p["pid"].clone()).collect::<Vec<_>>().iter().map(|v| v.to_string()).collect::<Vec<_>>().join(",").pipe_list()
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
    let _ = Path::new("");
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Volatile fields (size, activity) move while sessions are live, so compare only the branch evidence.
fn git_view(rows: &serde_json::Value) -> String {
    let mut v: Vec<String> = rows
        .as_array()
        .into_iter()
        .flatten()
        .map(|r| format!("{}|{}|{}", r["sessionKey"], r["branch"], r["git"]))
        .collect();
    v.sort();
    v.join("\n")
}

trait PipeList { fn pipe_list(self) -> String; }
impl PipeList for String { fn pipe_list(self) -> String { format!("[{self}]") } }
