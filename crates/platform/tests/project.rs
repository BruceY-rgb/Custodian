#![cfg(target_os = "macos")]
use custodian_engine::{
    identify, Engine, FileIdentity, PResult, Platform, RecycleResult, ServiceRef,
};
use custodian_platform::NativePlatform;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

struct Fixture {
    base: PathBuf,
    repo: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let base =
            std::env::temp_dir().join(format!("custodian-release-{unique}-{}", std::process::id()));
        fs::create_dir(&base).unwrap();
        let base = base.canonicalize().unwrap();
        let repo = base.join("repo");
        fs::create_dir_all(repo.join("release")).unwrap();
        assert!(Command::new("/usr/bin/git")
            .args(["init", "-q"])
            .current_dir(&repo)
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .status()
            .unwrap()
            .success());
        fs::write(
            repo.join("package.json"),
            br#"{"name":"lab","version":"2.0.0","build":{"directories":{"output":"release"}}}"#,
        )
        .unwrap();
        fs::write(repo.join(".gitignore"), b"/release/\n").unwrap();
        fs::write(repo.join("source"), b"retained").unwrap();
        fs::write(repo.join("release/lab-1.0.0.dmg"), b"selected").unwrap();
        fs::write(repo.join("release/lab-2.0.0.dmg"), b"newer").unwrap();
        Self { base, repo }
    }
    fn open(&self) -> Engine {
        Engine::open(&self.base.join("db"), Arc::new(NativePlatform::default())).unwrap()
    }
    fn target(&self) -> PathBuf {
        self.repo.join("release/lab-1.0.0.dmg")
    }
    fn preview(&self, e: &mut Engine) -> String {
        let inv = e
            .project_inventory(self.repo.display().to_string())
            .unwrap();
        let items = inv["items"].as_array().unwrap();
        let selected: Vec<_> = items.iter().filter(|x| x["selectable"] == true).collect();
        assert_eq!(selected.len(), 1, "{inv}");
        assert_eq!(selected[0]["path"], "release/lab-1.0.0.dmg");
        let key = selected[0]["id"].as_str().unwrap().to_owned();
        let id = inv["id"].as_str().unwrap().to_owned();
        assert!(e
            .preview_project(id.clone(), vec![key.clone(), key.clone()])
            .is_err());
        assert!(e
            .preview_project(id.clone(), vec!["source".into()])
            .is_err());
        e.preview_project(id, vec![key]).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.base).unwrap();
    }
}
#[test]
fn rejects_replaced_linked_occupied_tracked_and_stale() {
    let f = Fixture::new();
    let mut e = f.open();
    let target = f.target();
    let p = f.preview(&mut e);
    fs::rename(&target, f.repo.join("original")).unwrap();
    fs::write(&target, b"selected").unwrap();
    let result = e.execute_project(p.clone()).unwrap();
    assert_eq!(result["receipts"][0]["status"], "已跳过");
    assert_eq!(result, e.execute_project(p).unwrap());
    let p = f.preview(&mut e);
    fs::hard_link(&target, f.repo.join("second")).unwrap();
    assert_eq!(
        e.execute_project(p).unwrap()["receipts"][0]["status"],
        "已跳过"
    );
    fs::remove_file(f.repo.join("second")).unwrap();
    let p = f.preview(&mut e);
    let held = fs::File::open(&target).unwrap();
    assert_eq!(
        e.execute_project(p).unwrap()["receipts"][0]["status"],
        "已跳过"
    );
    drop(held);
    let p = f.preview(&mut e);
    drop(e);
    let mut e = f.open();
    assert!(e.execute_project(p).is_err());
    assert_eq!(e.project_receipts().unwrap().as_array().unwrap().len(), 3);
    let p = f.preview(&mut e);
    assert!(Command::new("/usr/bin/git")
        .args(["add", "-f", "release/lab-1.0.0.dmg"])
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .current_dir(&f.repo)
        .status()
        .unwrap()
        .success());
    assert_eq!(
        e.execute_project(p).unwrap()["receipts"][0]["status"],
        "已跳过"
    );
    assert_eq!(fs::read(&target).unwrap(), b"selected");
    assert!(e.project_inventory("/".into()).is_err());
    std::os::unix::fs::symlink(&f.repo, f.base.join("redirect")).unwrap();
    assert!(e
        .project_inventory(f.base.join("redirect").display().to_string())
        .is_err());
}
#[test]
#[ignore = "requires macOS Foundation Trash access, only touches an isolated generated DMG"]
fn native_release_round_trip() {
    let f = Fixture::new();
    let mut e = f.open();
    let target = f.target();
    let platform = NativePlatform::default();
    let initial = identify(&platform, &target).unwrap();
    assert!(platform.recycle(&f.repo, &target, &initial).is_err());
    let p = f.preview(&mut e);
    let result = e.execute_project(p.clone()).unwrap();
    assert_eq!(result["receipts"][0]["status"], "已移入废纸篓", "{result}");
    assert!(!target.exists());
    drop(e);
    let mut e = f.open();
    assert_eq!(e.execute_project(p).unwrap(), result);
    let id = result["receipts"][0]["id"].as_str().unwrap().to_owned();
    fs::write(&target, b"keep").unwrap();
    assert!(e.restore_project(id.clone()).is_err());
    assert_eq!(fs::read(&target).unwrap(), b"keep");
    fs::rename(&target, f.repo.join("retained")).unwrap();
    let restored = e.restore_project(id.clone()).unwrap();
    assert_eq!(restored["status"], "已恢复", "{restored}");
    assert_eq!(identify(&platform, &target).unwrap(), initial);
    assert!(e.restore_project(id).is_err());
    assert_eq!(fs::read(f.repo.join("source")).unwrap(), b"retained");
    assert_eq!(
        fs::read(f.repo.join("release/lab-2.0.0.dmg")).unwrap(),
        b"newer"
    );
}

