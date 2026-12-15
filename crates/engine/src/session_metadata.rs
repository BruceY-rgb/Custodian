use super::*;
use std::collections::HashMap;
use std::io::{BufRead, BufReader};

pub(super) type Index = HashMap<PathBuf, Value>;

pub(super) fn codex_index(root: &Path) -> Index {
    let mut index = Index::new();
    let Some(home) = root.parent() else {
        return index;
    };
    let file = home.join("state_5.sqlite");
    if !fs::symlink_metadata(&file).is_ok_and(|m| m.is_file()) {
        return index;
    }
    let Ok(db) = Connection::open_with_flags(file, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
    else {
        return index;
    };
    // The generated title may contain a verbatim prompt. Persist explicit names only.
    let queries = [
        "SELECT t.rollout_path,t.name,t.cwd,t.git_branch,t.updated_at,p.id,p.name,t.id
         FROM threads t LEFT JOIN projects p ON t.project_id=p.id",
        "SELECT rollout_path,NULL,cwd,git_branch,updated_at,NULL,NULL,id FROM threads",
        "SELECT rollout_path,NULL,cwd,NULL,NULL,NULL,NULL,id FROM threads",
        "SELECT t.rollout_path,t.name,t.cwd,t.git_branch,t.updated_at,p.id,p.name,NULL
         FROM threads t LEFT JOIN projects p ON t.project_id=p.id",
    ];
    let Some(mut stmt) = queries.iter().find_map(|q| db.prepare(q).ok()) else {
        return index;
    };
    if let Ok(rows) = stmt.query_map([], |r| {
        let path: String = r.get(0)?;
        let title: Option<String> = r.get(1)?;
        Ok((
            PathBuf::from(path),
            json!({
                "name":title.as_deref().and_then(short_title),
                "cwd":r.get::<_,Option<String>>(2)?,
                "branch":r.get::<_,Option<String>>(3)?,
                "activity":r.get::<_,Option<i64>>(4)?.and_then(|v| v.checked_mul(1000)),
                "projectId":r.get::<_,Option<String>>(5)?,
                "projectName":r.get::<_,Option<String>>(6)?,
                "nativeId":r.get::<_,Option<String>>(7)?
            }),
        ))
    }) {
        for (path, row) in rows.flatten() {
            index
                .entry(path)
                .and_modify(|old| old["ambiguous"] = json!(true))
                .or_insert(row);
        }
    }
    index
}

fn short_title(s: &str) -> Option<String> {
    let title = s.lines().map(str::trim).find(|s| !s.is_empty())?;
    Some(title.chars().take(120).collect())
}

pub(super) fn project_root(cwd: &str) -> PathBuf {
    let dir = Path::new(cwd);
    if dir.is_absolute() && !cwd.starts_with(r"\\") && !cwd.starts_with("//") {
        if let Some(base) = dir.ancestors().find(|p| p.join(".git").exists()) {
            return base.to_owned();
        }
    }
    dir.to_owned()
}

/// Only decode the first Codex metadata line. Never materialize a transcript
/// or infer anything about the rest of a frame from a valid prefix.
pub(super) fn compressed_header(path: &Path) -> Result<Option<Value>, &'static str> {
    const INVALID: &str = "压缩记录头部不可读或格式无效";
    const MAX_LINE: u64 = 512 * 1024;
    let file = fs::File::open(path).map_err(|_| INVALID)?;
    let mut input = BufReader::new(file.take(1024 * 1024));
    if !input
        .fill_buf()
        .map_err(|_| INVALID)?
        .starts_with(&[0x28, 0xb5, 0x2f, 0xfd])
    {
        return Err(INVALID);
    }
    let mut decoder = zstd::Decoder::with_buffer(input)
        .map_err(|_| INVALID)?
        .single_frame();
    decoder.window_log_max(23).map_err(|_| INVALID)?; // 8 MiB
    let mut line = Vec::new();
    BufReader::new(decoder.take(MAX_LINE + 1))
        .read_until(b'\n', &mut line)
        .map_err(|_| INVALID)?;
    if line.len() as u64 > MAX_LINE {
        return Err("压缩记录头部超出读取上限");
    }
    if line.is_empty() {
        return Ok(None);
    }
    #[derive(Deserialize)]
    struct Envelope {
        r#type: String,
        payload: Metadata,
    }
    #[derive(Deserialize)]
    struct Metadata {
        id: String,
        cwd: Option<String>,
        name: Option<String>,
        git: Option<Git>,
    }
    #[derive(Deserialize)]
    struct Git {
        branch: Option<String>,
    }
    let record: Envelope = serde_json::from_slice(&line).map_err(|_| INVALID)?;
    if record.r#type != "session_meta" {
        return Err(INVALID);
    }
    let meta = record.payload;
    Ok(Some(json!({
        "nativeId": meta.id,
        "cwd": meta.cwd,
        "name": meta.name.as_deref().and_then(short_title),
        "branch": meta.git.and_then(|git| git.branch)
    })))
}

