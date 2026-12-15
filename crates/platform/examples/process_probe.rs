//! Repeatable probe for the macOS process sampler. Prints one JSON line per iteration.
//! usage: process_probe [iterations] [scope,comma,separated]
use custodian_engine::Platform;
use custodian_platform::NativePlatform;
use std::time::Instant;

fn cpu_micros() -> u64 {
    let mut u: libc::rusage = unsafe { std::mem::zeroed() };
    unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut u) };
    let t = |v: libc::timeval| v.tv_sec as u64 * 1_000_000 + v.tv_usec as u64;
    t(u.ru_utime) + t(u.ru_stime)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let n: usize = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(20);
    let scope: Vec<String> = args
        .get(2)
        .map(|s| s.split(',').map(str::to_owned).collect())
        .unwrap_or_else(|| vec!["Codex".into(), "Claude Code".into()]);
    let platform = NativePlatform::default();
    for i in 0..n {
        let (c0, t0) = (cpu_micros(), Instant::now());
        let result = platform.session_processes(&[], &scope);
        let (wall, cpu) = (t0.elapsed().as_micros(), cpu_micros() - c0);
        let footprint: u64 = result.as_ref().map_or(0, |r| r.iter().filter_map(|x| x.footprint_bytes).sum());
        let (readings, agents, rss, pids) = match &result {
            Ok(r) => {
                let mut p: Vec<u32> = r.iter().map(|x| x.pid).collect();
                p.sort();
                (
                    r.len(),
                    r.iter().filter(|x| x.agent.is_some()).count(),
                    r.iter().map(|x| x.rss_bytes).sum::<u64>(),
                    p,
                )
            }
            Err(_) => (0, 0, 0, vec![]),
        };
        println!(
            "{{\"i\":{i},\"wall_us\":{wall},\"cpu_us\":{cpu},\"ok\":{},\"readings\":{readings},\"agents\":{agents},\"rss\":{rss},\"footprint\":{footprint},\"agent_pids\":{}}}",
            result.is_ok(),
            serde_json::to_string(&pids).unwrap()
        );
    }
}
