//! Run manually with loopback and libproc permissions on macOS.
#[cfg(not(target_os = "macos"))]
fn main() {}
#[cfg(target_os = "macos")]
fn main() {
    use custodian_engine::Platform;
    use custodian_platform::{dispatch_fixture_service, NativePlatform};
    use std::{
        fs,
        time::{SystemTime, UNIX_EPOCH},
    };
    if let Some(code) = dispatch_fixture_service() {
        std::process::exit(code)
    }
    let root = std::env::temp_dir().join(format!(
        "custodian-service-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&root).unwrap();
    let platform = NativePlatform::default();
    let services = platform.start_services(&root).unwrap();
    let (target, control) = (&services[0], &services[1]);
    assert_ne!(target.pid, control.pid);
    assert_ne!(target.port, control.port);
    assert!(platform.stop_service(&root, control).is_err());
    let mut stale = target.clone();
    stale.started.push('0');
    assert!(platform.stop_service(&root, &stale).is_err());
    assert!(NativePlatform::default()
        .stop_service(&root, target)
        .is_err());
    assert_eq!(
        platform.inspect_service(&root, control).unwrap()["verified"],
        true
    );
    println!("PASS control, stale start, absent pipe blocked");
    let result = platform.stop_service(&root, target).unwrap();
    assert_eq!(result["status"], "stopped", "{result}");
    assert_eq!(result["processExitedWithin10s"], true);
    assert_eq!(result["firstCheck"]["listenerPids"], serde_json::json!([]));
    assert_eq!(result["lateCheck"]["listenerPids"], serde_json::json!([]));
    assert!(result["lateCheckMs"].as_u64().unwrap() >= 30000);
    assert_eq!(
        platform.inspect_service(&root, control).unwrap()["verified"],
        true
    );
    println!(
        "PASS target stopped {} ms, port clear and control verified {} ms",
        result["firstCheckMs"], result["lateCheckMs"]
    );
    drop(platform);
    fs::remove_dir(&root).unwrap();
}