#[test]
fn scope_change_new_manifest_and_external_link() {
    let f = Fixture::new();
    let mut engine = f.open();
    let outside = f.base.join("private");
    fs::write(&outside, b"retained").unwrap();
    let link = f.repo.join("release/lab-0.9.0.dmg");
    std::os::unix::fs::symlink(&outside, &link).unwrap();
    let preview = f.preview(&mut engine);
    engine.scan_workspace(vec!["隔离样例".into()]).unwrap();
    assert!(engine.execute_project(preview).is_err());
    let preview = f.preview(&mut engine);
    fs::write(f.repo.join("package.json"), b"{}").unwrap();
    let result = engine.execute_project(preview).unwrap();
    assert_eq!(result["receipts"][0]["status"], "已跳过");
    assert_eq!(fs::read(&outside).unwrap(), b"retained");
    assert_eq!(fs::read(f.target()).unwrap(), b"selected");
}

// The default recycle_release returns an error without moving anything. A stale
// target must be skipped before that call and must never produce an unknown outcome.
struct DenyMoves;
impl Platform for DenyMoves {
    fn file_key(&self, p: &Path) -> PResult<String> {
        NativePlatform::default().file_key(p)
    }
    fn directory_key(&self, p: &Path) -> PResult<String> {
        NativePlatform::default().directory_key(p)
    }
    fn recycle(&self, _: &Path, _: &Path, _: &FileIdentity) -> PResult<RecycleResult> {
        unreachable!()
    }
    fn restore(&self, _: &Path, _: &Path, _: &FileIdentity, _: &str) -> PResult<()> {
        unreachable!()
    }
    fn start_services(&self, _: &Path) -> PResult<Vec<ServiceRef>> {
        unreachable!()
    }
    fn inspect_service(&self, _: &Path, _: &ServiceRef) -> PResult<serde_json::Value> {
        unreachable!()
    }
    fn stop_service(&self, _: &Path, _: &ServiceRef) -> PResult<serde_json::Value> {
        unreachable!()
    }
}

