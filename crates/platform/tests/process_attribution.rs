//! Process attribution edge cases against real processes: identity guard, detached and exited children.
//! Fixture agents are locally compiled sleepers named `claude`; no real agent is touched.
#![cfg(target_os = "macos")]
use custodian_engine::Platform;
use custodian_platform::NativePlatform;
use std::{path::{Path, PathBuf}, process::{Child, Command}, time::Duration};

extern "C" {
    fn custodian_mac_listeners(pid: i32, seconds: u64, micros: u64, ports: *mut u16, capacity: i32) -> i32;
}

fn fixture(dir: &Path, name: &str) -> PathBuf {
    let folder = dir.join(name);
    std::fs::create_dir_all(&folder).unwrap();
    let exe = folder.join("claude");
    // Use the native toolchain just like the footprint fixture. A relocated
    // system binary is not a reliable executable on every macOS runner.
    let source = folder.join("sleeper.c");
    std::fs::write(&source, "#include <unistd.h>\nint main(void) { sleep(30); return 0; }\n").unwrap();
    assert!(Command::new("cc").arg(source).arg("-o").arg(&exe).status().unwrap().success());
    exe
}
fn temp() -> PathBuf {
    use std::sync::atomic::{AtomicUsize, Ordering};
    // Parallel tests can receive the same clock reading. Never share a cleanup root.
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    loop {
        let name = format!("custodian-attr-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
        let path = std::env::temp_dir().join(name);
        match std::fs::create_dir(&path) {
            Ok(()) => return path,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => panic!("create isolated attribution fixture: {e}"),
        }
    }
}
fn readings() -> Vec<custodian_engine::ProcessReading> {
    NativePlatform::default().session_processes(&[], &["Claude Code".to_owned()]).unwrap()
}
fn find(pid: u32) -> Option<custodian_engine::ProcessReading> {
    readings().into_iter().find(|r| r.pid == pid)
}

#[test]
fn a_pid_with_a_different_start_time_is_refused() {
    let dir = temp();
    let mut child: Child = Command::new(fixture(&dir, "a")).spawn().unwrap();
    std::thread::sleep(Duration::from_millis(300));
    let r = find(child.id()).expect("fixture agent is sampled");
    let started = r.started_micros.expect("start time is recorded");
    let (s, m) = (started / 1_000_000, started % 1_000_000);
    let mut ports = [0u16; 8];
    let mut call = |s, m| unsafe { custodian_mac_listeners(child.id() as i32, s, m, ports.as_mut_ptr(), 8) };
    assert_eq!(call(s, m), 0, "same process: no listeners");
    assert_eq!(call(s, m + 1), -1, "reused PID with another start time is discarded");
    assert_eq!(call(s + 1, m), -1);
    child.kill().unwrap();
    child.wait().unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_detached_child_is_still_attributed_once_and_disappears_when_it_exits() {
    let dir = temp();
    let exe = fixture(&dir, "b");
    // The shell exits at once, so the agent is reparented to launchd (detached from its launcher).
    let out = Command::new("/bin/sh")
        .arg("-c")
        .arg("\"$1\" >/dev/null 2>&1 & echo $!")
        .arg("fixture")
        .arg(exe)
        .output()
        .unwrap();
    let pid: u32 = String::from_utf8_lossy(&out.stdout).trim().parse().unwrap();
    std::thread::sleep(Duration::from_millis(300));
    let seen = readings();
    assert_eq!(seen.iter().filter(|r| r.pid == pid).count(), 1, "attributed exactly once");
    assert!(seen.iter().any(|r| r.pid == pid && r.agent.as_deref() == Some("Claude Code")));
    assert!(Command::new("kill").arg(pid.to_string()).status().unwrap().success());
    std::thread::sleep(Duration::from_millis(300));
    assert!(find(pid).is_none(), "an exited process is not reported");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn two_concurrent_agents_are_two_readings_not_one_shared_session() {
    let dir = temp();
    let mut kids: Vec<Child> = ["c", "d"].iter().map(|n| Command::new(fixture(&dir, n)).spawn().unwrap()).collect();
    std::thread::sleep(Duration::from_millis(300));
    let seen = readings();
    let pids: Vec<u32> = kids.iter().map(Child::id).collect();
    assert_eq!(seen.iter().filter(|r| pids.contains(&r.pid)).count(), 2);
    for k in &mut kids {
        k.kill().unwrap();
        k.wait().unwrap();
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// Resident size misses compressed pages and counts shared ones; the OS footprint is what Activity
/// Monitor shows. The sampler must report it, agreeing with the system `footprint` tool.
#[test]
fn footprint_agrees_with_the_system_tool() {
    let dir = temp();
    let source = dir.join("hog.c");
    std::fs::write(&source, "#include <stdlib.h>\n#include <string.h>\n#include <unistd.h>\nint main(){size_t n=300u<<20;char*p=malloc(n);memset(p,7,n);sleep(30);return p[0];}").unwrap();
    std::fs::create_dir_all(dir.join("hog")).unwrap();
    let exe = dir.join("hog/claude");
    assert!(Command::new("cc").arg(&source).arg("-o").arg(&exe).status().unwrap().success());
    let mut child = Command::new(&exe).spawn().unwrap();
    std::thread::sleep(Duration::from_millis(1500));
    let reading = find(child.id()).expect("sampled");
    let tool = Command::new("footprint").arg("-p").arg(child.id().to_string()).output().unwrap();
    let text = String::from_utf8_lossy(&tool.stdout).into_owned();
    let mib: f64 = text.split("Footprint:").nth(1).and_then(|t| t.split_whitespace().next()).and_then(|v| v.parse().ok()).expect("footprint output");
    child.kill().unwrap();
    child.wait().unwrap();
    std::fs::remove_dir_all(dir).unwrap();
    let ours = reading.footprint_bytes.expect("footprint is reported") as f64 / 1_048_576.0;
    assert!(ours > 280.0, "footprint {ours} MiB");
    assert!((ours - mib).abs() <= mib * 0.1 + 2.0, "ours {ours} MiB vs footprint tool {mib} MiB");
}
