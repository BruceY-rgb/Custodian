//! Gemini CLI 0.37 session discovery: `~/.gemini/tmp/<slug>/chats/session-*.json`.
//! Header-only and read-only. The chat body (`messages`) is never read, and nothing here can
//! archive, delete or restore a record. The process sampler cannot see Gemini CLI, which runs
//! inside `node` and is not named in any process field Custodian reads.
use super::*;
use std::io::{BufRead, BufReader};

pub(super) const SOURCE: &str = "Gemini CLI";

pub(super) fn root() -> Option<PathBuf> {
    Some(std::env::home_dir()?.join(".gemini").join("tmp"))
}

/// Records live two levels down: `<root>/<slug>/chats/`. Nothing else is walked.
pub(super) fn descend(root: &Path, dir: &Path) -> bool {
    match dir.strip_prefix(root).map(|p| p.components().count()) {
        Ok(1) => true,
        Ok(2) => dir.file_name().is_some_and(|n| n == "chats"),
        _ => false,
    }
}

pub(super) fn record_stem(name: &str) -> Option<&str> {
    name.strip_prefix("session-")?.strip_suffix(".json")?;
    name.strip_suffix(".json")
}

/// Reads only the lines before `"messages"`: the session ID and the project hash. A record whose
/// first line is not a bare `{` is another layout (JSON Lines, minified) and is not guessed at.
fn header(path: &Path) -> Result<(Uuid, String), &'static str> {
    const BAD: &str = "记录头部不可读或格式未验证";
    let file = fs::File::open(path).map_err(|_| BAD)?;
    let mut lines = BufReader::new(file.take(16 * 1024)).lines();
    if lines.next().and_then(Result::ok).as_deref().map(str::trim) != Some("{") {
        return Err(BAD);
    }
    let (mut id, mut project) = (None, None);
    for line in lines.map_while(Result::ok) {
        let line = line.trim();
        if line.starts_with("\"messages\"") {
            break;
        }
        let Some((key, value)) = line.split_once(": ") else {
            continue;
        };
        let value = serde_json::from_str::<String>(value.trim_end_matches(',')).ok();
        match key {
            "\"sessionId\"" => id = value.and_then(|v| Uuid::parse_str(&v).ok()),
            "\"projectHash\"" => project = value,
            _ => {}
        }
    }
    match (id.filter(|u| !u.is_nil()), project) {
        (Some(id), Some(project)) => Ok((id, project)),
        _ => Err(BAD),
    }
}