#[test]
fn changed_release_evidence_invalidates_preview() {
    use std::os::unix::fs::PermissionsExt;
    for change in [
        "old_file_mode",
        "root_mode",
        "parent_mode",
        "git",
        "replace",
        "rewrite",
        "hardlink",
        "reference",
    ] {
        let f = Fixture::new();
        let mut engine = Engine::open(&f.base.join("db"), Arc::new(DenyMoves)).unwrap();
        let preview = f.preview(&mut engine);
        let current = f.repo.join("release/lab-2.0.0.dmg");
        match change {
            "old_file_mode" => {
                let mode = f.target().metadata().unwrap().permissions().mode();
                fs::set_permissions(f.target(), fs::Permissions::from_mode(mode ^ 0o200)).unwrap();
            }
            "root_mode" | "parent_mode" => {
                let path = if change == "root_mode" {
                    f.repo.clone()
                } else {
                    f.repo.join("release")
                };
                let mode = path.metadata().unwrap().permissions().mode();
                fs::set_permissions(path, fs::Permissions::from_mode(mode ^ 0o020)).unwrap();
            }
            "git" => {
                fs::rename(f.repo.join(".git"), f.base.join("orig_git")).unwrap();
                assert!(Command::new("/usr/bin/git")
                    .args(["init", "-q"])
                    .current_dir(&f.repo)
                    .env_remove("GIT_DIR")
                    .env_remove("GIT_WORK_TREE")
                    .status()
                    .unwrap()
                    .success());
            }
            "replace" => {
                fs::rename(&current, f.base.join("retained")).unwrap();
                fs::write(&current, b"newer").unwrap();
            }
            "rewrite" => fs::write(&current, b"other").unwrap(),
            "hardlink" => fs::hard_link(&current, f.base.join("second")).unwrap(),
            "reference" => {
                std::os::unix::fs::symlink(f.target(), f.repo.join("reference")).unwrap()
            }
            _ => unreachable!(),
        }
        let result = engine.execute_project(preview).unwrap();
        assert_eq!(
            result["receipts"][0]["status"], "已跳过",
            "{change}: {result}"
        );
        assert_eq!(fs::read(f.target()).unwrap(), b"selected");
    }
}