pub(super) fn read_header(path: &Path, source: &str) -> Value {
    let mut data = json!({});
    let Ok(file) = fs::File::open(path) else {
        return data;
    };
    let reader = BufReader::new(file.take(512 * 1024));
    for line in reader.lines().take(64).map_while(Result::ok) {
        let Ok(v) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if source == "Codex" {
            if v["type"] == "session_meta" {
                let meta = &v["payload"];
                data["nativeId"] = meta["id"].clone();
                data["cwd"] = meta["cwd"].clone();
                data["branch"] = meta["git"]["branch"].clone();
                data["name"] = json!(meta["name"].as_str().and_then(short_title));
                break;
            }
        } else {
            if let Some(id) = v["sessionId"].as_str() {
                if data["nativeId"]
                    .as_str()
                    .is_some_and(|existing| existing != id)
                {
                    return json!({"ambiguous":true});
                }
                data["nativeId"] = json!(id);
            }
            if let Some(cwd) = v["cwd"].as_str().filter(|s| !s.is_empty()) {
                if let Some(previous) = data["cwd"].as_str() {
                    if previous != cwd && project_root(previous) != project_root(cwd) {
                        data["projectConflict"] = json!(true);
                    }
                }
                data["cwd"] = json!(cwd);
            }
            for (key, field) in [("gitBranch", "branch"), ("customTitle", "name")] {
                if let Some(val) = v[key].as_str().and_then(short_title) {
                    data[field] = json!(val);
                }
            }
        }
    }
    if data["projectConflict"] == true {
        data["cwd"] = Value::Null;
        data["branch"] = Value::Null;
    }
    data
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn codex_native_project_and_name_are_read_from_index() {
        let tmp = std::env::temp_dir().join(Uuid::new_v4().to_string());
        std::fs::create_dir(&tmp).unwrap();
        let db = Connection::open(tmp.join("state_5.sqlite")).unwrap();
        db.execute_batch("CREATE TABLE projects(id TEXT,name TEXT); CREATE TABLE threads(rollout_path TEXT,title TEXT,name TEXT,cwd TEXT,git_branch TEXT,updated_at INTEGER,project_id TEXT); INSERT INTO projects VALUES('p','Workspace'); INSERT INTO threads VALUES('sessions/date/file','Fallback','Fix sorting','/work/test','main',123,'p');").unwrap();
        drop(db);
        let data = codex_index(&tmp.join("sessions"));
        let row = &data[Path::new("sessions/date/file")];
        assert_eq!(row["name"], "Fix sorting");
        assert_eq!(row["projectName"], "Workspace");
        assert_eq!(row["activity"], 123000);
        fs::remove_dir_all(tmp).unwrap();
    }
}

// Compare local refs only. A missing remote HEAD or shallow history leaves the result unknown.
// One listing per repository answers every branch; only an open branch needs an ancestry check.
#[derive(Default)]
pub(super) struct Repos {
    map: HashMap<PathBuf, Option<Refs>>,
    /// git processes started, so a test can pin the cost.
    pub(super) spawns: usize,
}

struct Refs {
    origin_head: Option<String>,
    oids: HashMap<String, String>,
    shallow: Option<bool>,
}

fn git(root: &Path, args: &[&str]) -> Option<std::process::Output> {
    std::process::Command::new("git")
        .arg("--no-optional-locks")
        .arg("--no-replace-objects")
        .arg("-C")
        .arg(root)
        .args(args)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .ok()
}

fn read(repos: &mut Repos, root: &Path, args: &[&str]) -> Option<String> {
    repos.spawns += 1;
    git(root, args)
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|v| v.trim().to_owned())
}

