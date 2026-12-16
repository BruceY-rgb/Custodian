#![cfg(target_os = "macos")]
//! Build output and agent worktrees, always inside a disposable repository.
use custodian_engine::Engine;
use custodian_platform::NativePlatform;
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    time::{Duration, SystemTime},
};

const DAY: u64 = 86_400;

fn git(dir: &Path, args: &[&str]) {
    let old = (SystemTime::now() - Duration::from_secs(30 * DAY))
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let output = Command::new("/usr/bin/git")
        .args(["-c", "user.name=QA", "-c", "user.email=qa@example.invalid"])
        .args(args)
        .current_dir(dir)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env("GIT_COMMITTER_DATE", format!("{old} +0000"))
        .env("GIT_AUTHOR_DATE", format!("{old} +0000"))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{args:?} {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn age(path: &Path, days: u64) {
    if path.is_dir() {
        for entry in fs::read_dir(path).unwrap() {
            age(&entry.unwrap().path(), days);
        }
        return;
    }
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(SystemTime::now() - Duration::from_secs(days * DAY))
        .unwrap();
}

fn cargo_output(project: &Path) -> PathBuf {
    fs::create_dir_all(project.join("target/debug/deps")).unwrap();
    fs::write(project.join("Cargo.toml"), "[package]\nname=\"lab\"\n").unwrap();
    let target = project.join("target");
    fs::write(
        target.join("CACHEDIR.TAG"),
        "Signature: 8a477f597d28d172789f06886806bc55\n",
    )
    .unwrap();
    fs::write(target.join(".rustc_info.json"), "{}").unwrap();
    fs::write(target.join("debug/deps/lab.o"), vec![7; 64 * 1024]).unwrap();
    target
}

struct Lab {
    base: PathBuf,
    repo: PathBuf,
}
impl Lab {
    fn new() -> Self {
        let base = PathBuf::from(std::env::var_os("CUSTODIAN_TEST_FOLDERS").unwrap());
        let repo = base.join("app");
        fs::create_dir_all(&repo).unwrap();
        git(&base, &["init", "-q", "--bare", "remote.git"]);
        git(&repo, &["init", "-q", "-b", "main"]);
        fs::write(
            repo.join(".gitignore"),
            "target/\n.next/\nnode_modules/\n.env\n/data/\n/.claude/\n",
        )
        .unwrap();
        fs::write(repo.join("package.json"), r#"{"dependencies":{"next":"16"}}"#).unwrap();
        fs::write(repo.join("source.txt"), "retained").unwrap();
        fs::write(repo.join(".env"), "KEY=sample").unwrap();
        cargo_output(&repo);
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-qm", "fixture"]);
        git(&repo, &["remote", "add", "origin", "../remote.git"]);
        git(&repo, &["push", "-q", "origin", "main"]);
        let sessions = base.join("codex/sessions");
        fs::create_dir_all(&sessions).unwrap();
        fs::create_dir_all(base.join("claude/projects")).unwrap();
        let id = "7b8a0b59-3ac5-4dbf-a60a-6537734d1f22";
        fs::write(
            sessions.join(format!("rollout-{id}.jsonl")),
            json!({"type":"session_meta","payload":{"id":id,"cwd":repo}}).to_string(),
        )
        .unwrap();
        Self { base, repo }
    }
    fn worktree(&self, name: &str) -> PathBuf {
        let path = self.repo.join(".claude/worktrees").join(name);
        git(
            &self.repo,
            &["worktree", "add", "-q", "-b", name, path.to_str().unwrap()],
        );
        self.settle(&path, name, 30);
        path
    }
    fn settle(&self, path: &Path, name: &str, days: u64) {
        age(path, days);
        age(&self.repo.join(".git/worktrees").join(name).join("HEAD"), days);
    }
    fn open(&self) -> Engine {
        Engine::open(&self.base.join("db"), Arc::new(NativePlatform::default())).unwrap()
    }
    fn scan(&self, e: &mut Engine) -> Value {
        let w = e.scan_workspace(vec!["Codex".into()]).unwrap();
        e.scan_recommendations(&w["scans"][0].clone(), &|| Ok(()))
            .unwrap()
    }
}

/// Discovery reads profile locations from the environment, so use a child process.
fn isolated(name: &str) -> bool {
    if std::env::var_os("CUSTODIAN_TEST_FOLDERS").is_some() {
        return true;
    }
    let base = std::env::temp_dir().canonicalize().unwrap().join(format!(
        "custodian-{name}-{}",
        std::process::id()
    ));
    fs::create_dir(&base).unwrap();
    let passed = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "--include-ignored", "--nocapture", name])
        .env("CUSTODIAN_TEST_FOLDERS", &base)
        .env("CODEX_HOME", base.join("codex"))
        .env("CLAUDE_CONFIG_DIR", base.join("claude"))
        .status()
        .unwrap()
        .success();
    fs::remove_dir_all(&base).unwrap();
    assert!(passed);
    false
}

fn item<'a>(report: &'a Value, path: &str) -> Option<&'a Value> {
    report["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["path"] == path)
}
fn kept(report: &Value, name: &str) -> String {
    report["retained"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| {
            i["location"].as_str().is_some_and(|p| p.ends_with(name)) || i["path"] == name
        })
        .unwrap_or_else(|| panic!("{name} missing in {report}"))["reason"]
        .as_str()
        .unwrap()
        .into()
}

