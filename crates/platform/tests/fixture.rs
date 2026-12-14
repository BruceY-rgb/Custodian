use custodian_engine::{identify, Platform};
use custodian_platform::NativePlatform;
use std::{
    fs,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

fn new_root() -> PathBuf {
    static SEQUENCE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let unique = SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let serial = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "custodian-platform-test-{}-{serial}-{unique}",
        std::process::id()
    ));
    fs::create_dir(&root).unwrap();
    root.canonicalize().unwrap()
}

#[test]
fn identity_rejects_shared_and_replaced_files() {
    let platform = NativePlatform::default();
    let root = new_root();
    let path = root.join("cache.bin");
    fs::write(&path, b"cache").unwrap();
    let original = identify(&platform, &path).unwrap();
    let linked = root.join("another-reference");
    fs::hard_link(&path, &linked).unwrap();
    assert!(platform.file_key(&path).is_err());
    fs::remove_file(&linked).unwrap();
    fs::rename(&path, root.join("retained-original")).unwrap();
    fs::write(&path, b"cache").unwrap();
    let replacement = identify(&platform, &path).unwrap();
    assert_ne!(original.key, replacement.key);
    assert_eq!(original.sha256, replacement.sha256);
    fs::remove_dir_all(&root).unwrap();
}

#[cfg(windows)]
#[test]
#[ignore = "interactive native Windows, current-user NTFS volume with Recycle Bin"]
fn shell_roundtrip_with_collision_and_retained_controls() {
    let platform = NativePlatform::default();
    let root = new_root();
    fs::create_dir(root.join("A")).unwrap();
    fs::create_dir(root.join("B")).unwrap();
    let target = root.join("A/cache.bin");
    let control = root.join("B/cache.bin");
    let keep = root.join("A/keep.txt");
    fs::write(&target, b"target").unwrap();
    fs::write(&control, b"control").unwrap();
    fs::write(&keep, b"pinned").unwrap();
    let before = identify(&platform, &target).unwrap();
    let other = identify(&platform, &control).unwrap();
    let pinned = identify(&platform, &keep).unwrap();
    assert!(platform.recycle(&root, &keep, &pinned).is_err());
    let receipt = platform.recycle(&root, &target, &before).unwrap();
    assert!(!target.exists());
    assert!(receipt.after_ms >= receipt.before_ms);
    let mut locator: serde_json::Value = serde_json::from_str(&receipt.token).unwrap();
    let physical = std::path::Path::new(locator["location"].as_str().unwrap());
    assert_eq!(identify(&platform, physical).unwrap(), before);
    assert!(locator["pidl"].as_array().is_some_and(|v| !v.is_empty()));
    assert!(matches!(
        locator["locationMethod"].as_str(),
        Some("GetFinalPathNameByHandleW" | "SIGDN_FILESYSPATH" | "SIGDN_DESKTOPABSOLUTEPARSING")
    ));
    // A correct virtual item cannot authorize an unrelated physical file.
    locator["location"] = serde_json::json!(keep);
    assert!(platform
        .restore(&root, &target, &before, &locator.to_string())
        .is_err());
    assert_eq!(identify(&platform, &keep).unwrap(), pinned);
    fs::write(&target, b"keep replacement").unwrap();
    assert!(platform
        .restore(&root, &target, &before, &receipt.token)
        .is_err());
    assert_eq!(fs::read(&target).unwrap(), b"keep replacement");
    fs::rename(&target, root.join("retained-replacement")).unwrap();
    platform
        .restore(&root, &target, &before, &receipt.token)
        .unwrap();
    assert_eq!(identify(&platform, &target).unwrap(), before);
    assert_eq!(identify(&platform, &control).unwrap(), other);
    assert_eq!(identify(&platform, &keep).unwrap(), pinned);
    fs::remove_dir_all(&root).unwrap();
}

