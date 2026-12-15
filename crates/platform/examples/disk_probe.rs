//! Prints the engine's project inventory (top-level items, allocated bytes) as one JSON line per root.
//! usage: disk_probe ROOT...
use custodian_engine::Engine;
use custodian_platform::NativePlatform;
use std::{path::Path, sync::Arc, time::Instant};

fn main() {
    let dir = std::env::temp_dir().join(format!("custodian-disk-{}", std::process::id()));
    let mut e = Engine::open(&dir, Arc::new(NativePlatform::default())).unwrap();
    for root in std::env::args().skip(1) {
        let t = Instant::now();
        let out = match e.project_inventory(root.clone()) {
            Ok(v) => serde_json::json!({"root":root,"ms":t.elapsed().as_millis() as u64,"bytes":v["bytes"],"items":v["items"],"warnings":v["warnings"]}),
            Err(err) => serde_json::json!({"root":root,"error":err}),
        };
        println!("{out}");
    }
    let _ = std::fs::remove_dir_all(&dir);
    let _ = Path::new("");
}