#[test]
fn only_clean_pushed_idle_agent_worktrees_are_offered() {
    if !isolated("only_clean_pushed_idle_agent_worktrees_are_offered") {
        return;
    }
    let lab = Lab::new();
    let idle = lab.worktree("idle");
    let nested = lab.worktree("nested");
    fs::create_dir(nested.join("node_modules")).unwrap();
    fs::write(nested.join("node_modules/notes.md"), "only copy").unwrap();
    lab.settle(&nested, "nested", 30);
    fs::write(idle.join(".env"), "KEY=sample").unwrap();
    lab.settle(&idle, "idle", 30);

    for (name, flag) in [("skip", "--skip-worktree"), ("assume", "--assume-unchanged")] {
        let path = lab.worktree(name);
        git(&path, &["update-index", flag, "source.txt"]);
        fs::write(path.join("source.txt"), "only change").unwrap();
        lab.settle(&path, name, 30);
    }
    let alias = lab.worktree("alias");
    fs::create_dir(alias.join("private")).unwrap();
    fs::write(alias.join("private/note"), "only copy").unwrap();
    std::os::unix::fs::symlink(alias.join("private"), lab.repo.join("private")).unwrap();
    lab.settle(&alias, "alias", 30);
    let edited = lab.worktree("edited");
    fs::write(edited.join("source.txt"), "changed").unwrap();
    lab.settle(&edited, "edited", 30);
    let untracked = lab.worktree("untracked");
    fs::write(untracked.join("notes.txt"), "only copy").unwrap();
    lab.settle(&untracked, "untracked", 30);
    let unpushed = lab.worktree("unpushed");
    git(&unpushed, &["commit", "-q", "--allow-empty", "-m", "local only"]);
    lab.settle(&unpushed, "unpushed", 30);
    let data = lab.worktree("localdata");
    fs::create_dir(data.join("data")).unwrap();
    fs::write(data.join("data/app.db"), "only copy").unwrap();
    lab.settle(&data, "localdata", 30);
    let secret = lab.worktree("secret");
    fs::write(secret.join(".env"), "KEY=different").unwrap();
    lab.settle(&secret, "secret", 30);
    let recent = lab.worktree("recent");
    lab.settle(&recent, "recent", 2);
    let locked = lab.worktree("locked");
    git(&lab.repo, &["worktree", "lock", locked.to_str().unwrap()]);
    let busy = lab.worktree("busy");
    let held = fs::File::open(busy.join("source.txt")).unwrap();
    // A worktree the person placed elsewhere is never the agent's to clean.
    let own = lab.base.join("mine");
    git(
        &lab.repo,
        &["worktree", "add", "-q", "-b", "mine", own.to_str().unwrap()],
    );
    age(&own, 30);

    let mut e = lab.open();
    let report = lab.scan(&mut e);
    let offered: Vec<_> = report["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["kind"] == "闲置工作树")
        .collect();
    assert_eq!(offered.len(), 1, "{report}");
    assert_eq!(offered[0]["path"], "idle");
    assert_eq!(offered[0]["suggested"], false);
    assert_eq!(offered[0]["branch"], "idle");
    for (name, reason) in [
        ("alias", "本地文件：private/note"),
        ("skip", "Git 索引"),
        ("assume", "Git 索引"),
        ("nested", "本地文件：node_modules"),
        ("edited", "有未提交的改动"),
        ("untracked", "本地文件：notes.txt"),
        ("unpushed", "尚未推送"),
        ("localdata", "本地文件：data"),
        ("secret", "本地文件：.env"),
        ("recent", "未满 7 天"),
        ("locked", "已锁定"),
        ("busy", "正在这个工作树里运行"),
    ] {
        assert!(kept(&report, name).contains(reason), "{name}: {report}");
    }
    assert!(!report["items"].to_string().contains("mine"));

    // The same proof must still hold at the moment of the move.
    let plan = e
        .preview_project(
            report["id"].as_str().unwrap().into(),
            vec![offered[0]["id"].as_str().unwrap().into()],
        )
        .unwrap();
    fs::write(idle.join("late.txt"), "new work").unwrap();
    let result = e
        .execute_project(plan["id"].as_str().unwrap().into())
        .unwrap();
    assert_eq!(result["receipts"][0]["status"], "已跳过", "{result}");
    assert!(idle.join("late.txt").exists());
    drop(held);
}

#[test]
fn build_output_needs_its_generator_git_and_idle_proof() {
    if !isolated("build_output_needs_its_generator_git_and_idle_proof") {
        return;
    }
    let lab = Lab::new();
    let target = lab.repo.join("target");
    age(&target, 20);
    // Blocks also linked from elsewhere are not freed by this folder.
    let inner = target.join("debug/deps/lab.o");
    fs::write(target.join("debug/shared.o"), vec![5; 128 * 1024]).unwrap();
    fs::hard_link(target.join("debug/shared.o"), lab.base.join("outside.o")).unwrap();
    fs::hard_link(&inner, target.join("debug/lab.o")).unwrap();
    age(&target, 20);
    // A folder merely named target proves nothing.
    fs::create_dir_all(lab.repo.join("lib/target")).unwrap();
    fs::write(lab.repo.join("lib/target/notes"), "mine").unwrap();
    let shipped = cargo_output(&lab.repo.join("desktop"));
    fs::create_dir_all(shipped.join("release/bundle/macos")).unwrap();
    fs::write(shipped.join("release/bundle/macos/app"), "app").unwrap();
    age(&shipped, 20);
    let next = lab.repo.join(".next");
    fs::create_dir(&next).unwrap();
    fs::write(next.join("BUILD_ID"), "x").unwrap();

    let mut e = lab.open();
    let report = lab.scan(&mut e);
    let retained = |e: &mut Engine, report: &Value, path: &str| {
        assert!(item(report, path).is_none());
        let row = report["retained"].as_array().unwrap().iter()
            .find(|i| i["path"] == path).unwrap().clone();
        assert_eq!(row["selectable"], false);
        assert!(e.preview_project(report["id"].as_str().unwrap().into(),
            vec![row["id"].as_str().unwrap().into()]).is_err());
        row
    };
    let build = retained(&mut e, &report, "target");
    let (bytes, occupied) = (
        build["bytes"].as_u64().unwrap(),
        build["occupied"].as_u64().unwrap(),
    );
    assert!(bytes >= 64 * 1024, "{build}");
    assert!(occupied >= bytes + 128 * 1024, "{build}");
    let packaged = retained(&mut e, &report, "desktop/target");
    assert_eq!(packaged["suggested"], false);
    assert!(packaged["reason"].as_str().unwrap().contains("打包好的应用"));
    assert!(item(&report, "lib/target").is_none());
    assert!(kept(&report, ".next").contains("刚刚更新过"));

    age(&next, 1);
    let held = fs::File::open(next.join("BUILD_ID")).unwrap();
    assert!(kept(&lab.scan(&mut e), ".next").contains("正在使用"));
    drop(held);
    let report = lab.scan(&mut e);
    assert_eq!(retained(&mut e, &report, ".next")["suggested"], false);
    for path in ["notes.md", ".env", "debug/deps/handwritten.o"] {
        fs::write(target.join(path), "only copy").unwrap();
        age(&target, 20);
        let report = lab.scan(&mut e);
        assert_eq!(retained(&mut e, &report, "target")["suggested"], false);
        assert_eq!(fs::read(target.join(path)).unwrap(), b"only copy");
        fs::remove_file(target.join(path)).unwrap();
    }

    git(&lab.repo, &["add", "-f", "target/debug/deps/lab.o"]);
    let report = lab.scan(&mut e);
    assert!(item(&report, "target").is_none());
    assert!(kept(&report, "target").contains("没有被 Git 忽略"));
}

#[test]
#[ignore = "requires macOS Foundation Trash access, only touches generated folders"]
fn native_folder_round_trip() {
    if !isolated("native_folder_round_trip") {
        return;
    }
    let lab = Lab::new();
    let target = lab.worktree("other");
    let idle = lab.worktree("idle");
    let mut e = lab.open();
    let report = lab.scan(&mut e);
    let ids: Vec<String> = report["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["id"].as_str().unwrap().into())
        .collect();
    assert_eq!(ids.len(), 2, "{report}");
    let plan = e
        .preview_project(report["id"].as_str().unwrap().into(), ids)
        .unwrap();
    let result = e
        .execute_project(plan["id"].as_str().unwrap().into())
        .unwrap();
    let receipts = result["receipts"].as_array().unwrap();
    assert!(
        receipts.iter().all(|r| r["status"] == "已移入废纸篓"),
        "{result}"
    );
    assert!(!target.exists() && !idle.exists());
    // Branch, commits and registration stay with the main repository.
    git(&lab.repo, &["rev-parse", "--verify", "-q", "refs/heads/idle"]);
    assert!(lab.repo.join(".git/worktrees/idle").is_dir());
    // Restoring works after a restart and never replaces a newer folder.
    drop(e);
    let mut e = lab.open();
    fs::create_dir(&target).unwrap();
    for r in receipts {
        let id: String = r["id"].as_str().unwrap().into();
        if r["path"].as_str() == target.to_str() {
            assert!(e.restore_project(id.clone()).is_err());
            fs::remove_dir(&target).unwrap();
        }
        assert_eq!(e.restore_project(id).unwrap()["status"], "已恢复");
    }
    assert_eq!(fs::read_to_string(target.join("source.txt")).unwrap(), "retained");
    assert_eq!(fs::read_to_string(idle.join("source.txt")).unwrap(), "retained");
    let status = Command::new("/usr/bin/git")
        .args(["status", "--porcelain"])
        .current_dir(&idle)
        .output()
        .unwrap();
    assert!(status.status.success() && status.stdout.is_empty());
}

/// Reads where macOS put an item. The engine keeps this private on purpose.
fn trashed(lab: &Lab, receipt: &Value) -> PathBuf {
    let output = Command::new("/usr/bin/sqlite3")
        .arg("-readonly")
        .arg(lab.base.join("db/custodian.sqlite3"))
        .arg(format!(
            "SELECT json_extract(token,'$.location') FROM project_actions WHERE id='{}'",
            receipt["id"].as_str().unwrap()
        ))
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    PathBuf::from(String::from_utf8(output.stdout).unwrap().trim_end())
}

fn clean(e: &mut Engine, report: &Value) -> Vec<Value> {
    let ids = report["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["id"].as_str().unwrap().into())
        .collect();
    let plan = e
        .preview_project(report["id"].as_str().unwrap().into(), ids)
        .unwrap();
    let result = e
        .execute_project(plan["id"].as_str().unwrap().into())
        .unwrap();
    let receipts = result["receipts"].as_array().unwrap().clone();
    assert!(
        receipts.iter().all(|r| r["status"] == "已移入废纸篓"),
        "{result}"
    );
    receipts
}

#[test]
#[ignore = "requires macOS Foundation Trash access, only touches generated folders"]
fn native_receipts_follow_the_trash() {
    if !isolated("native_receipts_follow_the_trash") {
        return;
    }
    let lab = Lab::new();
    let target = lab.worktree("other");
    let mut e = lab.open();
    let state = |e: &mut Engine, id: &str| {
        let rows = e.project_receipts().unwrap();
        let row = rows.as_array().unwrap().iter().find(|r| r["id"] == id);
        row.unwrap().clone()
    };

    // Finder's own file does not count as a change.
    let report = lab.scan(&mut e);
    let moved = clean(&mut e, &report).remove(0);
    let id = moved["id"].as_str().unwrap();
    assert_eq!(state(&mut e, id)["canRestore"], true);
    fs::write(trashed(&lab, &moved).join(".DS_Store"), "view").unwrap();
    assert_eq!(e.restore_project(id.into()).unwrap()["status"], "已恢复");
    assert!(target.join("source.txt").exists());
    let view = target.join(".DS_Store");
    assert_eq!(fs::read(&view).unwrap(), b"view");
    fs::remove_file(view).unwrap();

    lab.settle(&target, "other", 30);
    // Put back outside the app.
    let report = lab.scan(&mut e);
    let moved = clean(&mut e, &report).remove(0);
    let id = moved["id"].as_str().unwrap();
    fs::rename(trashed(&lab, &moved), &target).unwrap();
    let row = state(&mut e, id);
    assert_eq!(row["status"], "已恢复", "{row}");
    assert_eq!(row["canRestore"], false);

    lab.settle(&target, "other", 30);
    // Emptying stopped halfway: the shell keeps its identity but not its files.
    let report = lab.scan(&mut e);
    let moved = clean(&mut e, &report).remove(0);
    let id = moved["id"].as_str().unwrap();
    fs::remove_file(trashed(&lab, &moved).join("source.txt")).unwrap();
    let row = e.restore_project(id.into()).unwrap();
    assert_eq!(row["status"], "内容不完整", "{row}");
    assert_eq!(row["canRestore"], false);
    assert!(!target.exists(), "an incomplete folder was left in the project");
    let shell = trashed(&lab, &moved);
    assert!(shell.symlink_metadata().is_ok());
    assert_eq!(state(&mut e, id)["status"], "内容不完整");

    // Emptied for good. Also true after a restart.
    fs::rename(&shell, lab.base.join("gone")).unwrap();
    drop(e);
    let mut e = lab.open();
    let row = state(&mut e, id);
    assert_eq!(row["status"], "已不在废纸篓", "{row}");
    assert_eq!(row["canRestore"], false);
    let row = e.restore_project(id.into()).unwrap();
    assert_eq!(row["status"], "已不在废纸篓");
    assert!(!target.exists());
}
