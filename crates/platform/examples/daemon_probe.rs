//! Cost of one daemon tick: the 1 s scheduler pass (`run_due`) and the 60 s project-watch pass
//! (`check_watches`). usage: daemon_probe PROJECT_ROOT
use custodian_engine::Engine;
use custodian_platform::NativePlatform;
use std::{sync::Arc, time::Instant};

fn main() {
    let root = std::env::args().nth(1).expect("project root");
    let dir = std::env::temp_dir().join(format!("custodian-daemon-{}", std::process::id()));
    let mut e = Engine::open(&dir, Arc::new(NativePlatform::default())).unwrap();
    e.set_background(true).unwrap();
    e.watch_project(root).unwrap();
    let t = Instant::now();
    for _ in 0..2000 {
        e.run_due().unwrap();
    }
    let due = t.elapsed().as_micros() as f64 / 2000.0;
    println!("run_due (every 1 s):        {due:.1} us per tick");
    let t = Instant::now();
    for _ in 0..200 {
        e.check_watches().unwrap();
    }
    let watch = t.elapsed().as_micros() as f64 / 200.0;
    println!("check_watches (every 60 s): {watch:.1} us per tick");
    println!("=> duty cycle {:.5}% CPU", (due / 1e6 + watch / 60e6) * 100.0);
    let _ = std::fs::remove_dir_all(&dir);
}
