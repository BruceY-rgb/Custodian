#![cfg(target_os = "macos")]
use custodian_engine::{
    identify, Engine, FileIdentity, PResult, Platform, RecycleResult, ServiceRef,
};
use custodian_platform::NativePlatform;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::{SystemTime, UNIX_EPOCH},
};

// Minimal synthetic footer for binding/identity unit tests. The desktop
// suite uses real hdiutil output instead of these bytes.
fn image(payload: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0; 1536];
    bytes[..payload.len()].copy_from_slice(payload);
    let footer = &mut bytes[1024..];
    footer[..12].copy_from_slice(b"koly\0\0\0\x04\0\0\x02\0");
    for (offset, value) in [
        (32, 512u64),
        (56, 0x0000000100000001),
        (216, 512),
        (224, 512),
    ] {
        footer[offset..offset + 8].copy_from_slice(&value.to_be_bytes());
    }
    bytes
}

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
        // Concurrent tests can observe the same clock tick on macOS.
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let base = std::env::temp_dir().join(format!(
            "custodian-release-{unique}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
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
        fs::write(repo.join("release/lab-1.0.0.dmg"), image(b"selected")).unwrap();
        fs::write(repo.join("release/lab-2.0.0.dmg"), image(b"newer")).unwrap();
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
        // A mixed request must reject the whole selection, including the valid file.
        let docker_key = format!("images:sha256:{}", "a".repeat(64));
        assert_eq!(
            e.preview_project(id.clone(), vec![key.clone(), docker_key])
                .unwrap_err(),
            "该文件不在可操作清单"
        );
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
    fs::write(&target, image(b"selected")).unwrap();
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
    assert_eq!(fs::read(&target).unwrap(), image(b"selected"));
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
        image(b"newer")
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
    assert_eq!(fs::read(f.target()).unwrap(), image(b"selected"));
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
                fs::write(&current, image(b"newer")).unwrap();
            }
            "rewrite" => fs::write(&current, image(b"other")).unwrap(),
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
        assert_eq!(fs::read(f.target()).unwrap(), image(b"selected"));
    }
}

