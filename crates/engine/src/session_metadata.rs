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
pub(super) fn branch_evidence(root: &Path, branch: &str) -> Value {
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
