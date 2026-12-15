//! Native history actions are scoped to one UUID selected in the latest authorized scan.
//! The only mutations of Codex data are performed by its version-checked CLI.
use super::*;
use std::{
    io::{BufRead, BufReader, Seek, SeekFrom},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

fn instance() -> &'static str {
    static INSTANCE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    INSTANCE.get_or_init(id)
}
const VERSION: &str = "codex-cli 0.169.0";
const JOURNAL: &str = "CREATE TABLE IF NOT EXISTS native_history_actions(
    id TEXT PRIMARY KEY, profile TEXT NOT NULL, thread TEXT NOT NULL, action TEXT NOT NULL,
    state TEXT NOT NULL, plan TEXT NOT NULL, receipt TEXT, prior TEXT, created INTEGER NOT NULL);
    CREATE UNIQUE INDEX IF NOT EXISTS native_history_inflight ON native_history_actions(profile,thread) WHERE state='running';";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Target {
    name: String,
    thread_id: String,
    path: PathBuf,
    profile: PathBuf,
    profile_key: String,
    cwd: PathBuf,
    binary: PathBuf,
    identity: FileIdentity,
    source: String,
}

struct Indexed {
    path: PathBuf,
    cwd: PathBuf,
    archived: bool,
}
fn index(profile: &Path, thread: &str) -> PResult<Option<Indexed>> {
    let file = profile.join("state_5.sqlite");
    if !fs::symlink_metadata(&file).map_err(err)?.is_file() {
        return Err("原生线程索引不可用".into());
    }
    let db = Connection::open_with_flags(file, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(err)?;
    let found = db
        .query_row(
            "SELECT rollout_path,cwd,archived,is_pinned,attached_thread_parent_id IS NOT NULL
        FROM threads WHERE id=?",
            [thread],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, bool>(2)?,
                    r.get::<_, bool>(3)?,
                    r.get::<_, bool>(4)?,
                ))
            },
        )
        .optional()
        .map_err(err)?;
    let Some((path, cwd, archived, pinned, attached)) = found else {
        return Ok(None);
    };
    if pinned {
        return Err("原生线程已固定保留".into());
    }
    let related:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM thread_spawn_edges WHERE parent_thread_id=?1 OR child_thread_id=?1)
        OR EXISTS(SELECT 1 FROM threads WHERE attached_thread_parent_id=?1)",[thread],|r|r.get(0)).map_err(err)?;
    if related || attached {
        return Err("会话存在父子或附属线程，未验证独立处置范围".into());
    }
    Ok(Some(Indexed {
        path: path.into(),
        cwd: cwd.into(),
        archived,
    }))
}

fn codex_binary() -> PResult<PathBuf> {
    let mut dirs: Vec<_> = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .filter(|p| p.is_absolute())
        .collect();
    dirs.extend([
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
    ]);
    for dir in dirs {
        let Ok(bin) = fs::canonicalize(dir.join("codex")) else {
            continue;
        };
        if bin.extension().is_some_and(|s| s == "js") {
            if let Some(pkg) = bin.parent().and_then(Path::parent) {
                let native = pkg.join(
                    "node_modules/@openai/codex-darwin-arm64/vendor/aarch64-apple-darwin/bin/codex",
                );
                if native.is_file() {
                    return Ok(native);
                }
            }
        }
        if bin.is_file() {
            return Ok(bin);
        }
    }
    Err("未找到 Codex CLI".into())
}

fn native_command(
    bin: &Path,
    profile: &Path,
    args: &[&str],
    capture_version: bool,
) -> PResult<String> {
    let mut cmd = Command::new(bin);
    cmd.args(args)
        .env("CODEX_HOME", profile)
        .current_dir(profile)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(if capture_version {
            Stdio::piped()
        } else {
            Stdio::null()
        });
    let mut child = cmd.spawn().map_err(err)?;
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        match child.try_wait().map_err(err)? {
            Some(status) if status.success() => break,
            Some(status) => return Err(format!("Codex 原生命令退出状态 {status}")),
            None if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(25)),
            None => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Codex 原生命令超时，需复查现场".into());
            }
        }
    }
    let mut output = String::new();
    if let Some(out) = child.stdout {
        out.take(256).read_to_string(&mut output).map_err(err)?;
    }
    Ok(output.trim().into())
}

fn check_version(bin: &Path, app_data: &Path) -> PResult<()> {
    if !(cfg!(target_os = "macos") && cfg!(target_arch = "aarch64")) {
        return Err("该平台的原生历史动作尚未隔离验证".into());
    }
    let probe = app_data.join("tool-version");
    fs::create_dir_all(&probe).map_err(err)?;
    check_directory(&probe)?;
    let version = native_command(bin, &probe, &["--version"], true)?;
    if version != VERSION {
        return Err(format!("当前版本 {version}；已验证版本为 {VERSION}"));
    }
    Ok(())
}