#[test]
fn stale_item_does_not_block_independent_batch_members() {
    let f = Fixture::new();
    let other = f.repo.join("release/lab-0.8.0.dmg");
    fs::write(&other, b"also selected").unwrap();
    let open = || Engine::open(&f.base.join("db"), Arc::new(DenyMoves)).unwrap();
    let mut e = open();
    let inv = e.project_inventory(f.repo.display().to_string()).unwrap();
    let keys: Vec<_> = ["release/lab-0.8.0.dmg", "release/lab-1.0.0.dmg"]
        .iter()
        .map(|path| {
            inv["items"]
                .as_array()
                .unwrap()
                .iter()
                .find(|x| x["path"] == *path && x["selectable"] == true)
                .unwrap()["id"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect();
    let preview = e
        .preview_project(inv["id"].as_str().unwrap().into(), keys)
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    fs::rename(&other, f.base.join("saved")).unwrap();
    let result = e.execute_project(preview.clone()).unwrap();
    assert_eq!(result["receipts"][0]["status"], "已跳过");
    // The second member reaches the stub independently, without a real move.
    assert_eq!(result["receipts"][1]["status"], "待核实");
    assert_eq!(fs::read(f.target()).unwrap(), b"selected");
    drop(e);
    assert_eq!(open().execute_project(preview).unwrap(), result);
}

#[test]
fn recommends_only_current_distinct_verified_projects() {
    // Child process isolates discovery environment from the user's profiles and
    // other test threads. The stub cannot open real processes or move files.
    if std::env::var_os("CUSTODIAN_TEST_PROJECTS").is_none() {
        let temp = Fixture::new();
        assert!(Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "recommends_only_current_distinct_verified_projects"
            ])
            .env("CUSTODIAN_TEST_PROJECTS", "isolated")
            .env("CODEX_HOME", temp.base.join("codex"))
            .env("CLAUDE_CONFIG_DIR", temp.base.join("claude"))
            .status()
            .unwrap()
            .success());
        return;
    }
    let codex = PathBuf::from(std::env::var_os("CODEX_HOME").unwrap());
    let claude = PathBuf::from(std::env::var_os("CLAUDE_CONFIG_DIR").unwrap());
    fs::create_dir(&codex).unwrap();
    fs::create_dir(&claude).unwrap();
    let sessions = codex.join("sessions");
    let projects = claude.join("projects/isolated");
    fs::create_dir(&sessions).unwrap();
    fs::create_dir_all(&projects).unwrap();

    let a = Fixture::new();
    let b = Fixture::new();
    let other = Fixture::new();
    let sid = "7b8a0b59-3ac5-4dbf-a60a-6537734d1f22";
    fs::write(
        sessions.join(format!("rollout-{sid}.jsonl")),
        serde_json::json!({"type":"session_meta","payload":{"id":sid,"cwd":a.repo}}).to_string(),
    )
    .unwrap();
    let claude_row = |id: &str, path: &Path| {
        fs::write(
            projects.join(format!("{id}.jsonl")),
            serde_json::json!({"sessionId":id,"cwd":path}).to_string(),
        )
        .unwrap();
    };
    claude_row(sid, &a.repo);
    claude_row("7b8a0b59-3ac5-4dbf-a60a-6537734d1f23", &b.repo);
    claude_row("7b8a0b59-3ac5-4dbf-a60a-6537734d1f24", &other.repo);
    fs::rename(other.repo.join("release"), other.base.join("offsite")).unwrap();
    std::os::unix::fs::symlink(other.base.join("offsite"), other.repo.join("release")).unwrap();
    fs::write(b.repo.join("release/unknown.dmg"), b"unknown").unwrap();
    let mut e = Engine::open(&a.base.join("db"), Arc::new(DenyMoves)).unwrap();
    let scan = |e: &mut Engine| {
        e.scan_workspace(vec!["Claude Code".into(), "Codex".into()])
            .unwrap()["scans"][0]
            .clone()
    };
    let snapshot = scan(&mut e);
    let report = e.scan_recommendations(&snapshot, &|| Ok(())).unwrap();
    assert_eq!(report["projects"], 2);
    assert_eq!(report["protected"], 3);
    assert_eq!(report["warnings"].as_array().unwrap().len(), 1);
    let items = report["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    for f in [&a, &b] {
        assert!(items.iter().any(|i| i["root"] == f.repo.to_str().unwrap()
            && i["path"] == "release/lab-1.0.0.dmg"
            && i["selectable"] == true));
        assert_eq!(fs::read(f.target()).unwrap(), b"selected");
    }
    let inventory = report["id"].as_str().unwrap();
    let ids = items
        .iter()
        .map(|i| i["id"].as_str().unwrap().to_owned())
        .collect::<Vec<_>>();
    let preview = e.preview_project(inventory.into(), ids.clone()).unwrap();
    assert_eq!(preview["items"], report["items"]);
    assert_eq!(preview["bytes"], report["bytes"]);
    let mut changed = scan(&mut e);
    assert!(e
        .execute_project(preview["id"].as_str().unwrap().into())
        .is_err());
    assert!(e.preview_project(inventory.into(), ids).is_err());
    changed["rows"][0]["projectPath"] = serde_json::json!(b.base);
    assert!(e.scan_recommendations(&changed, &|| Ok(())).is_err());

    let snapshot = scan(&mut e);
    let calls = std::cell::Cell::new(0);
    let result = e.scan_recommendations(&snapshot, &|| {
        calls.set(calls.get() + 1);
        if calls.get() >= 4 {
            Err("cancelled".into())
        } else {
            Ok(())
        }
    });
    assert_eq!(result.unwrap_err(), "cancelled");
    assert!(e.scan_recommendations(&snapshot, &|| Ok(())).is_err());
    assert!(e.project_receipts().unwrap().as_array().unwrap().is_empty());
    let snapshot = scan(&mut e);
    drop(e);
    let mut e = Engine::open(&a.base.join("db"), Arc::new(DenyMoves)).unwrap();
    assert!(e.scan_recommendations(&snapshot, &|| Ok(())).is_err());
}

#[test]
fn ambiguous_cwd_must_not_broaden_automatic_scan() {
    if std::env::var_os("CUSTODIAN_REVIEW_ISOLATED").is_none() {
        assert!(Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "--nocapture",
                "ambiguous_cwd_must_not_broaden_automatic_scan"
            ])
            .env("CUSTODIAN_REVIEW_ISOLATED", "yes")
            .status()
            .unwrap()
            .success());
        return;
    }
    let f = Fixture::new();
    let sessions = f.base.join("codex/sessions");
    fs::create_dir_all(&sessions).unwrap();
    std::env::set_var("CODEX_HOME", sessions.parent().unwrap());
    let mut engine = Engine::open(&f.base.join("db"), Arc::new(DenyMoves)).unwrap();
    let sid = "7b8a0b59-3ac5-4dbf-a60a-6537734d1f22";
    let outside = f.base.join("outside");
    fs::create_dir(&outside).unwrap();
    std::os::unix::fs::symlink(&outside, f.repo.join("link")).unwrap();
    let mut got = Vec::new();
    for suffix in ["missing_repo", "link", "source", ""] {
        let cwd = f.repo.join(suffix);
        fs::write(
            sessions.join(format!("rollout-{sid}.jsonl")),
            serde_json::json!({"type":"session_meta","payload":{"id":sid,"cwd":cwd}}).to_string(),
        )
        .unwrap();
        let snapshot = engine.scan_workspace(vec!["Codex".into()]).unwrap()["scans"][0].clone();
        let report = engine.scan_recommendations(&snapshot, &|| Ok(())).unwrap();
        let items = report["items"].as_array().unwrap();
        let preview = !items.is_empty()
            && engine
                .preview_project(
                    report["id"].as_str().unwrap().into(),
                    vec![items[0]["id"].as_str().unwrap().into()],
                )
                .is_ok();
        println!(
            "case={suffix:?} projects={} candidates={} preview_ok={preview}",
            report["projects"],
            items.len()
        );
        got.push(preview);
    }
    assert_eq!(got, vec![false, false, false, true]);
}