fn list_refs(repos: &mut Repos, root: &Path) -> Option<Refs> {
    let listing = read(
        repos,
        root,
        &["for-each-ref", "--format=%(refname) %(objectname) %(symref)", "refs/heads", "refs/remotes/origin"],
    )?;
    let mut refs = Refs { origin_head: None, oids: HashMap::new(), shallow: None };
    for line in listing.lines() {
        let mut part = line.split(' ');
        let (Some(name), Some(oid)) = (part.next(), part.next()) else {
            continue;
        };
        match part.next().filter(|s| !s.is_empty()) {
            Some(target) if name == "refs/remotes/origin/HEAD" => {
                refs.origin_head = Some(target.to_owned())
            }
            Some(_) => {}
            None => {
                refs.oids.insert(name.to_owned(), oid.to_owned());
            }
        }
    }
    Some(refs)
}

fn shallow(repos: &mut Repos, root: &Path) -> Option<bool> {
    if let Some(known) = repos.map.get(root)?.as_ref()?.shallow {
        return Some(known);
    }
    let answer = read(repos, root, &["rev-parse", "--is-shallow-repository"]).map(|v| v != "false");
    repos.map.get_mut(root)?.as_mut()?.shallow = answer;
    answer
}

pub(super) fn branch_evidence(root: &Path, branch: &str, repos: &mut Repos) -> Value {
    if !root.is_absolute() || !root.join(".git").exists() || branch.is_empty() {
        return Value::Null;
    }
    if !repos.map.contains_key(root) {
        let listed = list_refs(repos, root);
        repos.map.insert(root.to_owned(), listed);
    }
    let local = format!("refs/heads/{branch}");
    let Some(refs) = repos.map.get(root).and_then(Option::as_ref) else {
        return Value::Null;
    };
    // Anything the listing shows is a valid ref name; only an unlisted name needs git's own check.
    let listed = refs.oids.contains_key(&local);
    let target = refs.origin_head.clone();
    let head = refs.oids.get(&local).cloned();
    if !listed && read(repos, root, &["check-ref-format", &local]).is_none() {
        return Value::Null;
    }
    let Some(target) = target else {
        return Value::Null;
    };
    if target.strip_prefix("refs/remotes/origin/") == Some(branch) {
        return json!({"target":target,"state":"base"});
    }
    let refs = repos.map.get(root).and_then(Option::as_ref).unwrap();
    let base = if target.starts_with("refs/remotes/origin/") {
        refs.oids.get(&target).cloned()
    } else {
        None
    };
    let (head, base) = match (head, base) {
        (Some(h), Some(b)) => (h, b),
        // A target outside the listed namespaces is rare; ask git exactly as before.
        (h, None) if !target.starts_with("refs/remotes/origin/") => {
            let h = h.or_else(|| read(repos, root, &["rev-parse", "--verify", &local]));
            match (h, read(repos, root, &["rev-parse", "--verify", &target])) {
                (Some(h), Some(b)) => (h, b),
                _ => return Value::Null,
            }
        }
        _ => return Value::Null,
    };
    let code = if head == base {
        Some(0)
    } else {
        repos.spawns += 1;
        git(root, &["merge-base", "--is-ancestor", &head, &base]).and_then(|o| o.status.code())
    };
    let state = match code {
        Some(0) => "merged",
        Some(1) if shallow(repos, root) == Some(false) => "open",
        _ => "unknown",
    };
    json!({"target":target,"head":head,"base":base,"state":state})
}

#[cfg(test)]
mod branch_tests {
    use super::*;
    use std::process::Command;

