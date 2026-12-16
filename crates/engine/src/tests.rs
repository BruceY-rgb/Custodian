//! Portable execution and journal tests. This adapter moves bytes into a test-only
//! directory and simulates service observations; it cannot certify a Windows Shell action.
use super::*;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
struct Sandbox(PathBuf);
impl Sandbox {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("custodian-core-test-{}", id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
#[derive(Default)]
pub(crate) struct TestPlatform {
    recycled: AtomicUsize,
    stopped: AtomicBool,
    service_replaced: AtomicBool,
}
impl Platform for TestPlatform {
    fn directory_key(&self, path: &Path) -> PResult<String> {
        check_directory(path)?;
        let meta = fs::symlink_metadata(path).map_err(err)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            Ok(format!("{}:{}", meta.dev(), meta.ino()))
        }
        #[cfg(not(unix))]
        {
            Ok(format!("{:?}", meta.created().map_err(err)?))
        }
    }
    fn locate(&self, root: &Path, expected: &FileIdentity, token: &str) -> PResult<()> {
        if identify(self, &root.join("mock-bin").join(token))? != *expected {
            return Err("定位身份不符".into());
        }
        Ok(())
    }
    fn file_key(&self, path: &Path) -> PResult<String> {
        let meta = fs::symlink_metadata(path).map_err(err)?;
        if !meta.is_file() {
            return Err("非普通文件".into());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if meta.nlink() != 1 {
                return Err("存在硬链接".into());
            }
            Ok(format!("{}:{}", meta.dev(), meta.ino()))
        }
        #[cfg(not(unix))]
        {
            Ok(format!("{:?}-{}", meta.created().map_err(err)?, meta.len()))
        }
    }
    fn recycle(&self, root: &Path, path: &Path, expected: &FileIdentity) -> PResult<RecycleResult> {
        assert!(path.starts_with(root));
        assert_eq!(identify(self, path)?, *expected);
        let token = id();
        let trash = root.join("mock-bin");
        fs::create_dir_all(&trash).unwrap();
        fs::rename(path, trash.join(&token)).unwrap();
        self.recycled.fetch_add(1, Ordering::SeqCst);
        Ok(RecycleResult {
            token,
            before_bytes: 1000,
            after_bytes: 960,
            before_ms: 1,
            after_ms: 2,
        })
    }
    fn restore(
        &self,
        root: &Path,
        path: &Path,
        expected: &FileIdentity,
        token: &str,
    ) -> PResult<()> {
        let old = root.join("mock-bin").join(token);
        assert_eq!(identify(self, &old)?, *expected);
        assert!(!path.exists());
        fs::rename(old, path).map_err(err)
    }
    fn start_services(&self, _: &Path) -> PResult<Vec<ServiceRef>> {
        Ok(["target", "control"]
            .into_iter()
            .enumerate()
            .map(|(i, name)| ServiceRef {
                id: name.into(),
                pid: 100 + i as u32,
                port: 4040 + i as u16,
                started: "12345".into(),
                owner: "fixture".into(),
                private: json!({"marker":"never-expose-private"}),
            })
            .collect())
    }
    fn inspect_service(&self, _: &Path, s: &ServiceRef) -> PResult<Value> {
        Ok(
            json!({"verified":s.id=="control"||(!self.stopped.load(Ordering::SeqCst)&&!self.service_replaced.load(Ordering::SeqCst))}),
        )
    }
    fn stop_service(&self, _: &Path, s: &ServiceRef) -> PResult<Value> {
        assert_eq!(s.id, "target");
        self.stopped.store(true, Ordering::SeqCst);
        Ok(json!({"status":"stopped","testAdapter":true}))
    }
}
fn setup() -> (Sandbox, Arc<TestPlatform>, Engine) {
    let tmp = Sandbox::new();
    let platform = Arc::new(TestPlatform::default());
    let mut engine = Engine::open(&tmp.0, platform.clone()).unwrap();
    engine.create_fixture().unwrap();
    (tmp, platform, engine)
}
fn preview_one(engine: &mut Engine, name: &str) -> String {
    engine.preview(vec![name.into()]).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned()
}
#[test]
fn selected_file_round_trip_and_idempotent_execution() {
    let (_tmp, p, mut e) = setup();
    let root = e.root().unwrap();
    let a = &SAMPLES[0];
    let b = &SAMPLES[1];
    let keep = &SAMPLES[2];
    let batch = preview_one(&mut e, a.id);
    let state = e.execute(&batch).unwrap();
    let r = &state["receipts"][0];
    assert_eq!(r["status"], "recycled");
    assert_eq!(r["evidence"]["operation"]["observedNetBytes"], -40);
    assert!(r["evidence"]["operation"]["attributableReleasedBytes"].is_null());
    assert!(!root.join(a.relative).exists());
    for s in [b, keep] {
        assert_eq!(
            identify(p.as_ref(), &root.join(s.relative)).unwrap(),
            e.baseline(s.id).unwrap()
        );
    }
    assert_eq!(
        r["evidence"]["unselectedFileChecks"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let again = e.execute(&batch).unwrap();
    assert_eq!(again["receipts"].as_array().unwrap().len(), 1);
    assert_eq!(p.recycled.load(Ordering::SeqCst), 1);
    let restored = e.restore(r["id"].as_str().unwrap()).unwrap();
    assert_eq!(restored["receipts"][0]["status"], "restored");
    assert_eq!(
        identify(p.as_ref(), &root.join(a.relative)).unwrap(),
        e.baseline(a.id).unwrap()
    );
    assert!(e.restore(r["id"].as_str().unwrap()).is_err());
}
#[test]
fn pinned_unknown_and_duplicate_selections_rejected() {
    let (_t, _, mut e) = setup();
    for ids in [
        vec!["keep"],
        vec!["../external"],
        vec!["cache-a", "cache-a"],
        vec![],
    ] {
        assert!(e
            .preview(ids.into_iter().map(str::to_owned).collect())
            .is_err());
    }
}
#[test]
fn path_replacement_skipped_without_touching_sibling() {
    let (_t, p, mut e) = setup();
    let batch = preview_one(&mut e, "cache-a");
    let path = e.path(&SAMPLES[0]).unwrap();
    fs::write(&path, "new contents").unwrap();
    let result = e.execute(&batch).unwrap();
    assert_eq!(result["receipts"][0]["status"], "skipped");
    assert_eq!(p.recycled.load(Ordering::SeqCst), 0);
    assert_eq!(fs::read_to_string(path).unwrap(), "new contents");
}
#[test]
#[cfg(unix)]
fn redirected_source_never_operates_and_history_remains_readable() {
    use std::os::unix::fs::symlink;
    let (tmp, p, mut e) = setup();
    let batch = preview_one(&mut e, "cache-a");
    let source = e.root().unwrap().join("A");
    fs::rename(&source, tmp.0.join("outside")).unwrap();
    symlink(tmp.0.join("outside"), &source).unwrap();
    let state = e.execute(&batch).unwrap();
    assert_eq!(state["receipts"][0]["status"], "skipped");
    assert!(tmp.0.join("outside/cache.bin").is_file());
    assert_eq!(p.recycled.load(Ordering::SeqCst), 0);
}
#[test]
fn restore_refuses_occupied_path() {
    let (_t, _, mut e) = setup();
    let batch = preview_one(&mut e, "cache-b");
    let state = e.execute(&batch).unwrap();
    let item = state["receipts"][0]["id"].as_str().unwrap();
    let path = e.path(&SAMPLES[1]).unwrap();
    fs::write(&path, "occupant").unwrap();
    let state = e.restore(item).unwrap();
    assert_eq!(state["receipts"][0]["status"], "skipped");
    assert_eq!(fs::read_to_string(path).unwrap(), "occupant");
}
#[test]
fn persistent_rule_skips_revoked_source_and_executes_authorized_sibling() {
    let (tmp, p, mut e) = setup();
    e.set_background(true).unwrap();
    let queue = e.queue_rule(1000).unwrap();
    let preview = queue["queue"][0]["previewId"].as_str().unwrap();
    assert!(e.execute(preview).is_err());
    assert_eq!(e.run_due().unwrap()["batchesExecuted"], 0);
    e.set_source("A", false).unwrap();
    drop(e);
    let mut e = Engine::open(&tmp.0, p.clone()).unwrap();
    // Advance just the durable test deadline. No production time/wall-clock changes.
    e.db.execute("UPDATE batches SET due=0 WHERE id=?", [preview])
        .unwrap();
    assert_eq!(e.run_due().unwrap()["batchesExecuted"], 1);
    let state = e.state().unwrap();
    let rs = state["receipts"].as_array().unwrap();
    assert_eq!(rs.len(), 2);
    let a = rs.iter().find(|r| r["resourceId"] == "cache-a").unwrap();
    let b = rs.iter().find(|r| r["resourceId"] == "cache-b").unwrap();
    assert_eq!(a["status"], "skipped");
    assert_eq!(a["reason"], "来源已停用");
    assert_eq!(b["status"], "recycled");
    assert_eq!(a["ruleId"], b["ruleId"]);
    assert!(e.path(&SAMPLES[0]).unwrap().exists());
    assert!(!e.path(&SAMPLES[1]).unwrap().exists());
    e.set_source("A", true).unwrap();
    assert!(e.queue_rule(0).is_err());
    e.review_source("A").unwrap();
    e.queue_rule(0).unwrap();
    assert_eq!(e.run_due().unwrap()["batchesExecuted"], 1);
    assert_eq!(p.recycled.load(Ordering::SeqCst), 2);
}
#[test]
fn reenabled_source_never_revives_its_old_preview() {
    let (_t, p, mut e) = setup();
    let batch = preview_one(&mut e, "cache-a");
    e.set_source("A", false).unwrap();
    e.set_source("A", true).unwrap();
    e.review_source("A").unwrap();
    assert_eq!(
        e.execute(&batch).unwrap()["receipts"][0]["status"],
        "skipped"
    );
    assert_eq!(p.recycled.load(Ordering::SeqCst), 0);
}
#[test]
fn interrupted_operation_records_unknown_without_replay() {
    let (tmp, p, mut e) = setup();
    let batch = preview_one(&mut e, "cache-a");
    e.db.execute(
        "UPDATE jobs SET state='running',before_state='[]' WHERE batch=?",
        [&batch],
    )
    .unwrap();
    drop(e);
    let mut e = Engine::open(&tmp.0, p.clone()).unwrap();
    let state = e.execute(&batch).unwrap();
    assert_eq!(state["receipts"][0]["status"], "unknown");
    assert_eq!(p.recycled.load(Ordering::SeqCst), 0);
}
#[test]
fn service_target_rechecked_control_and_files_stay_in_evidence() {
    let (_t, p, mut e) = setup();
    e.start_services().unwrap();
    assert!(e.preview(vec!["control".into()]).is_err());
    let first = preview_one(&mut e, "target");
    p.service_replaced.store(true, Ordering::SeqCst);
    assert_eq!(
        e.execute(&first).unwrap()["receipts"][0]["status"],
        "skipped"
    );
    assert!(!p.stopped.load(Ordering::SeqCst));
    p.service_replaced.store(false, Ordering::SeqCst);
    let batch = preview_one(&mut e, "target");
    let state = e.execute(&batch).unwrap();
    assert!(!state.to_string().contains("never-expose-private"));
    let r = &state["receipts"][0];
    assert_eq!(r["status"], "stopped");
    let checks = r["evidence"]["unselectedFileChecks"].as_array().unwrap();
    assert_eq!(checks.len(), 3);
    assert!(checks.iter().all(|i| i["unchanged"] == true));
    let rows = r["evidence"]["after"].as_array().unwrap();
    assert!(rows
        .iter()
        .any(|v| v["id"] == "control" && v["evidence"]["verified"] == true));
}

#[test]
fn batch_records_both_partial_results_after_first_item_changes() {
    let (_tmp, platform, mut engine) = setup();
    let batch = engine
        .preview(vec!["cache-a".into(), "cache-b".into()])
        .unwrap();
    fs::write(engine.path(&SAMPLES[0]).unwrap(), "modified after preview").unwrap();
    let state = engine.execute(batch["id"].as_str().unwrap()).unwrap();
    let receipts = state["receipts"].as_array().unwrap();
    assert_eq!(receipts.len(), 2);
    assert!(receipts
        .iter()
        .any(|r| r["resourceId"] == "cache-a" && r["status"] == "skipped"));
    assert!(receipts
        .iter()
        .any(|r| r["resourceId"] == "cache-b" && r["status"] == "recycled"));
    assert_eq!(platform.recycled.load(Ordering::SeqCst), 1);
    assert_eq!(
        receipts[0]["evidence"]["unselectedFileChecks"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}
#[test]
fn review_of_one_source_does_not_block_a_new_run_for_the_other() {
    let (_tmp, platform, mut engine) = setup();
    engine.set_background(true).unwrap();
    engine.set_source("A", false).unwrap();
    engine.set_source("A", true).unwrap();
    let state = engine.queue_rule(0).unwrap();
    assert_eq!(state["queue"][0]["pending"], 1);
    engine.run_due().unwrap();
    assert!(engine.path(&SAMPLES[0]).unwrap().exists());
    assert!(!engine.path(&SAMPLES[1]).unwrap().exists());
    assert_eq!(platform.recycled.load(Ordering::SeqCst), 1);
}

#[test]
fn absent_fixture_root_preserves_past_receipts_and_allows_reopening() {
    let (tmp, platform, mut engine) = setup();
    let first = preview_one(&mut engine, "cache-b");
    let original = engine.execute(&first).unwrap();
    let second = preview_one(&mut engine, "cache-a");
    let root = engine.root().unwrap();
    let detached = tmp.0.join("disconnected");
    fs::rename(&root, &detached).unwrap();
    drop(engine);
    let mut engine = Engine::open(&tmp.0, platform.clone()).unwrap();
    let state = engine.state().unwrap();
    assert_eq!(state["receipts"], original["receipts"]);
    assert!(state["resources"]
        .as_array()
        .unwrap()
        .iter()
        .all(|r| r["selectable"] == false && r["evidence"]["error"].is_string()));
    let skipped = engine.execute(&second).unwrap();
    assert_eq!(skipped["receipts"][0]["status"], "skipped");
    assert!(detached.join("A/cache.bin").is_file());
    assert_eq!(platform.recycled.load(Ordering::SeqCst), 1);
}

#[test]
fn locate_uses_only_an_outstanding_matching_recycle_receipt() {
    let (_tmp, _, mut engine) = setup();
    let batch = preview_one(&mut engine, "cache-a");
    let state = engine.execute(&batch).unwrap();
    let receipt = state["receipts"][0]["id"].as_str().unwrap();
    assert!(engine.locate(&batch).is_err());
    engine.locate(receipt).unwrap();
    assert_eq!(
        engine.state().unwrap()["receipts"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    engine.restore(receipt).unwrap();
    assert!(engine.locate(receipt).is_err());
}
#[test]
fn directory_replacement_blocks_restore_into_new_directory_at_same_path() {
    let (tmp, _, mut engine) = setup();
    let batch = preview_one(&mut engine, "cache-a");
    let state = engine.execute(&batch).unwrap();
    let source = engine.root().unwrap().join("A");
    fs::rename(&source, tmp.0.join("original-a")).unwrap();
    fs::create_dir(&source).unwrap();
    let state = engine
        .restore(state["receipts"][0]["id"].as_str().unwrap())
        .unwrap();
    assert_eq!(state["receipts"][0]["status"], "skipped");
    assert_eq!(fs::read_dir(source).unwrap().count(), 0);
}

#[test]
fn workspace_scan_persists_a_pair_and_never_executes() {
    let (tmp, platform, mut engine) = setup();
    assert!(engine.scan_workspace(vec!["other".into()]).is_err());
    for _ in 0..3 {
        engine.scan_workspace(vec!["隔离样例".into()]).unwrap();
    }
    drop(engine);
    let engine = Engine::open(&tmp.0, platform.clone()).unwrap();
    let ws = engine.workspace().unwrap();
    let scans = ws["scans"].as_array().unwrap();
    assert_eq!(scans.len(), 2);
    assert_eq!(scans[0]["fixture"]["fileCount"], 3);
    assert_eq!(scans[0]["fixture"]["bytes"], scans[1]["fixture"]["bytes"]);
    assert_eq!(scans[0]["rows"], json!([]));
    assert_eq!(platform.recycled.load(Ordering::SeqCst), 0);
}

#[test]
fn stopping_a_workspace_scan_keeps_the_previous_snapshot() {
    let (_tmp, _, mut engine) = setup();
    let scope = || vec!["隔离样例".to_string()];
    let before = engine.scan_workspace(scope()).unwrap()["scans"].clone();
    let stages = std::cell::RefCell::new(vec![]);
    let stopped = engine.scan_workspace_checked(scope(), &|| Err("stopped".into()), &|p| {
        stages.borrow_mut().push(p["stage"].clone())
    });
    assert_eq!(stopped.unwrap_err(), "stopped");
    assert_eq!(*stages.borrow(), [json!("processes")]);
    assert_eq!(engine.workspace().unwrap()["scans"], before);
}

#[test]
fn explicit_purge_is_scoped_to_one_preview_and_rules_stay_recyclable() {
    let (_tmp, _, mut engine) = setup();
    assert!(engine
        .preview_with_method(vec!["cache-a".into()], "other")
        .is_err());
    assert!(engine
        .preview_with_method(vec!["keep".into()], "purge")
        .is_err());
    let old = engine
        .preview_with_method(vec!["cache-a".into()], "purge")
        .unwrap();
    assert_eq!(old["items"][0]["action"], "purge");
    let review = engine.preview(vec!["cache-b".into()]).unwrap();
    assert_eq!(review["items"][0]["action"], "recycle");
    assert!(engine.execute(old["id"].as_str().unwrap()).is_err());
    assert!(engine.path(&SAMPLES[0]).unwrap().exists());
    engine.set_background(true).unwrap();
    engine.queue_rule(0).unwrap();
    engine.run_due().unwrap();
    let state = engine.state().unwrap();
    let receipts = state["receipts"].as_array().unwrap();
    assert_eq!(receipts.len(), 2);
    assert!(receipts
        .iter()
        .all(|r| r["action"] == "recycle" && r["status"] == "recycled" && r["canRestore"] == true));
}

#[test]
fn restarting_discards_unconfirmed_permanent_preview() {
    let (tmp, platform, mut engine) = setup();
    let plan = engine
        .preview_with_method(vec!["cache-a".into()], "purge")
        .unwrap();
    drop(engine);
    let mut engine = Engine::open(&tmp.0, platform).unwrap();
    assert!(engine.execute(plan["id"].as_str().unwrap()).is_err());
    assert!(engine.path(&SAMPLES[0]).unwrap().exists());
}

#[test]
fn manual_restore_retry_rebinds_original_after_temporary_entry_access_failure() {
    let (_temp, _, mut engine) = setup();
    let preview = preview_one(&mut engine, "cache-a");
    let state = engine.execute(&preview).unwrap();
    let receipt = state["receipts"][0]["id"].as_str().unwrap();
    let bin = engine.root().unwrap().join("mock-bin");
    let offline = bin.with_file_name("offline-bin");
    fs::rename(&bin, &offline).unwrap();
    let pending = engine.restore(receipt).unwrap();
    assert_eq!(pending["receipts"][0]["status"], "unknown");
    assert!(!engine.path(&SAMPLES[0]).unwrap().exists());
    fs::rename(&offline, &bin).unwrap();
    let restored = engine.restore(receipt).unwrap();
    assert_eq!(restored["receipts"][0]["status"], "restored");
    assert!(engine.restore(receipt).is_err());
}

#[cfg(target_os = "macos")]
#[test]
fn read_only_watch_pause_reopen_replace_and_revoke() {
    let tmp = Sandbox::new();
    let path = tmp.0.canonicalize().unwrap().join("Project");
    fs::create_dir_all(path.join(".git")).unwrap();
    fs::create_dir_all(path.join("release")).unwrap();
    let target = path.join("release/old");
    fs::write(&target, "aaa").unwrap();
    let open = || Engine::open(&tmp.0, Arc::new(TestPlatform::default())).unwrap();
    let mut engine = open();
    let root = path.to_str().unwrap().to_owned();
    let initial = engine.watch_project(root.clone()).unwrap();
    assert!(engine.watch_project(root).is_err());
    let key = initial["projects"][0]["id"].as_str().unwrap();
    engine.pause_watches(true).unwrap();
    drop(engine);
    fs::write(&target, "bbb").unwrap();
    let mut engine = open();
    assert_eq!(
        engine.check_watches().unwrap()["projects"][0]["changed"],
        false
    );
    engine.pause_watches(false).unwrap();
    assert_eq!(
        engine.check_watches().unwrap()["projects"][0]["changed"],
        true
    );
    fs::rename(&path, tmp.0.join("elsewhere")).unwrap();
    fs::create_dir_all(path.join(".git")).unwrap();
    assert!(engine.check_watches().unwrap()["projects"][0]["issue"].is_string());
    engine.revoke_watch(key).unwrap();
    drop(engine);
    assert_eq!(open().check_watches().unwrap()["projects"], json!([]));
    assert_eq!(
        fs::read(tmp.0.join("elsewhere/release/old")).unwrap(),
        b"bbb"
    );
}

#[cfg(unix)]
#[test]
fn cancelling_nested_inventory_discards_partial_results() {
    let tmp = Sandbox::new();
    let project = tmp.0.canonicalize().unwrap().join("app");
    fs::create_dir_all(project.join("node_modules/lab")).unwrap();
    for i in 0..50 {
        fs::write(project.join(format!("node_modules/lab/{i}")), b"control").unwrap();
    }
    let mut e = Engine::open(&tmp.0, Arc::new(TestPlatform::default())).unwrap();
    let root = project.to_str().unwrap().to_string();
    let steps = AtomicUsize::new(0);
    let outcome = e.project_inventory_checked(root.clone(), &|| {
        if steps.fetch_add(1, Ordering::Relaxed) > 10 {
            Err("cancelled".into())
        } else {
            Ok(())
        }
    });
    assert_eq!(outcome.unwrap_err(), "cancelled");
    assert!(
        e.project_inventory(root).unwrap()["bytes"]
            .as_u64()
            .unwrap()
            > 0
    );
    assert_eq!(
        fs::read_dir(project.join("node_modules/lab"))
            .unwrap()
            .count(),
        50
    );
}