fn native_uuid(path: &Path) -> PResult<String> {
    let stem = path
        .file_stem()
        .and_then(|p| p.to_str())
        .ok_or("记录文件名无效")?;
    let tail = stem
        .get(stem.len().saturating_sub(36)..)
        .ok_or("文件名不含会话 UUID")?;
    let parsed = Uuid::parse_str(tail).map_err(|_| "文件名不含已验证的会话 UUID")?;
    if parsed.to_string() != tail || !stem.starts_with("rollout-") {
        return Err("记录文件名无效".into());
    }
    Ok(parsed.to_string())
}
/// The CLI selects by UUID, so even an unindexed second rollout makes its
/// scope ambiguous. Only directory entries under the two native roots are read.
fn matching_records(profile: &Path, uuid: &str) -> PResult<Vec<PathBuf>> {
    let suffix = format!("{uuid}.jsonl");
    let compressed = format!("{suffix}.zst");
    let mut found = Vec::new();
    for root in ["sessions", "archived_sessions"] {
        let root = profile.join(root);
        match fs::symlink_metadata(&root) {
            Ok(m) if m.is_dir() => (),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(err(e)),
            _ => return Err("原生历史根不是普通目录".into()),
        }
        let mut stack = vec![root];
        while let Some(dir) = stack.pop() {
            check_directory(&dir)?;
            for entry in fs::read_dir(dir).map_err(err)? {
                let entry = entry.map_err(err)?;
                let ty = entry.file_type().map_err(err)?;
                let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                if ty.is_dir() {
                    stack.push(entry.path());
                } else if name.ends_with(&suffix) || name.ends_with(&compressed) {
                    if !ty.is_file() {
                        return Err("相同 UUID 的条目不是普通文件".into());
                    }
                    found.push(entry.path());
                    if found.len() > 1 {
                        return Err("活动和归档根中存在多份相同 UUID 的记录，无法独立处置".into());
                    }
                }
            }
        }
    }
    Ok(found)
}
fn beneath(parent: &Path, file: &Path) -> PResult<()> {
    let rel = file
        .strip_prefix(parent)
        .map_err(|_| "原生路径不在已授权记录根内")?;
    check_directory(parent)?;
    let mut cur = parent.to_owned();
    for component in rel.components() {
        let std::path::Component::Normal(part) = component else {
            return Err("记录路径含非普通分量".into());
        };
        cur.push(part);
        if cur != file {
            check_directory(&cur)?;
        }
    }
    if !fs::symlink_metadata(file).map_err(err)?.is_file() {
        return Err("原生记录不是普通文件".into());
    }
    Ok(())
}

fn check_ended(path: &Path, id: &str, cwd: &Path) -> PResult<String> {
    let mut file = fs::File::open(path).map_err(err)?;
    let mut head = String::new();
    BufReader::new((&mut file).take(1024 * 1024))
        .read_line(&mut head)
        .map_err(err)?;
    let header: Value = parse(&head)?;
    let meta = &header["payload"];
    if header["type"] != "session_meta"
        || meta["id"] != id
        || meta["cwd"].as_str().map(Path::new) != Some(cwd)
    {
        return Err("原生索引与会话头部身份不一致".into());
    }
    let source = meta["source"]
        .as_str()
        .ok_or("子 Agent 或归属未明的会话不能独立处置")?;
    if !matches!(source, "cli" | "exec" | "vscode") {
        return Err(format!("未验证会话来源 {source}"));
    }
    let start = file
        .metadata()
        .map_err(err)?
        .len()
        .saturating_sub(2 * 1024 * 1024);
    file.seek(SeekFrom::Start(start)).map_err(err)?;
    let mut ended = None;
    for line in BufReader::new(file.take(2 * 1024 * 1024)).split(b'\n') {
        let Ok(event) = serde_json::from_slice::<Value>(&line.map_err(err)?) else {
            continue;
        };
        if event["type"] == "event_msg" {
            match event["payload"]["type"].as_str() {
                Some("task_started" | "turn_started") => ended = Some(false),
                Some("task_complete" | "turn_complete" | "turn_aborted") => ended = Some(true),
                _ => (),
            }
        }
    }
    if ended != Some(true) {
        return Err("最近原生事件未证实会话轮次已结束".into());
    }
    Ok(source.into())
}