#[test]
fn stale_item_does_not_block_independent_batch_members() {
    let f = Fixture::new();
    let other = f.repo.join("release/lab-0.8.0.dmg");
    fs::write(&other, image(b"also selected")).unwrap();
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
    assert_eq!(fs::read(f.target()).unwrap(), image(b"selected"));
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
    // A linked dependency directory cannot grant access to more cache files
    // or hide an independently verified installer.
    std::os::unix::fs::symlink(&other.base, b.repo.join("node_modules")).unwrap();
    let mut e = Engine::open(&a.base.join("db"), Arc::new(DenyMoves)).unwrap();
    let scan = |e: &mut Engine| {
        e.scan_workspace(vec!["Claude Code".into(), "Codex".into()])
            .unwrap()["scans"][0]
            .clone()
    };
    let snapshot = scan(&mut e);
    let seen = std::cell::RefCell::new(vec![]);
    let report = e
        .scan_recommendations_with(&snapshot, &|| Ok(()), &|p| seen.borrow_mut().push(p))
        .unwrap();
    let last = seen.borrow().last().cloned().unwrap();
    assert_eq!(last["stage"], "projects");
    assert_eq!(last["checked"], report["projects"]);
    assert_eq!(last["bytes"], report["bytes"]);
    assert_eq!(
        last["files"].as_u64().unwrap() as usize,
        report["items"].as_array().unwrap().len()
    );
    assert_eq!(report["projects"], 2);
    assert_eq!(report["protected"], 3);
    // The test platform provides no process sample; this and the linked
    // release directory are two independent gaps in coverage.
    let warnings = report["warnings"].as_array().unwrap();
    assert_eq!(warnings.len(), 2);
    assert!(warnings
        .iter()
        .any(|w| w == "部分会话缺少可核实的本地 Git 主目录，或检查目录受限，已跳过。"));
    assert!(warnings
        .iter()
        .any(|w| w == "无法核实项目关联的程序，使用情况未知。"));
    assert_eq!(report["retained"].as_array().unwrap().len(), 3);
    assert!(report["retained"]
        .as_array()
        .unwrap()
        .iter()
        .all(|i| i.get("id").is_none()));
    let items = report["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    for f in [&a, &b] {
        assert!(items.iter().any(|i| i["root"] == f.repo.to_str().unwrap()
            && i["path"] == "release/lab-1.0.0.dmg"
            && i["selectable"] == true));
        assert_eq!(fs::read(f.target()).unwrap(), image(b"selected"));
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

const SOURCE_HASH: &str = "b79b14bd2584dd52b0f0ef042a2a4f104cda48330500e12237737cc51fbda43d";

fn install_cache(f: &Fixture, nested: bool) -> PathBuf {
    let file = if nested {
        "node_modules/.tmp/tsconfig.app.tsbuildinfo"
    } else {
        "tsconfig.tsbuildinfo"
    };
    let config = if nested {
        "tsconfig.app.json"
    } else {
        "tsconfig.json"
    };
    let cache = f.repo.join(file);
    let mut opts = serde_json::json!({"incremental":true,"noEmit":true});
    if nested {
        fs::create_dir_all(cache.parent().unwrap()).unwrap();
        opts["tsBuildInfoFile"] = serde_json::json!(format!("./{file}"));
    }
    fs::write(f.repo.join("index.ts"), b"const a = 1;\n").unwrap();
    fs::write(
        f.repo.join(config),
        serde_json::json!({"compilerOptions":opts,"files":["index.ts"]}).to_string(),
    )
    .unwrap();
    fs::write(f.repo.join(".gitignore"), "*.tsbuildinfo\n").unwrap();
    fs::write(&cache,serde_json::json!({"version":"5.9.3","fileNames":[if nested {"../../index.ts"}else{"./index.ts"}],"fileInfos":[{"version":SOURCE_HASH,"affectsGlobalScope":true}],"root":[1],"affectedFilesPendingEmit":[1]}).to_string()).unwrap();
    cache
}

fn cache_selection(e: &mut Engine, f: &Fixture) -> (String, Vec<String>) {
    let inv = e
        .project_inventory(f.repo.to_str().unwrap().into())
        .unwrap();
    let ids = inv["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["selectable"] == true && i["kind"] == "编译缓存")
        .map(|i| i["id"].as_str().unwrap().to_owned())
        .collect();
    (inv["id"].as_str().unwrap().to_owned(), ids)
}

#[test]
fn preview_cancellation_and_resource_fork_protection() {
    let f = Fixture::new();
    let mut e = Engine::open(&f.base.join("db"), Arc::new(DenyMoves)).unwrap();
    let file = install_cache(&f, false);
    let (id, ids) = cache_selection(&mut e, &f);
    let plan = e.preview_project(id.clone(), ids.clone()).unwrap();
    let preview = plan["id"].as_str().unwrap();
    e.cancel_project_preview(preview);
    assert!(e.execute_project(preview.into()).is_err());
    let fresh = e.preview_project(id, ids).unwrap();
    e.cancel_project_preview(preview);
    let fork = file.join("..namedfork/rsrc");
    fs::write(&fork, b"only copy").unwrap();
    let result = e.execute_project(fresh["id"].as_str().unwrap().into()).unwrap();
    assert_eq!(result["receipts"][0]["status"], "已跳过");
    assert!(cache_selection(&mut e, &f).1.is_empty());
    assert_eq!(fs::read(fork).unwrap(), b"only copy");
}

#[test]
fn caches_require_matching_configuration_structure_and_input() {
    let f = Fixture::new();
    let mut e = Engine::open(&f.base.join("db"), Arc::new(DenyMoves)).unwrap();
    let file = install_cache(&f, false);
    let old = fs::read(&file).unwrap();
    let mut data: serde_json::Value = serde_json::from_slice(&old).unwrap();
    assert_eq!(cache_selection(&mut e, &f).1.len(), 1);
    data["notes"] = serde_json::json!("do not remove");
    fs::write(&file, data.to_string()).unwrap();
    assert!(cache_selection(&mut e, &f).1.is_empty());
    fs::write(&file, &old).unwrap();
    let held = fs::File::open(&file).unwrap();
    assert!(cache_selection(&mut e, &f).1.is_empty());
    drop(held);
    let (id, ids) = cache_selection(&mut e, &f);
    let preview = e.preview_project(id, ids).unwrap();
    fs::write(f.repo.join("index.ts"), b"const a = 2;\n").unwrap();
    let result = e
        .execute_project(preview["id"].as_str().unwrap().into())
        .unwrap();
    assert_eq!(result["receipts"][0]["status"], "已跳过");
    assert_eq!(fs::read(&file).unwrap(), old);
    fs::write(f.repo.join("index.ts"), b"const a = 1;\n").unwrap();
    let (id, ids) = cache_selection(&mut e, &f);
    assert_eq!(ids.len(), 1);
    fs::write(
        f.repo.join("tsconfig.json"),
        br#"{"compilerOptions":{"incremental":true,"outDir":"dist"}}"#,
    )
    .unwrap();
    assert!(e.preview_project(id, ids).is_err());
    assert!(cache_selection(&mut e, &f).1.is_empty());
}

#[test]
fn nested_cache_rejects_linked_ancestors_hardlinks_and_tracked_files() {
    let f = Fixture::new();
    let mut e = Engine::open(&f.base.join("db"), Arc::new(DenyMoves)).unwrap();
    let file = install_cache(&f, true);
    let (id, ids) = cache_selection(&mut e, &f);
    assert_eq!(ids.len(), 1);
    let link = f.base.join("alias");
    fs::hard_link(&file, &link).unwrap();
    assert!(e.preview_project(id, ids).is_err());
    fs::remove_file(link).unwrap();
    let (id, ids) = cache_selection(&mut e, &f);
    let modules = f.repo.join("node_modules");
    let outside = f.base.join("moved");
    fs::rename(&modules, &outside).unwrap();
    std::os::unix::fs::symlink(&outside, &modules).unwrap();
    assert!(e.preview_project(id, ids).is_err());
    assert!(cache_selection(&mut e, &f).1.is_empty());
    fs::remove_file(&modules).unwrap();
    fs::rename(&outside, &modules).unwrap();
    assert!(Command::new("/usr/bin/git")
        .args(["add", "-f", "--"])
        .arg(&file)
        .current_dir(&f.repo)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .status()
        .unwrap()
        .success());
    assert!(cache_selection(&mut e, &f).1.is_empty());
}

#[test]
fn linked_configuration_and_source_ancestors_cannot_supply_cache_evidence() {
    let f = Fixture::new();
    let mut e = Engine::open(&f.base.join("db"), Arc::new(DenyMoves)).unwrap();
    let file = install_cache(&f, false);
    let cfg = f.repo.join("tsconfig.json");
    let saved = f.base.join("retained-config");
    fs::rename(&cfg, &saved).unwrap();
    std::os::unix::fs::symlink(&saved, &cfg).unwrap();
    assert!(cache_selection(&mut e, &f).1.is_empty());
    fs::remove_file(&cfg).unwrap();
    fs::rename(saved, &cfg).unwrap();
    let src = f.repo.join("src");
    fs::create_dir(&src).unwrap();
    fs::rename(f.repo.join("index.ts"), src.join("index.ts")).unwrap();
    for path in [&cfg, &file] {
        let text = fs::read_to_string(path)
            .unwrap()
            .replace("index.ts", "src/index.ts");
        fs::write(path, text).unwrap();
    }
    let (id, ids) = cache_selection(&mut e, &f);
    assert_eq!(ids.len(), 1);
    let outside = f.base.join("other");
    fs::rename(&src, &outside).unwrap();
    std::os::unix::fs::symlink(&outside, &src).unwrap();
    assert!(e.preview_project(id, ids).is_err());
    assert!(cache_selection(&mut e, &f).1.is_empty());
}

#[test]
fn mixed_batch_dispatches_dmg_before_top_level_cache() {
    let f = Fixture::new();
    let mut e = Engine::open(&f.base.join("db"), Arc::new(DenyMoves)).unwrap();
    let cache = install_cache(&f, false);
    fs::write(f.repo.join(".gitignore"), "*.tsbuildinfo\n/release/\n").unwrap();
    fs::write(f.repo.join("release/lab-0.8.0.dmg"), image(b"older")).unwrap();
    let inv = e.project_inventory(f.repo.display().to_string()).unwrap();
    let mut files: Vec<_> = inv["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["selectable"] == true)
        .collect();
    files.sort_by_key(|r| r["kind"] != "编译缓存");
    assert_eq!(files.len(), 3);
    let plan = e
        .preview_project(
            inv["id"].as_str().unwrap().into(),
            files
                .iter()
                .map(|r| r["id"].as_str().unwrap().to_owned())
                .collect(),
        )
        .unwrap();
    let result = e
        .execute_project(plan["id"].as_str().unwrap().into())
        .unwrap();
    let receipts = result["receipts"].as_array().unwrap();
    assert_eq!(receipts[2]["path"], cache.to_str().unwrap());
    assert!(receipts.iter().all(|r| r["status"] == "待核实"));
}

#[test]
fn cache_roots_must_match_explicit_files_or_supported_scopes() {
    use serde_json::json;
    let f = Fixture::new();
    let mut e = Engine::open(&f.base.join("db"), Arc::new(DenyMoves)).unwrap();
    let cache = install_cache(&f, false);
    let config = f.repo.join("tsconfig.json");
    fs::create_dir(f.repo.join("src")).unwrap();
    fs::rename(f.repo.join("index.ts"), f.repo.join("src/index.ts")).unwrap();
    let mut build: serde_json::Value = serde_json::from_slice(&fs::read(&cache).unwrap()).unwrap();
    build["fileNames"][0] = json!("./src/index.ts");
    fs::write(&cache, build.to_string()).unwrap();
    for (mut scope, count) in [
        (
            json!({"include":["generated/**/*.ts"],"exclude":["src/index.ts"]}),
            0,
        ),
        (json!({"include":["generated"]}), 0),
        (json!({"include":["sr"]}), 0),
        (json!({"include":["src/**/*.ts"]}), 0),
        (json!({"exclude":["src/**/*"]}), 0),
        (json!({"include":["src"],"files":["src/index.ts"]}), 0),
        (json!({"files":["src/index.ts","other.ts"]}), 0),
        (json!({"include":["src"]}), 1),
        (json!({"include":["./src/**/*"]}), 1),
        (json!({}), 1),
        (json!({"files":["src/index.ts"]}), 1),
    ] {
        scope["compilerOptions"] = json!({"incremental":true,"noEmit":true});
        fs::write(&config, scope.to_string()).unwrap();
        assert_eq!(cache_selection(&mut e, &f).1.len(), count, "{scope}");
    }
    for bad in [
        json!([]),
        json!([0]),
        json!([1, 1]),
        json!([2]),
        json!([[1, 1]]),
        json!([1, [1, 1, 1, 1, 1]]),
        json!([[2, 1]]),
        json!([[1, u64::MAX]]),
    ] {
        build["root"] = bad;
        fs::write(&cache, build.to_string()).unwrap();
        assert!(cache_selection(&mut e, &f).1.is_empty(), "{build}");
    }
}

#[test]
fn cache_commit_rechecks_every_source_in_inclusive_root_ranges() {
    use serde_json::json;
    use sha2::{Digest, Sha256};
    let f = Fixture::new();
    let mut e = Engine::open(&f.base.join("db"), Arc::new(DenyMoves)).unwrap();
    let cache = install_cache(&f, false);
    let config = f.repo.join("tsconfig.json");
    let mut build: serde_json::Value = serde_json::from_slice(&fs::read(&cache).unwrap()).unwrap();
    let inputs = ["index.ts", "second.ts", "last.ts"];
    let hashes: Vec<_> = inputs
        .iter()
        .enumerate()
        .map(|(n, name)| {
            let contents = format!("export const x{n} = {n};\n");
            fs::write(f.repo.join(name), &contents).unwrap();
            format!("{:x}", Sha256::digest(contents))
        })
        .collect();
    fs::write(
        config,
        json!({"compilerOptions":{"incremental":true,"noEmit":true},"files":inputs}).to_string(),
    )
    .unwrap();
    build["fileNames"] = json!(inputs.map(|name| format!("./{name}")));
    build["fileInfos"] = json!(hashes);
    build["root"] = json!([[1, 3]]);
    fs::write(&cache, build.to_string()).unwrap();
    let (id, ids) = cache_selection(&mut e, &f);
    assert_eq!(ids.len(), 1);
    let preview = e.preview_project(id, ids).unwrap();
    fs::write(f.repo.join("second.ts"), "export const x1 = 9;\n").unwrap();
    let result = e
        .execute_project(preview["id"].as_str().unwrap().into())
        .unwrap();
    assert_eq!(result["receipts"][0]["status"], "已跳过");
    assert_eq!(fs::read_to_string(&cache).unwrap(), build.to_string());
    assert!(cache_selection(&mut e, &f).1.is_empty());
}

#[test]
fn cache_root_count_and_total_source_bytes_are_bounded() {
    use serde_json::json;
    use sha2::{Digest, Sha256};
    let f = Fixture::new();
    let mut e = Engine::open(&f.base.join("db"), Arc::new(DenyMoves)).unwrap();
    let cache = install_cache(&f, false);
    let config = f.repo.join("tsconfig.json");
    for (count, size, expected) in [
        (129usize, 32usize, 0),
        (3, 3 * 1024 * 1024, 0),
        (3, 2 * 1024 * 1024, 1),
    ] {
        let contents = vec![b' '; size];
        let hash = format!("{:x}", Sha256::digest(&contents));
        let mut names = vec![];
        for i in 0..count {
            let name = format!("./file{i}.ts");
            fs::write(f.repo.join(&name), &contents).unwrap();
            names.push(name);
        }
        fs::write(
            &config,
            json!({"compilerOptions":{"incremental":true,"noEmit":true},"files":names}).to_string(),
        )
        .unwrap();
        fs::write(&cache,json!({"version":"5.9.3","fileNames":names,"fileInfos":vec![hash;count],"root":[[1,count]]}).to_string()).unwrap();
        assert_eq!(
            cache_selection(&mut e, &f).1.len(),
            expected,
            "{count} x {size}"
        );
    }
}

#[test]
fn names_and_versions_do_not_prove_disk_image_format() {
    let f = Fixture::new();
    let mut e = Engine::open(&f.base.join("db"), Arc::new(DenyMoves)).unwrap();
    for bytes in [b"handwritten".to_vec(), vec![0u8; 1536], {
        let mut bytes = image(b"torn");
        bytes[1240..1248].fill(255);
        bytes
    }] {
        fs::write(f.target(), bytes).unwrap();
        let inv = e.project_inventory(f.repo.display().to_string()).unwrap();
        assert!(inv["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["selectable"] == false));
    }
    fs::write(f.target(), image(b"selected")).unwrap();
    fs::write(f.repo.join("release/lab-2.0.0.dmg"), b"broken").unwrap();
    let inv = e.project_inventory(f.repo.display().to_string()).unwrap();
    assert!(inv["items"]
        .as_array()
        .unwrap()
        .iter()
        .all(|row| row["selectable"] == false));
}