#[test]
fn not_a_repository_must_not_borrow_parent_ignore_policy() {
    if std::env::var_os("CUSTODIAN_REVIEW_ISOLATED").is_none() {
        assert!(Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "--nocapture",
                "not_a_repository_must_not_borrow_parent_ignore_policy"
            ])
            .env("CUSTODIAN_REVIEW_ISOLATED", "yes")
            .status()
            .unwrap()
            .success());
        return;
    }
    let f = Fixture::new();
    let sessions = f.base.join("codex/sessions");
    fs::create_dir_all(&sessions).unwrap();
    std::env::set_var("CODEX_HOME", sessions.parent().unwrap());
    let mut engine = Engine::open(&f.base.join("db"), Arc::new(DenyMoves)).unwrap();
    let sid = "7b8a0b59-3ac5-4dbf-a60a-6537734d1f22";
    let nested = f.repo.join("nested");
    fs::create_dir_all(nested.join(".git/objects")).unwrap();
    fs::create_dir_all(nested.join(".git/refs")).unwrap();
    fs::rename(f.repo.join("release"), nested.join("release")).unwrap();
    fs::rename(f.repo.join("package.json"), nested.join("package.json")).unwrap();
    fs::write(f.repo.join(".gitignore"), "nested/\n").unwrap();
    fs::write(
        sessions.join(format!("rollout-{sid}.jsonl")),
        serde_json::json!({"type":"session_meta","payload":{"id":sid,"cwd":nested}}).to_string(),
    )
    .unwrap();
    let top = Command::new("git")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .args(["rev-parse", "--show-toplevel"])
        .current_dir(&nested)
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8(top.stdout).unwrap().trim(),
        f.repo.to_str().unwrap()
    );
    let snapshot = engine.scan_workspace(vec!["Codex".into()]).unwrap()["scans"][0].clone();
    let report = engine.scan_recommendations(&snapshot, &|| Ok(())).unwrap();
    let items = report["items"].as_array().unwrap();
    let preview = !items.is_empty()
        && engine
            .preview_project(
                report["id"].as_str().unwrap().into(),
                vec![items[0]["id"].as_str().unwrap().into()],
            )
            .is_ok();
    println!("nested project without valid .git; genuine git top level = parent; projects={} candidates={} preview_ok={preview}",report["projects"],items.len());
    assert_eq!(items.len(), 0);
}