fn check_open_writer(path: &Path) -> PResult<()> {
    let probe = Command::new("/usr/sbin/lsof")
        .args(["-n", "-P", "-F", "a", "--"])
        .arg(path)
        .stdin(Stdio::null())
        .output()
        .map_err(err)?;
    match probe.status.code() {
        Some(0)
            if String::from_utf8_lossy(&probe.stdout)
                .lines()
                .any(|l| matches!(l, "aw" | "au")) =>
        {
            Err("原生记录仍被打开写入".into())
        }
        Some(0) => Ok(()),
        Some(1) if probe.stdout.is_empty() && probe.stderr.is_empty() => Ok(()),
        _ => Err("无法核验原生记录的打开状态".into()),
    }
}
fn check_worktree(profile: &Path, cwd: &Path) -> PResult<()> {
    let cwd = fs::canonicalize(cwd).map_err(|_| "项目目录无法核验")?;
    if cwd.starts_with(profile.join("worktrees")) || cwd.starts_with(profile.join(".worktrees")) {
        return Err("Codex 托管工作树的归档联动尚待独立验证".into());
    }
    for dir in cwd.ancestors() {
        match fs::symlink_metadata(dir.join(".git")) {
            Ok(meta) if !meta.is_dir() => return Err("关联工作树的生命周期尚未验证".into()),
            Ok(_) => break,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(err(e)),
        }
    }
    Ok(())
}
fn action_label(method: &str) -> &'static str {
    match method {
        "archive" => "归档，可恢复",
        "delete" => "永久删除本地会话历史",
        _ => "取消归档",
    }
}
fn recovery(method: &str) -> &'static str {
    if method == "delete" {
        "Codex CLI 0.169.0 的隔离试验中，删除后按原 ID 读取、续聊和取消归档均失败。"
    } else {
        "可从此回执调用 Codex 取消归档，恢复原会话。"
    }
}

impl Engine {
    pub(super) fn recover_history_actions(&self) -> PResult<()> {
        self.db.execute_batch(JOURNAL).map_err(err)?;
        self.db.execute("UPDATE native_history_actions SET state='superseded' WHERE state='preview' AND coalesce(json_extract(plan,'$.instance'),'')<>?",[instance()]).map_err(err)?;
        let mut stmt=self.db.prepare("SELECT id,action,plan,receipt FROM native_history_actions WHERE state='running' AND coalesce(json_extract(plan,'$.instance'),'')<>?").map_err(err)?;
        let rows = stmt
            .query_map([instance()], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            })
            .map_err(err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(err)?;
        drop(stmt);
        for (job, method, raw, receipt) in rows {
            let target: Target = parse(&raw)?;
            let mut row: Value = parse(&receipt)?;
            let authorized = self
                .history_scope()
                .ok()
                .and_then(|s| s["roots"]["Codex"].as_str().map(PathBuf::from))
                .and_then(|p| p.canonicalize().ok())
                == Some(target.profile.join("sessions"));
            if authorized
                && self.platform.directory_key(&target.profile).ok().as_deref()
                    == Some(&target.profile_key)
            {
                row["evidence"]["afterRestart"] = match self.history_after(&target, &method) {
                    Ok(state) => state,
                    Err(reason) => json!({"reason":reason}),
                };
            }
            row["evidence"]["interrupted"] = json!(true);
            self.db.execute("UPDATE native_history_actions SET state='done',receipt=? WHERE id=? AND state='running'",params![row.to_string(),job]).map_err(err)?;
        }
        Ok(())
    }
    fn history_scope(&self) -> PResult<Value> {
        let scan: String = self
            .db
            .query_row(
                "SELECT body FROM workspace_scans ORDER BY rowid DESC LIMIT 1",
                [],
                |r| r.get(0),
            )
            .map_err(|_| "请先扫描已授权的真实来源")?;
        parse(&scan)
    }
    fn selected_history(&self, path: &str) -> PResult<(Value, PathBuf)> {
        let scan = self.history_scope()?;
        let row = scan["rows"]
            .as_array()
            .and_then(|rows| rows.iter().find(|r| r["path"] == path))
            .ok_or("记录不在最新授权扫描中")?
            .clone();
        let source = row["source"].as_str().ok_or("来源缺失")?;
        if !scan["scope"]
            .as_array()
            .is_some_and(|scope| scope.iter().any(|s| s == source))
        {
            return Err("来源已停用".into());
        }
        let root = PathBuf::from(scan["roots"][source].as_str().ok_or("缺少授权根")?);
        Ok((row, root))
    }
    fn history_target(&self, row: &Value, session_root: &Path) -> PResult<Target> {
        if row["source"] == "Gemini CLI" {
            return Err("Gemini CLI 的记录仅支持查看，未验证原生删除或归档".into());
        }
        if row["source"] != "Codex" {
            return Err("Claude Code 2.1.212 的隔离试验验证了保留 transcript 和恢复上下文；尚未验证单份原生删除或可恢复归档".into());
        }
        if !(cfg!(target_os = "macos") && cfg!(target_arch = "aarch64")) {
            return Err("当前平台的原生历史动作尚待独立验收".into());
        }
        if row["storage"] == "jsonl.zst" {
            return Err("压缩记录仅支持查看，未验证原生处置".into());
        }
        if row["archived"] == true {
            return Err("已归档记录仅可查阅".into());
        }
        if row["duplicateCount"].as_u64().unwrap_or(0) > 0 {
            return Err("存在多份相同会话 ID 的记录，已保留".into());
        }
        if session_root.file_name().and_then(|p| p.to_str()) != Some("sessions") {
            return Err("Codex 活动记录根无效".into());
        }
        let profile = session_root
            .parent()
            .ok_or("原生配置根无效")?
            .canonicalize()
            .map_err(err)?;
        let path = PathBuf::from(row["path"].as_str().ok_or("缺少记录路径")?);
        beneath(session_root, &path)?;
        let path = path.canonicalize().map_err(err)?;
        beneath(&profile.join("sessions"), &path)?;
        let thread_id = native_uuid(&path)?;
        if row["nativeId"].as_str() != Some(&thread_id) {
            return Err("请先重新扫描以核对会话身份".into());
        }
        let unique = matching_records(&profile, &thread_id)?;
        if unique.len() != 1 || unique[0].canonicalize().map_err(err)? != path {
            return Err("无法核对唯一的会话记录".into());
        }
        let native = index(&profile, &thread_id)?.ok_or("原生索引未登记这份记录")?;
        if native.archived || native.path.canonicalize().map_err(err)? != path {
            return Err("原生活动列表与扫描记录不匹配".into());
        }
        let source = check_ended(&path, &thread_id, &native.cwd)?;
        check_worktree(&profile, &native.cwd)?;
        let binary = codex_binary()?;
        check_version(&binary, &self.data)?;
        let identity = identify(self.platform.as_ref(), &path)?;
        Ok(Target {
            name: row["name"].as_str().unwrap_or("Codex 会话").into(),
            thread_id,
            path,
            profile_key: self.platform.directory_key(&profile)?,
            profile,
            cwd: native.cwd,
            binary,
            identity,
            source,
        })
    }