#[cfg(target_os = "macos")]
#[test]
fn reader_is_observed_by_file_identity_and_project_directory() {
    use std::{
        io::{BufRead, BufReader},
        os::unix::fs::MetadataExt,
        process::{Command, Stdio},
    };

    let project = new_root();
    let history = project.join("rollout-file.jsonl");
    fs::write(&history, b"{}\n").unwrap();
    let meta = fs::metadata(&history).unwrap();
    let mut child = Command::new("/bin/sh")
        .args(["-c", "exec 3<rollout-file.jsonl; echo ready; read line"])
        .current_dir(&project)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut ready = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut ready)
        .unwrap();
    assert_eq!(ready.trim(), "ready");
    let row = serde_json::json!({"projectPath": project, "path": history, "fileIdentity": [meta.dev(), meta.ino()]});
    let readings = NativePlatform::default().session_processes(&[row], &["Codex".into()]);
    // The reader opens only the secondary record for this synthetic session.
    let primary = project.join("primary.jsonl");
    fs::write(&primary, b"{}\n").unwrap();
    let main = fs::metadata(&primary).unwrap();
    let pair = serde_json::json!({
        "path":primary, "fileIdentity":[main.dev(),main.ino()],
        "additionalFileIdentities":[[meta.dev(),meta.ino()]]
    });
    let secondary = NativePlatform::default().session_processes(&[pair], &["Codex".into()]);
    drop(child.stdin.take());
    child.wait().unwrap();
    fs::remove_dir_all(&project).unwrap();

    let readings = readings.unwrap();
    let sample = readings.iter().find(|r| r.pid == child.id()).unwrap();
    assert_eq!(sample.project.as_deref(), project.to_str());
    assert_eq!(sample.files, vec![history.to_str().unwrap()]);
    assert!(sample.agent.is_none());
    assert!(sample.rss_bytes > 0);
    let secondary = secondary.unwrap();
    let associated = secondary.iter().find(|r| r.pid == child.id()).unwrap();
    assert_eq!(associated.files, vec![primary.to_str().unwrap()]);
    assert!(associated.project.is_none());
}

#[cfg(any(target_os = "macos", windows))]
#[test]
fn native_permanent_delete_is_scoped_and_idempotent() {
    use custodian_engine::Engine;
    use std::sync::Arc;
    let data = new_root();
    let mut engine = Engine::open(&data, Arc::new(NativePlatform::default())).unwrap();
    let state = engine.create_fixture().unwrap();
    let root = PathBuf::from(state["root"].as_str().unwrap());
    let ids = vec!["cache-a".into()];
    let plan = engine.preview_with_method(ids, "purge").unwrap();
    assert_eq!(plan["items"][0]["action"], "purge");
    let plan_id = plan["id"].as_str().unwrap();
    let state = engine.execute(plan_id).unwrap();
    let r = &state["receipts"][0];
    assert_eq!(r["status"], "purged", "{r}");
    assert_eq!(r["canRestore"], false);
    assert!(!root.join("A/cache.bin").exists());
    let op = &r["evidence"]["operation"];
    assert!(op["sameVolumeFreeBytesBefore"].is_u64() && op["sameVolumeFreeBytesAfter"].is_u64());
    assert!(r["evidence"]["unselectedFileChecks"]
        .as_array()
        .unwrap()
        .iter()
        .all(|i| i["unchanged"] == true));
    assert_eq!(
        engine.execute(plan_id).unwrap()["receipts"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    println!(
        "permanent action: {}, status: {}, bystanders: {}, volume evidence: {}",
        r["action"], r["status"], r["evidence"]["unselectedFileChecks"], op
    );
    drop(engine);
    fs::remove_dir_all(data).unwrap();
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "Requires Finder's real current-user Trash and a writable isolated volume"]
fn macos_native_trash_roundtrip() {
    use custodian_engine::Engine;
    use std::sync::Arc;
    let data = new_root();
    let mut engine = Engine::open(&data, Arc::new(NativePlatform::default())).unwrap();
    let state = engine.create_fixture().unwrap();
    let root = PathBuf::from(state["root"].as_str().unwrap());
    let before = fs::read(root.join("A/cache.bin")).unwrap();
    let preview = engine.preview(vec!["cache-a".into()]).unwrap();
    let state = engine.execute(preview["id"].as_str().unwrap()).unwrap();
    let receipt = &state["receipts"][0];
    assert_eq!(receipt["status"], "recycled", "{receipt}");
    assert_eq!(receipt["canRestore"], true);
    assert!(!root.join("A/cache.bin").exists());
    engine.locate(receipt["id"].as_str().unwrap()).unwrap();
    let state = engine.restore(receipt["id"].as_str().unwrap()).unwrap();
    let restored = &state["receipts"][0];
    assert_eq!(restored["status"], "restored", "{restored}");
    assert_eq!(fs::read(root.join("A/cache.bin")).unwrap(), before);
    assert!(restored["evidence"]["unselectedFileChecks"]
        .as_array()
        .unwrap()
        .iter()
        .all(|s| s["unchanged"] == true));
    println!("macOS file action: {}, restore: {}, source hash: {}, restored hash: {}, volume evidence: {}",
       receipt["status"], restored["status"],restored["evidence"]["operation"]["expected"]["sha256"],
       restored["evidence"]["operation"]["restored"]["sha256"],receipt["evidence"]["operation"]);
    drop(engine);
    fs::remove_dir_all(data).unwrap();
}