    fn sh(dir: &Path, args: &[&str]) {
        let ok = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok, "git {args:?}");
    }
    fn repo() -> PathBuf {
        let dir = std::env::temp_dir().join(Uuid::new_v4().to_string());
        fs::create_dir(&dir).unwrap();
        sh(&dir, &["init", "-q", "-b", "main"]);
        sh(&dir, &["commit", "-q", "--allow-empty", "-m", "a"]);
        sh(&dir, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
        sh(&dir, &["symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/main"]);
        sh(&dir, &["branch", "same"]); // equals origin/main -> merged
        sh(&dir, &["checkout", "-q", "-b", "ahead"]);
        sh(&dir, &["commit", "-q", "--allow-empty", "-m", "b"]); // not in origin/main -> open
        sh(&dir, &["checkout", "-q", "main"]);
        sh(&dir, &["commit", "-q", "--allow-empty", "-m", "c"]);
        sh(&dir, &["update-ref", "refs/remotes/origin/main", "HEAD"]); // `same` is now behind -> merged
        sh(&dir, &["branch", "feature/with-slash"]);
        dir
    }

    #[test]
    fn matches_the_per_branch_reference_for_every_ref_state() {
        let dir = repo();
        let mut repos = Repos::default();
        for branch in [
            "main", "same", "ahead", "feature/with-slash", "missing", "bad..name", "", "-x", "refs/heads/same", "HEAD",
        ] {
            assert_eq!(
                branch_evidence(&dir, branch, &mut repos),
                reference_branch_evidence(&dir, branch),
                "branch {branch:?}"
            );
        }
        let states: Vec<_> = ["main", "same", "ahead", "missing"]
            .iter()
            .map(|b| branch_evidence(&dir, b, &mut repos)["state"].clone())
            .collect();
        assert_eq!(states, [json!("base"), json!("merged"), json!("open"), Value::Null]);
        // A repository without origin/HEAD and a plain directory stay unknown.
        sh(&dir, &["update-ref", "-d", "refs/remotes/origin/HEAD"]);
        let mut fresh = Repos::default();
        assert_eq!(branch_evidence(&dir, "same", &mut fresh), reference_branch_evidence(&dir, "same"));
        assert!(branch_evidence(&dir, "same", &mut fresh).is_null());
        let plain = std::env::temp_dir().join(Uuid::new_v4().to_string());
        fs::create_dir(&plain).unwrap();
        assert!(branch_evidence(&plain, "main", &mut Repos::default()).is_null());
        fs::remove_dir_all(dir).unwrap();
        fs::remove_dir_all(plain).unwrap();
    }

    #[test]
    fn a_repository_costs_one_listing_however_many_branches_ask() {
        let dir = repo();
        let mut repos = Repos::default();
        for branch in ["main", "same", "ahead", "feature/with-slash"] {
            branch_evidence(&dir, branch, &mut repos);
        }
        // 1 listing + 1 merge-base each for `same` (behind) and `ahead` + 1 shallow check; `main` and the
        // slash branch (equal to origin/main) need none. The old code spent about 5 per branch.
        assert!(repos.spawns <= 4, "spawned {} git processes", repos.spawns);
        let before = repos.spawns;
        for branch in ["same", "ahead", "main"] {
            branch_evidence(&dir, branch, &mut repos);
        }
        assert_eq!(repos.spawns, before + 2, "only the two ancestry checks repeat");
        fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(test)]
// Compare local refs only. A missing remote HEAD or shallow history leaves the result unknown.
fn reference_branch_evidence(root: &Path, branch: &str) -> Value {
    if !root.is_absolute() || !root.join(".git").exists() || branch.is_empty() {
        return Value::Null;
    }
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .arg("--no-optional-locks")
            .arg("--no-replace-objects")
            .arg("-C")
            .arg(root)
            .args(args)
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env("GIT_ALLOW_PROTOCOL", "")
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .output()
            .ok()
    };
    let read = |args: &[&str]| {
        git(args)
            .filter(|o| o.status.success())
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .map(|v| v.trim().to_owned())
    };
    let local = format!("refs/heads/{branch}");
    if read(&["check-ref-format", &local]).is_none() {
        return Value::Null;
    }
    let Some(target) = read(&["symbolic-ref", "--quiet", "refs/remotes/origin/HEAD"]) else {
        return Value::Null;
    };
    if target.strip_prefix("refs/remotes/origin/") == Some(branch) {
        return json!({"target":target,"state":"base"});
    }
    let (Some(head), Some(base)) = (
        read(&["rev-parse", "--verify", &local]),
        read(&["rev-parse", "--verify", &target]),
    ) else {
        return Value::Null;
    };
    let state = match git(&["merge-base", "--is-ancestor", &head, &base])
        .and_then(|o| o.status.code())
    {
        Some(0) => "merged",
        Some(1) if read(&["rev-parse", "--is-shallow-repository"]).as_deref() == Some("false") => {
            "open"
        }
        _ => "unknown",
    };
    json!({"target":target,"head":head,"base":base,"state":state})
}