    pub fn history_options(&self, row_path: &str) -> PResult<Value> {
        let scan = self.history_scope()?;
        if scan["unverified"]
            .as_array()
            .is_some_and(|a| a.iter().any(|r| r["path"] == row_path))
        {
            return Ok(
                json!({"supported":false,"selected":false,"path":row_path,"actions":[],"reason":"会话身份待核实，已保留"}),
            );
        }
        let (row, root) = self.selected_history(row_path)?;
        let mut value = json!({"supported":false,"selected":false,"path":row_path,"agent":row["source"],"name":row["name"],
            "threadId":native_uuid(Path::new(row_path)).ok(),"version":Value::Null,"actions":[]});
        match self.history_target(&row, &root) {
            Ok(target) => {
                value["supported"] = json!(true);
                value["actions"] = json!(["archive", "delete"]);
                value["version"] = json!(VERSION);
                value["threadId"] = json!(target.thread_id);
                value["reason"] = json!("已核对原生活动记录与结束事件");
            }
            Err(reason) => value["reason"] = json!(reason),
        }
        Ok(value)
    }

    pub fn preview_history(&mut self, row_path: &str, method: &str) -> PResult<Value> {
        if !matches!(method, "archive" | "delete") {
            return Err("请选择原生归档或永久删除".into());
        }
        let (row, root) = self.selected_history(row_path)?;
        let target = self.history_target(&row, &root)?;
        self.store_history_plan(target, method, None)
    }
    fn store_history_plan(
        &self,
        target: Target,
        method: &str,
        prior: Option<&str>,
    ) -> PResult<Value> {
        self.db.execute_batch(JOURNAL).map_err(err)?;
        let preview = id();
        let tx = self.db.unchecked_transaction().map_err(err)?;
        let epoch: i64 = tx
            .query_row("SELECT max(rowid) FROM workspace_scans", [], |r| r.get(0))
            .map_err(err)?;
        let mut plan = json!(target);
        plan["scanEpoch"] = json!(epoch);
        plan["instance"] = json!(instance());
        tx.execute("UPDATE native_history_actions SET state='superseded' WHERE profile=? AND thread=? AND state='preview'",
            params![target.profile.to_str(),target.thread_id]).map_err(err)?;
        tx.execute(
            "INSERT INTO native_history_actions(id,profile,thread,action,state,plan,prior,created)
            VALUES(?,?,?,?,'preview',?,?,?)",
            params![
                preview,
                target.profile.to_str(),
                target.thread_id,
                method,
                plan.to_string(),
                prior,
                now()
            ],
        )
        .map_err(err)?;
        tx.commit().map_err(err)?;
        Ok(
            json!({"previewId":preview,"supported":true,"selected":false,"agent":"Codex","name":target.name,"path":target.path,"threadId":target.thread_id,
            "action":method,"actionLabel":action_label(method),"version":VERSION,"recovery":recovery(method),"expected":target.identity}),
        )
    }

    pub fn history_receipts(&self) -> PResult<Value> {
        self.db.execute_batch(JOURNAL).map_err(err)?;
        let mut stmt=self.db.prepare("SELECT receipt FROM native_history_actions WHERE receipt IS NOT NULL ORDER BY created DESC,rowid DESC").map_err(err)?;
        let raw = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(err)?;
        let receipts = raw
            .iter()
            .map(|s| parse::<Value>(s))
            .collect::<PResult<Vec<_>>>()?;
        Ok(json!(receipts))
    }