pub(super) fn row(path: &Path, stem: &str) -> Result<Value, &'static str> {
    let (id, project_hash) = header(path)?;
    // The file name ends with the first eight characters of the session ID.
    if !id.to_string().starts_with(stem.rsplit('-').next().unwrap_or("")) {
        return Err("记录头部 ID 与文件名不一致");
    }
    // `.project_root` names the project; the record's own hash must agree with it.
    let cwd = path
        .parent()
        .and_then(Path::parent)
        .map(|slug| slug.join(".project_root"))
        .filter(|file| fs::symlink_metadata(file).is_ok_and(|m| m.is_file()))
        .and_then(|file| fs::read_to_string(file).ok())
        .map(|text| text.trim().to_owned())
        .filter(|text| Path::new(text).is_absolute());
    if let Some(cwd) = &cwd {
        let expected: String = Sha256::digest(cwd.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
        if expected != project_hash {
            return Err("记录的项目标识与 .project_root 不一致");
        }
    }
    Ok(json!({
        "nativeId": id.to_string(),
        "cwd": cwd,
        "cwdFromHeader": cwd.is_some(),
        "evidence": if cwd.is_some() { "已核对记录头部、文件名和项目标识，未读取对话内容" } else { "已核对记录头部和文件名，项目路径未登记" },
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::history_checked;

    const SECRET: &str = "PRIVATE-CHAT-TEXT";

    struct Home(PathBuf);
    impl Home {
        fn new() -> Self {
            let home = std::env::temp_dir().join(Uuid::new_v4().to_string());
            fs::create_dir_all(home.join(".gemini/tmp")).unwrap();
            Home(home)
        }
        fn root(&self) -> PathBuf {
            self.0.join(".gemini/tmp")
        }
        /// A project slug with its `.project_root`, as Gemini CLI lays it out.
        fn project(&self, slug: &str, cwd: &str) -> PathBuf {
            let dir = self.root().join(slug);
            fs::create_dir_all(dir.join("chats")).unwrap();
            fs::write(dir.join(".project_root"), cwd).unwrap();
            dir
        }
    }
    impl Drop for Home {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn hash(cwd: &str) -> String {
        Sha256::digest(cwd.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
    }
    /// The 0.37 layout: pretty-printed object, header keys before `messages`.
    fn record(sid: &Uuid, project_hash: &str, messages: &str) -> String {
        format!(
            "{{\n  \"sessionId\": \"{sid}\",\n  \"projectHash\": \"{project_hash}\",\n  \"startTime\": \"2026-01-01T00:00:00.000Z\",\n  \"lastUpdated\": \"2026-01-01T00:05:00.000Z\",\n  \"messages\": [{messages}],\n  \"kind\": \"main\"\n}}"
        )
    }
    fn write(dir: &Path, sid: &Uuid, project_hash: &str, messages: &str) -> PathBuf {
        let path = dir.join(format!("chats/session-2026-01-01T00-00-{}.json", &sid.to_string()[..8]));
        fs::write(&path, record(sid, project_hash, messages)).unwrap();
        path
    }
    fn scan(home: &Home) -> (Vec<Value>, Vec<Value>, usize) {
        history_checked(SOURCE, &home.root(), &|_| Ok(())).unwrap()
    }

    #[test]
    fn a_started_session_is_found_with_a_verified_project() {
        let home = Home::new();
        let cwd = "/work/alpha";
        let dir = home.project("alpha", cwd);
        let sid = Uuid::new_v4();
        let path = write(&dir, &sid, &hash(cwd), "");
        let (rows, pending, skipped) = scan(&home);
        assert_eq!((rows.len(), pending.len(), skipped), (1, 0, 0));
        let row = &rows[0];
        assert_eq!(row["source"], SOURCE);
        assert_eq!(row["nativeId"], sid.to_string());
        assert_eq!(row["cwd"], cwd);
        assert_eq!(row["path"], path.to_str().unwrap());
        assert_eq!(row["storage"], "json");
    }

    #[test]
    fn a_running_session_never_exposes_chat_text() {
        let home = Home::new();
        let cwd = "/work/alpha";
        let dir = home.project("alpha", cwd);
        write(&dir, &Uuid::new_v4(), &hash(cwd), &format!("{{\"type\":\"user\",\"content\":\"{SECRET}\"}}"));
        let (rows, pending, _) = scan(&home);
        let shown = serde_json::to_string(&(&rows, &pending)).unwrap();
        assert!(!shown.contains(SECRET));
        assert_eq!(rows.len(), 1);
    }

    #[test]
    fn concurrent_sessions_in_one_project_stay_distinct() {
        let home = Home::new();
        let cwd = "/work/alpha";
        let dir = home.project("alpha", cwd);
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        write(&dir, &a, &hash(cwd), "");
        write(&dir, &b, &hash(cwd), "");
        let (rows, _, _) = scan(&home);
        let mut ids: Vec<_> = rows.iter().map(|r| r["nativeId"].as_str().unwrap().to_owned()).collect();
        ids.sort();
        let mut want = vec![a.to_string(), b.to_string()];
        want.sort();
        assert_eq!(ids, want);
        assert_ne!(rows[0]["sessionKey"], rows[1]["sessionKey"]);
    }

    #[test]
    fn a_removed_record_is_gone_on_the_next_scan() {
        let home = Home::new();
        let cwd = "/work/alpha";
        let dir = home.project("alpha", cwd);
        let path = write(&dir, &Uuid::new_v4(), &hash(cwd), "");
        assert_eq!(scan(&home).0.len(), 1);
        fs::remove_file(path).unwrap();
        assert_eq!(scan(&home).0.len(), 0);
    }

    #[test]
    fn a_project_hash_that_disagrees_with_project_root_is_not_attributed() {
        let home = Home::new();
        let dir = home.project("alpha", "/work/alpha");
        write(&dir, &Uuid::new_v4(), &hash("/work/other"), "");
        let (rows, pending, _) = scan(&home);
        assert!(rows.is_empty());
        assert_eq!(pending.len(), 1);
    }

    #[test]
    fn unreadable_or_unsupported_records_are_reported_not_guessed() {
        let home = Home::new();
        let dir = home.project("alpha", "/work/alpha");
        let chats = dir.join("chats");
        fs::write(chats.join("session-2026-01-01T00-00-aaaaaaaa.json"), "{ not json").unwrap();
        // Later releases write JSON Lines; a single dense line is not the verified layout.
        fs::write(chats.join("session-2026-01-01T00-00-bbbbbbbb.json"), "{\"sessionId\":\"x\"}\n").unwrap();
        let (rows, pending, _) = scan(&home);
        assert!(rows.is_empty());
        assert_eq!(pending.len(), 2);
    }

    #[test]
    fn a_session_without_project_root_is_kept_but_has_no_project() {
        let home = Home::new();
        let dir = home.root().join("loose");
        fs::create_dir_all(dir.join("chats")).unwrap();
        write(&dir, &Uuid::new_v4(), &hash("/work/alpha"), "");
        let (rows, _, _) = scan(&home);
        assert_eq!(rows.len(), 1);
        assert!(rows[0]["cwd"].is_null());
    }

    #[test]
    fn only_slug_chats_directories_are_walked() {
        let home = Home::new();
        let dir = home.project("alpha", "/work/alpha");
        fs::create_dir_all(dir.join("other")).unwrap();
        fs::write(
            dir.join("other/session-2026-01-01T00-00-cccccccc.json"),
            record(&Uuid::new_v4(), &hash("/work/alpha"), ""),
        )
        .unwrap();
        assert_eq!(scan(&home).0.len(), 0);
        let root = home.root();
        assert!(descend(&root, &root.join("alpha")));
        assert!(descend(&root, &root.join("alpha/chats")));
        assert!(!descend(&root, &root.join("alpha/other")));
        assert!(!descend(&root, &root.join("alpha/chats/deeper")));
    }

    #[test]
    fn only_session_json_names_are_records() {
        assert!(record_stem("session-2026-01-01T00-00-aaaaaaaa.json").is_some());
        assert!(record_stem("logs.json").is_none());
        assert!(record_stem("session-x.jsonl").is_none());
    }
}