    pub fn execute_history(&mut self, preview_id: &str) -> PResult<Value> {
        self.db.execute_batch(JOURNAL).map_err(err)?;
        let (method, plan, state, receipt, prior): (
            String,
            String,
            String,
            Option<String>,
            Option<String>,
        ) = self
            .db
            .query_row(
                "SELECT action,plan,state,receipt,prior FROM native_history_actions WHERE id=?",
                [preview_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .map_err(|_| "历史预览不存在")?;
        if state != "preview" {
            return parse(&receipt.ok_or("该预览已被执行")?);
        }
        let target: Target = parse(&plan)?;
        let mut result = json!({"id":preview_id,"action":method,"actionLabel":action_label(&method),"agent":"Codex","version":VERSION,"name":target.name,
            "path":target.path,"threadId":target.thread_id,"at":now(),"status":"unknown","reason":"原生操作被中断，需核对索引与记录路径",
            "evidence":{"expected":target.identity},"canRestore":false});
        // A durable intent prevents replay after a crash between the native command and its receipt.
        if self.db.execute("UPDATE native_history_actions SET state='running',receipt=? WHERE id=? AND state='preview'",
            params![result.to_string(),preview_id]).map_err(err)?!=1{return Err("该预览已被领取".into());}
        let scope = || {
            let saved: Value = parse(&plan)?;
            let epoch: i64 = self
                .db
                .query_row("SELECT max(rowid) FROM workspace_scans", [], |r| r.get(0))
                .map_err(err)?;
            if saved["instance"] != instance() || saved["scanEpoch"] != epoch {
                return Err("预览的应用实例或扫描范围已改变，请重新预览".into());
            }
            self.history_recheck(&target, &method)
        };
        match scope() {
            Err(reason) => {
                result["status"] = json!("skipped");
                result["reason"] = json!(reason);
            }
            Ok(()) => {
                let args = if method == "delete" {
                    vec!["--no-daemon", "delete", "--force", &target.thread_id]
                } else {
                    vec!["--no-daemon", method.as_str(), &target.thread_id]
                };
                let command = native_command(&target.binary, &target.profile, &args, false);
                let observed = self.history_after(&target, &method);
                if let (Ok(_), Ok(proof)) = (&command, &observed) {
                    result["status"] = json!(match method.as_str() {
                        "archive" => "archived",
                        "delete" => "deleted",
                        _ => "unarchived",
                    });
                    result["reason"] = json!(match method.as_str() {
                        "archive" => "原生索引已归档，记录身份与内容一致",
                        "delete" => "本地会话历史已永久删除，原生索引与记录路径已复查",
                        _ => "原 ID 已回到活动索引，记录身份与内容一致",
                    });
                    result["evidence"]["observed"] = proof.clone();
                    result["canRestore"] = json!(method == "archive");
                } else if let Err(failure) = &command {
                    if self.history_recheck(&target, &method).is_ok() {
                        result["status"] = json!("failed");
                        result["reason"] =
                            json!(format!("{failure}；已复核原生状态与所选记录均保持原状"));
                    } else {
                        result["reason"] = json!(format!("{failure}；现场未能证实原状或预期结果"));
                    }
                } else {
                    result["reason"] = json!(format!(
                        "原生操作需复核：{}；{}",
                        command.err().unwrap_or_else(|| "命令已完成".into()),
                        observed.err().unwrap_or_else(|| "现场已核对".into())
                    ));
                }
            }
        }
        result["at"] = json!(now());
        let tx = self.db.transaction().map_err(err)?;
        tx.execute(
            "UPDATE native_history_actions SET receipt=?,state='done' WHERE id=?",
            params![result.to_string(), preview_id],
        )
        .map_err(err)?;
        if result["status"] == "unarchived" {
            if let Some(old) = prior {
                tx.execute("UPDATE native_history_actions SET receipt=json_set(receipt,'$.canRestore',json('false')) WHERE id=?",[old]).map_err(err)?;
            }
        }
        tx.commit().map_err(err)?;
        Ok(result)
    }

    fn history_recheck(&self, target: &Target, method: &str) -> PResult<()> {
        let scan = self.history_scope()?;
        let root = scan["roots"]["Codex"]
            .as_str()
            .ok_or("最新扫描未授权 Codex")?;
        if !scan["scope"]
            .as_array()
            .is_some_and(|v| v.iter().any(|s| s == "Codex"))
            || Path::new(root).canonicalize().map_err(err)? != target.profile.join("sessions")
            || self.platform.directory_key(&target.profile)? != target.profile_key
        {
            return Err("来源授权或配置根身份已改变".into());
        }
        if codex_binary()? != target.binary {
            return Err("Codex 可执行文件位置已变化".into());
        }
        check_version(&target.binary, &self.data)?;
        let original =
            index(&target.profile, &target.thread_id)?.ok_or("原生索引中已不存在该会话")?;
        let restoring = method == "unarchive";
        if original.archived != restoring || original.cwd != target.cwd {
            return Err("会话归档状态或项目归属已变化".into());
        }
        if !restoring {
            let (_, root) = self.selected_history(target.path.to_str().ok_or("路径无法编码")?)?;
            beneath(&root, &target.path)?;
        }
        let expected_root = target.profile.join(if restoring {
            "archived_sessions"
        } else {
            "sessions"
        });
        beneath(&expected_root, &original.path)?;
        if !restoring && original.path.canonicalize().map_err(err)? != target.path {
            return Err("记录路径已变化".into());
        }
        let unique = matching_records(&target.profile, &target.thread_id)?;
        if unique.len() != 1
            || unique[0].canonicalize().map_err(err)?
                != original.path.canonicalize().map_err(err)?
        {
            return Err("原生 UUID 的唯一记录与预览路径不匹配".into());
        }
        if native_uuid(&original.path)? != target.thread_id
            || identify(self.platform.as_ref(), &original.path)? != target.identity
            || check_ended(&original.path, &target.thread_id, &target.cwd)? != target.source
        {
            return Err("会话身份、内容或活动状态已变化".into());
        }
        check_open_writer(&original.path)?;
        check_worktree(&target.profile, &target.cwd)
    }

    fn history_after(&self, target: &Target, method: &str) -> PResult<Value> {
        let observed = index(&target.profile, &target.thread_id)?;
        if method == "delete" {
            let archived = target
                .profile
                .join("archived_sessions")
                .join(target.path.file_name().ok_or("原记录文件名缺失")?);
            if observed.is_some()
                || !matching_records(&target.profile, &target.thread_id)?.is_empty()
                || target.path.try_exists().map_err(err)?
                || archived.try_exists().map_err(err)?
            {
                return Err("尚可观察到原生索引或记录".into());
            }
            return Ok(
                json!({"indexed":false,"originalExists":false,"archivedPathExists":false,"matchingRecords":0}),
            );
        }
        let observed = observed.ok_or("原生索引缺失")?;
        let archived = method == "archive";
        let root = target.profile.join(if archived {
            "archived_sessions"
        } else {
            "sessions"
        });
        beneath(&root, &observed.path)?;
        if observed.archived != archived
            || observed.cwd != target.cwd
            || native_uuid(&observed.path)? != target.thread_id
            || (archived && target.path.try_exists().map_err(err)?)
        {
            return Err("实际原生状态与请求不符".into());
        }
        let found = identify(self.platform.as_ref(), &observed.path)?;
        if found != target.identity {
            return Err("原生记录身份或内容不符".into());
        }
        Ok(
            json!({"archived":archived,"currentPath":observed.path,"identity":found,"threadId":target.thread_id}),
        )
    }

    pub fn restore_history(&mut self, receipt_id: &str) -> PResult<Value> {
        self.db.execute_batch(JOURNAL).map_err(err)?;
        let (raw,plan):(String,String)=self.db.query_row("SELECT receipt,plan FROM native_history_actions WHERE id=? AND action='archive' AND state='done'",
            [receipt_id],|r|Ok((r.get(0)?,r.get(1)?))).map_err(|_|"找不到可取消归档的回执")?;
        let receipt: Value = parse(&raw)?;
        if receipt["status"] != "archived" || receipt["canRestore"] != true {
            return Err("这份回执当前不可取消归档".into());
        }
        let target: Target = parse(&plan)?;
        let preview = self.store_history_plan(target, "unarchive", Some(receipt_id))?;
        self.execute_history(preview["previewId"].as_str().ok_or("回执 ID 缺失")?)
    }
}

#[cfg(all(test, target_os = "macos", target_arch = "aarch64"))]
mod tests {
    use super::*;
    use std::os::unix::fs::MetadataExt;

    // This adapter exposes only file/directory identity; all actions go through the installed CLI.
    struct Identity;
    impl Platform for Identity {
        fn file_key(&self, p: &Path) -> PResult<String> {
            let m = p.symlink_metadata().map_err(err)?;
            if !m.is_file() || m.nlink() != 1 {
                return Err("non-exclusive file".into());
            }
            Ok(format!("{}:{}", m.dev(), m.ino()))
        }
        fn directory_key(&self, p: &Path) -> PResult<String> {
            let m = p.symlink_metadata().map_err(err)?;
            if !m.is_dir() {
                return Err("invalid directory".into());
            }
            Ok(format!("{}:{}", m.dev(), m.ino()))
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
        fn inspect_service(&self, _: &Path, _: &ServiceRef) -> PResult<Value> {
            unreachable!()
        }
        fn stop_service(&self, _: &Path, _: &ServiceRef) -> PResult<Value> {
            unreachable!()
        }
    }

    #[test]
    fn duplicate_uuid_in_archived_root_is_ambiguous() {
        let base = std::env::temp_dir().join(format!("custodian-duplicate-history-{}", id()));
        fs::create_dir_all(base.join("sessions/2026")).unwrap();
        fs::create_dir(base.join("archived_sessions")).unwrap();
        let uuid = id();
        let name = format!("rollout-fixture-{uuid}.jsonl");
        let first = base.join("sessions/2026").join(&name);
        fs::write(&first, b"first").unwrap();
        assert_eq!(matching_records(&base, &uuid).unwrap(), vec![first]);
        let duplicate = base.join("archived_sessions").join(name);
        fs::write(&duplicate, b"second").unwrap();
        assert!(matching_records(&base, &uuid).unwrap_err().contains("多份"));
        fs::rename(&duplicate, duplicate.with_extension("jsonl.zst")).unwrap();
        assert!(matching_records(&base, &uuid).unwrap_err().contains("多份"));
        fs::remove_dir_all(base).unwrap();
    }
    #[test]
    fn interrupted_native_intent_returns_unknown_without_replay() {
        let base = std::env::temp_dir().join(format!("custodian-interrupted-history-{}", id()));
        fs::create_dir(&base).unwrap();
        let engine = Engine::open(&base, Arc::new(Identity)).unwrap();
        let plan = json!({"instance":"interrupted-fixture","name":"isolated","threadId":id(),"path":base.join("missing"),
            "profile":base,"profileKey":"old","cwd":base,"binary":base.join("no-executable"),"identity":{"key":"old","sha256":"unknown","bytes":0},"source":"exec"});
        let receipt = json!({"id":"intent","status":"unknown","evidence":{},"canRestore":false});
        engine.db.execute("INSERT INTO native_history_actions(id,profile,thread,action,state,plan,receipt,created) VALUES('intent','fixture','test','delete','running',?,?,0)",
            params![plan.to_string(),receipt.to_string()]).unwrap();
        drop(engine);
        let mut again = Engine::open(&base, Arc::new(Identity)).unwrap();
        let observed = again.execute_history("intent").unwrap();
        assert_eq!(observed["status"], "unknown");
        assert_eq!(observed["evidence"]["interrupted"], true);
        assert_eq!(again.history_receipts().unwrap(), json!([observed]));
        drop(again);
        fs::remove_dir_all(base).unwrap();
    }
    #[test]
    #[ignore = "read-only options probe of an explicitly supplied desktop scan database"]
    fn latest_desktop_history_options_readonly() {
        let from = std::env::var_os("CUSTODIAN_READONLY_SCAN_DB")
            .expect("supply the authorized desktop database");
        let read =
            Connection::open_with_flags(from, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        let body: String = read
            .query_row(
                "SELECT body FROM workspace_scans ORDER BY rowid DESC LIMIT 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let base = std::env::temp_dir().join(format!("custodian-options-probe-{}", id()));
        fs::create_dir(&base).unwrap();
        let engine = Engine::open(&base, Arc::new(Identity)).unwrap();
        engine
            .db
            .execute("INSERT INTO workspace_scans(body) VALUES(?)", [&body])
            .unwrap();
        let scan: Value = parse(&body).unwrap();
        let found = scan["rows"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["source"] == "Codex")
            .filter_map(|r| r["path"].as_str())
            .find_map(|p| {
                engine
                    .history_options(p)
                    .ok()
                    .filter(|o| o["supported"] == true)
            });
        assert!(found.is_some(), "no eligible record in this desktop scan");
        assert_eq!(engine.history_receipts().unwrap(), json!([]));
        drop(engine);
        fs::remove_dir_all(base).unwrap();
        eprintln!("Latest desktop scan: one real Codex row supports archive/delete, selected=false, zero mutation receipts.");
    }
    #[test]
    #[ignore = "macOS native Codex 0.169.0, two fresh sessions, loopback model"]
    fn native_isolated_history_actions() {
        const CHILD: &str = "CUSTODIAN_NATIVE_HISTORY_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let root = std::env::temp_dir().join(format!("custodian-native-history-{}", id()));
            fs::create_dir(&root).unwrap();
            let root = root.canonicalize().unwrap();
            for dir in ["user/.codex", "user/.claude", "tmp", "project", "app"] {
                fs::create_dir_all(root.join(dir)).unwrap();
            }
            let child = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--ignored",
                    "--exact",
                    "history_actions::tests::native_isolated_history_actions",
                    "--nocapture",
                ])
                .env_clear()
                .env("PATH", std::env::var_os("PATH").unwrap_or_default())
                .env("HOME", root.join("user"))
                .env("CODEX_HOME", root.join("user/.codex"))
                .env("CLAUDE_CONFIG_DIR", root.join("user/.claude"))
                .env("TMPDIR", root.join("tmp"))
                .env("HTTP_PROXY", "http://127.0.0.1:1")
                .env("HTTPS_PROXY", "http://127.0.0.1:1")
                .env("NO_PROXY", "127.0.0.1,localhost")
                .env("LANG", "en_US.UTF-8")
                .env("PYTHONDONTWRITEBYTECODE", "1")
                .envs(std::env::var_os("DEVELOPER_DIR").map(|v| ("DEVELOPER_DIR", v)))
                .env(CHILD, &root)
                .status()
                .unwrap();
            assert!(
                child.success(),
                "isolated evidence directory retained at {}",
                root.display()
            );
            if std::env::var_os("CUSTODIAN_KEEP_HISTORY_EVIDENCE").is_some() {
                eprintln!(
                    "Isolated native history evidence: {}",
                    root.join("app/custodian.sqlite3").display()
                );
            } else {
                fs::remove_dir_all(root).unwrap();
            }
            return;
        }
        let root = PathBuf::from(std::env::var_os(CHILD).unwrap());
        let home = PathBuf::from(std::env::var_os("CODEX_HOME").unwrap());
        assert!(root
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("custodian-native-history-"));
        assert_eq!(home, root.join("user/.codex"));
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../experiments/project-cleanup/macos-history.py")
            .canonicalize()
            .unwrap();
        let script = r#"
import json, runpy, sys, subprocess, threading
from pathlib import Path
from http.server import ThreadingHTTPServer
root,home,cli=Path(sys.argv[2]),Path(sys.argv[3]),sys.argv[4]
handler=runpy.run_path(sys.argv[1])['ModelFixture']
project=root/'project'
subprocess.run(['git','init','-q'],cwd=project,check=True)
(project/'keep.txt').write_text('handwritten keep')
with ThreadingHTTPServer(('127.0.0.1',0),handler) as server:
 threading.Thread(target=server.serve_forever,daemon=True).start()
 try:
  (home/'config.toml').write_text('model_provider="fixture"\nmodel="gpt-5.4"\n[analytics]\nenabled=false\n[model_providers.fixture]\nname="fixture"\nbase_url="http://127.0.0.1:%d/v1"\nwire_api="responses"\nsupports_websockets=false\nrequest_max_retries=0\nstream_max_retries=0\n'%server.server_port)
  for prompt in ['custodian-fixture-target','custodian-fixture-sibling']:
   out=subprocess.run([cli,'--no-daemon','exec','--json',prompt],cwd=project,capture_output=True,text=True,timeout=60,check=True)
   assert any(json.loads(l).get('type')=='turn.completed' for l in out.stdout.splitlines())
 finally: server.shutdown()
"#;
        let created = Command::new("/usr/bin/python3")
            .args(["-B", "-c", script])
            .arg(fixture)
            .arg(&root)
            .arg(&home)
            .arg(codex_binary().unwrap())
            .status()
            .unwrap();
        assert!(created.success());
        let cc = root.join("user/.claude/projects/isolated");
        fs::create_dir_all(&cc).unwrap();
        let transcript = cc.join(format!("{}.jsonl", id()));
        fs::write(
            &transcript,
            b"{\"type\":\"summary\",\"summary\":\"retained fixture\"}\n",
        )
        .unwrap();
        let project = root.join("project/keep.txt");
        let mut engine = Engine::open(&root.join("app"), Arc::new(Identity)).unwrap();
        let scanned = engine
            .scan_workspace(vec!["Codex".into(), "Claude Code".into()])
            .unwrap();
        let rows = scanned["scans"][0]["rows"].as_array().unwrap();
        let codex: Vec<_> = rows.iter().filter(|r| r["source"] == "Codex").collect();
        assert_eq!(codex.len(), 2);
        let selected = codex[0]["path"].as_str().unwrap();
        let sibling = Path::new(codex[1]["path"].as_str().unwrap());
        let keep = identify(&Identity, sibling).unwrap();
        let preserved = || {
            assert_eq!(identify(&Identity, sibling).unwrap(), keep);
            assert_eq!(fs::read_to_string(&project).unwrap(), "handwritten keep");
            assert_eq!(
                fs::read(&transcript).unwrap(),
                b"{\"type\":\"summary\",\"summary\":\"retained fixture\"}\n"
            );
        };
        assert_eq!(
            engine
                .history_options(transcript.to_str().unwrap())
                .unwrap()["supported"],
            false
        );
        let options = engine.history_options(selected).unwrap();
        assert_eq!(options["supported"], true, "{options}");
        let expired = engine.preview_history(selected, "delete").unwrap();
        let archive = engine.preview_history(selected, "archive").unwrap();
        assert!(engine
            .execute_history(expired["previewId"].as_str().unwrap())
            .is_err());
        let archived = engine
            .execute_history(archive["previewId"].as_str().unwrap())
            .unwrap();
        assert_eq!(archived["status"], "archived", "{archived}");
        preserved();
        let restored = engine
            .restore_history(archived["id"].as_str().unwrap())
            .unwrap();
        assert_eq!(restored["status"], "unarchived", "{restored}");
        preserved();
        let delete = engine.preview_history(selected, "delete").unwrap();
        let deleted = engine
            .execute_history(delete["previewId"].as_str().unwrap())
            .unwrap();
        assert_eq!(deleted["status"], "deleted", "{deleted}");
        assert_eq!(
            engine
                .execute_history(delete["previewId"].as_str().unwrap())
                .unwrap(),
            deleted
        );
        assert!(!Path::new(selected).exists());
        preserved();
        let again = Engine::open(&root.join("app"), Arc::new(Identity)).unwrap();
        let receipts = again.history_receipts().unwrap();
        assert_eq!(receipts.as_array().unwrap().len(), 3);
        assert!(receipts
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["canRestore"] == false));
        eprintln!("Codex 0.169.0 native archive, unarchive and delete verified; three persisted receipts, sibling/Claude/source retained.");
    }
}
