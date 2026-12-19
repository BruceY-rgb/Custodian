use super::*;

fn source_dirs() -> Vec<(&'static str, PathBuf)> {
    let Some(home) = std::env::home_dir() else {
        return vec![];
    };
    let codex = std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".codex"));
    let claude = std::env::var_os("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".claude"));
    let mut dirs = vec![
        ("Codex", codex.join("sessions")),
        ("Claude Code", claude.join("projects")),
    ];
    dirs.extend(gemini::root().map(|root| (gemini::SOURCE, root)));
    dirs
}

fn link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    meta.is_symlink()
}

fn folder_key(path: &Path) -> Option<String> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_dir() || link(&meta) {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Some(format!("{}:{}", meta.dev(), meta.ino()))
    }
    #[cfg(not(unix))]
    {
        Some(path.canonicalize().ok()?.to_str()?.to_owned())
    }
}

fn metadata_row(
    path: &Path,
    stem: &str,
    source: &str,
    compressed: bool,
    index: &mut session_metadata::Index,
) -> Result<Value, &'static str> {
    if source == gemini::SOURCE {
        return gemini::row(path, stem);
    }
    let file_id = if source == "Codex" {
        stem.get(stem.len().saturating_sub(36)..)
    } else {
        Some(stem)
    };
    let id = file_id
        .and_then(|s| Uuid::parse_str(s).ok())
        .filter(|u| !u.is_nil())
        .ok_or("文件名缺少原生会话 ID")?;
    let mut lookup = path.to_owned();
    if source == "Codex" && !index.is_empty() {
        let alias = if compressed {
            path.with_extension("")
        } else {
            path.with_extension("jsonl.zst")
        };
        if let (Some(a), Some(b)) = (index.get(path), index.get(&alias)) {
            let conflict = a["ambiguous"] == true
                || b["ambiguous"] == true
                || a["nativeId"] != b["nativeId"]
                || a["cwd"] != b["cwd"];
            // Both index paths were reconciled with this physical record.
            for key in [path, alias.as_path()] {
                if let Some(entry) = index.get_mut(key) {
                    entry["observed"] = json!(true);
                }
            }
            if conflict {
                return Err("普通记录与压缩记录的索引身份冲突");
            }
        }
        if !index.contains_key(path) {
            lookup = alias;
        }
    }
    let mut row = index
        .get_mut(&lookup)
        .map(|entry| {
            entry["observed"] = json!(true);
            entry.clone()
        })
        .unwrap_or_else(|| json!({}));
    row.as_object_mut().unwrap().remove("observed");
    let indexed_id = row["nativeId"].as_str();
    if row["ambiguous"] == true || indexed_id.is_some_and(|s| Uuid::parse_str(s) != Ok(id)) {
        return Err("索引与文件身份冲突");
    }
    let header = if compressed {
        session_metadata::compressed_header(path)?
    } else {
        Some(session_metadata::read_header(path, source))
    };
    if let Some(header) = header {
        if header["nativeId"]
            .as_str()
            .and_then(|s| Uuid::parse_str(s).ok())
            != Some(id)
        {
            return Err("记录头部缺少有效 ID 或与文件名不一致");
        }
        if let (Some(a), Some(b)) = (row["cwd"].as_str(), header["cwd"].as_str()) {
            if a != b {
                return Err("记录与索引工作目录冲突");
            }
        }
        if header["projectConflict"] == true {
            row["projectConflict"] = json!(true);
        }
        // An index-only cwd may help find a project but cannot expand the read scope.
        row["cwdFromHeader"] = json!(header["cwd"].is_string());
        for field in ["cwd", "branch", "name"] {
            if row[field].is_null() {
                row[field] = header[field].clone();
            }
        }
        row["evidence"] = if compressed {
            json!("已核对压缩记录首行与文件名，未核验后续内容")
        } else {
            json!("已核对记录头部和文件名")
        };
    } else if indexed_id.is_some() {
        row["cwdFromHeader"] = json!(false);
        row["evidence"] = json!("索引与压缩文件名匹配，未核验内容，仅用于查找");
    } else {
        return Err("压缩记录缺少可核验的首行或原生索引");
    }
    row["nativeId"] = json!(id.to_string());
    Ok(row)
}

#[cfg(test)]
fn history(source: &str, root: &Path) -> PResult<(Vec<Value>, Vec<Value>, usize)> {
    history_checked(source, root, &|_| Ok(()))
}

// `tick` sees the number of records read so far and may stop the scan.
pub(super) fn history_checked(
    source: &str,
    root: &Path,
    tick: &dyn Fn(usize) -> PResult<()>,
) -> PResult<(Vec<Value>, Vec<Value>, usize)> {
    let profile = root.parent().ok_or("找不到配置根")?;
    let profile_key = folder_key(profile).ok_or("配置根身份不可核实")?;
    let mut rows = vec![];
    let mut unverified = vec![];
    let mut index = if source == "Codex" {
        session_metadata::codex_index(root)
    } else {
        Default::default()
    };
    let mut uncertain_ids = HashSet::new();
    let mut branches = std::collections::HashMap::new();
    let mut repos = session_metadata::Repos::default();
    let mut projects = std::collections::HashMap::new();
    let mut dirs = vec![root.to_owned()];
    let mut skipped = 0;
    if source == "Codex" {
        let archive = profile.join("archived_sessions");
        if !matches!(archive.symlink_metadata(), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
        {
            if matches!(root.symlink_metadata(), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
            {
                dirs.clear();
            }
            dirs.push(archive);
        }
    }
    while let Some(dir) = dirs.pop() {
        if !dir
            .symlink_metadata()
            .is_ok_and(|m| m.is_dir() && !link(&m))
        {
            skipped += 1;
            continue;
        }
        let Ok(entries) = fs::read_dir(dir) else {
            skipped += 1;
            continue;
        };
        for entry in entries {
            tick(rows.len())?;
            let Ok(entry) = entry else {
                skipped += 1;
                continue;
            };
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                skipped += 1;
                continue;
            };
            if link(&meta) {
                skipped += 1;
                continue;
            }
            if meta.is_dir() {
                if source == gemini::SOURCE {
                    if gemini::descend(root, &path) {
                        dirs.push(path);
                    }
                } else if source == "Codex" || path.parent() == Some(root) {
                    dirs.push(path);
                }
                continue;
            }
            let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            let compressed = source == "Codex" && name.ends_with(".jsonl.zst");
            let suffix = if compressed { ".jsonl.zst" } else { ".jsonl" };
            let stem = if source == gemini::SOURCE {
                gemini::record_stem(name)
            } else {
                name.strip_suffix(suffix)
            };
            let Some(stem) = stem else {
                continue;
            };
            if !meta.is_file()
                || if source == gemini::SOURCE {
                    false
                } else if source == "Codex" {
                    !stem.starts_with("rollout-")
                } else {
                    Uuid::parse_str(stem).is_err()
                }
            {
                continue;
            }
            let mut row = match metadata_row(&path, stem, source, compressed, &mut index) {
                Ok(row) => row,
                Err(reason) => {
                    // Discarded siblings are still evidence against automatic
                    // attribution. Scope this veto to this provider/profile.
                    if let Some(uuid) = stem
                        .get(stem.len().saturating_sub(36)..)
                        .and_then(|s| Uuid::parse_str(s).ok())
                    {
                        uncertain_ids.insert(uuid.to_string());
                    }
                    unverified.push(
                        json!({"source":source,"path":path,"bytes":meta.len(),"reason":reason}),
                    );
                    continue;
                }
            };
            let modified = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as u64);
            if row["projectConflict"] == true {
                unverified.push(json!({"source":source,"path":path,"bytes":meta.len(),"reason":"同一会话涉及不同项目，未自动归属"}));
            }
            if let Some(cwd) = row["cwd"].as_str().filter(|p| !p.is_empty()) {
                let project = projects
                    .entry(cwd.to_owned())
                    .or_insert_with(|| session_metadata::project_root(cwd));
                row["projectPath"] = json!(project);
                if project.is_absolute()
                    && !project.to_string_lossy().starts_with("//")
                    && !project.to_string_lossy().starts_with(r"\\")
                {
                    if let Some(key) = folder_key(project) {
                        row["projectKey"] = json!(key);
                    }
                }
                if let Some(branch) = row["branch"].as_str() {
                    if project.is_absolute()
                        && !project.to_string_lossy().starts_with(r"\\")
                        && !project.to_string_lossy().starts_with("//")
                    {
                        let key = (project.clone(), branch.to_owned());
                        row["git"] = branches
                            .entry(key)
                            .or_insert_with(|| session_metadata::branch_evidence(project, branch, &mut repos))
                            .clone();
                    }
                }
            }
            if !row["name"].is_string() {
                row["name"] = json!(format!(
                    "{source} 会话 · {}",
                    stem.chars()
                        .rev()
                        .take(8)
                        .collect::<String>()
                        .chars()
                        .rev()
                        .collect::<String>()
                ));
            }
            row["sessionKey"] = json!(format!(
                "{source}/{profile_key}/{}",
                row["nativeId"].as_str().unwrap()
            ));
            row["storage"] = json!(if compressed {
                "jsonl.zst"
            } else if source == gemini::SOURCE {
                "json"
            } else {
                "jsonl"
            });
            row["archived"] = json!(!path.starts_with(root));
            row["source"] = json!(source);
            row["path"] = json!(path);
            row["bytes"] = json!(meta.len());
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                row["allocatedBytes"] = json!(meta.blocks() * 512);
                row["fileIdentity"] = json!([meta.dev(), meta.ino()]);
            }
            row["at"] = row["activity"]
                .as_i64()
                .map_or(json!(modified), |ms| json!(ms));
            rows.push(row);
        }
    }
    for (path, _) in index.iter().filter(|(_, row)| row["observed"] != true) {
        unverified.push(json!({"source":source,"path":path,"bytes":0,"reason":"索引指向的记录未在授权根下找到"}));
    }
    rows.sort_by_cached_key(|row| {
        (
            row["archived"] == true,
            row["storage"] == "jsonl.zst",
            row["path"].as_str().map(str::to_owned),
        )
    });
    let mut grouped = std::collections::BTreeMap::<String, Value>::new();
    let mut seen = HashSet::new();
    for mut row in rows {
        let key = row["sessionKey"].as_str().unwrap().to_owned();
        if !row["fileIdentity"].is_null() && !seen.insert(row["fileIdentity"].clone()) {
            row["allocatedBytes"] = json!(0);
        }
        if let Some(primary) = grouped.get_mut(&key) {
            if row["projectConflict"] == true {
                primary["projectConflict"] = json!(true);
            }
            if primary["projectPath"] != row["projectPath"] {
                primary["projectConflict"] = json!(true);
                unverified.push(json!({"source":source,"path":row["path"],"bytes":row["bytes"],"reason":"同一 ID 的多份记录项目归属冲突"}));
                primary["projectPath"] = Value::Null;
                primary["projectKey"] = Value::Null;
                primary["cwd"] = Value::Null;
                primary["projectName"] = Value::Null;
                primary["projectId"] = Value::Null;
                primary["git"] = Value::Null;
            }
            let paths = primary["recordPaths"].as_array_mut().unwrap();
            paths.push(row["path"].clone());
            primary["duplicateCount"] = json!(paths.len() - 1);
            #[cfg(unix)]
            {
                if primary["additionalFileIdentities"].is_null() {
                    primary["additionalFileIdentities"] = json!([]);
                }
                primary["additionalFileIdentities"]
                    .as_array_mut()
                    .unwrap()
                    .push(row["fileIdentity"].take());
            }
            for field in ["bytes", "allocatedBytes"] {
                if let (Some(a), Some(b)) = (primary[field].as_u64(), row[field].as_u64()) {
                    primary[field] = json!(a.saturating_add(b));
                }
            }
        } else {
            row["recordPaths"] = json!([row["path"]]);
            row["duplicateCount"] = json!(0);
            grouped.insert(key, row);
        }
    }
    for row in grouped.values_mut() {
        if row["nativeId"]
            .as_str()
            .is_some_and(|id| uncertain_ids.contains(id))
            || row["projectConflict"] == true
        {
            row["projectConflict"] = json!(true);
            row["evidence"] = json!("同一会话存在冲突或未核实的记录，保留历史，未自动归属");
            for key in [
                "projectPath",
                "projectKey",
                "cwd",
                "projectName",
                "projectId",
                "git",
                "branch",
            ] {
                row[key] = Value::Null;
            }
        }
    }
    Ok((grouped.into_values().collect(), unverified, skipped))
}

impl Engine {
    pub fn workspace(&self) -> PResult<Value> {
        let mut stmt = self
            .db
            .prepare("SELECT body FROM workspace_scans ORDER BY rowid DESC LIMIT 2")
            .map_err(err)?;
        let raw = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(err)?;
        let scans = raw
            .iter()
            .map(|s| parse::<Value>(s))
            .collect::<PResult<Vec<_>>>()?;
        let mut sources: Vec<Value> = source_dirs()
            .iter()
            .filter(|(name, p)| {
                p.is_dir()
                    || (*name == "Codex"
                        && p.parent()
                            .is_some_and(|r| r.join("archived_sessions").is_dir()))
            })
            .map(|(name, path)| json!({"name":name,"path":path}))
            .collect();
        #[cfg(target_os = "macos")]
        sources.extend(project::tools::sources());
        sources.push(json!({"name":"隔离样例","path":self.data.join("fixtures")}));
        Ok(json!({"sources":sources,"scans":scans}))
    }
    pub fn scan_workspace(&mut self, scope: Vec<String>) -> PResult<Value> {
        self.scan_workspace_checked(scope, &|| Ok(()), &|_| {})
    }

    /// A stopped scan returns before anything is stored, so the previous snapshot survives.
    pub fn scan_workspace_checked(
        &mut self,
        mut scope: Vec<String>,
        check: &dyn Fn() -> PResult<()>,
        progress: Progress,
    ) -> PResult<Value> {
        self.project = Default::default();
        scope.sort();
        scope.dedup();
        let dirs = source_dirs();
        if scope.is_empty()
            || scope
                .iter()
                .any(|s| {
                    #[cfg(target_os = "macos")]
                    if project::tools::source(s) { return false; }
                    s != "隔离样例" && !dirs.iter().any(|(name, _)| name == s)
                })
        {
            return Err("请选择有效的监控来源".into());
        }
        let mut rows = vec![];
        let mut errors = vec![];
        let mut unverified = vec![];
        let mut roots = serde_json::Map::new();
        for (name, path) in dirs {
            if scope.iter().any(|s| s == name) {
                roots.insert(name.to_string(), json!(path));
                let before = rows.len();
                progress(json!({"stage":"sessions","source":name,"sessions":before}));
                let reported = std::cell::Cell::new(0);
                let result = history_checked(name, &path, &|count| {
                    check()?;
                    if count >= reported.get() + 25 {
                        reported.set(count);
                        progress(json!({"stage":"sessions","source":name,"sessions":before + count}));
                    }
                    Ok(())
                });
                check()?; // A stop is not a source error.
                match result {
                    Ok((mut found, mut pending, skipped)) => {
                        if skipped > 0 {
                            errors.push(json!({"source":name,"reason":format!("扫描不完整，跳过 {skipped} 个链接、已移除或无权访问的条目")}));
                        }
                        rows.append(&mut found);
                        unverified.append(&mut pending);
                    }
                    Err(reason) => errors.push(json!({"source":name,"reason":reason})),
                }
            }
        }
        let mut fixture = Value::Null;
        if scope.iter().any(|s| s == "隔离样例") {
            self.create_fixture()?; // Existing fixtures are scanned in place.
            roots.insert("隔离样例".into(), json!(self.root()?));
            fixture = self
                .db
                .query_row(
                    "SELECT observations FROM snapshots ORDER BY rowid DESC LIMIT 1",
                    [],
                    |r| r.get::<_, String>(0),
                )
                .map_err(err)
                .and_then(|s| parse(&s))?;
        }
        progress(json!({"stage":"processes","sessions":rows.len()}));
        let process_sample = if scope.iter().all(|s| s == "隔离样例") {
            Value::Null
        } else {
            let at = now();
            match self.platform.session_processes(&rows, &scope) {
                Ok(processes) => json!({"at":at,"processes":processes}),
                Err(reason) => json!({"at":at,"error":reason,"processes":[]}),
            }
        };
        for row in &mut rows {
            if let Some(fields) = row.as_object_mut() {
                fields.remove("fileIdentity");
                fields.remove("additionalFileIdentities");
            }
        }
        check()?;
        let scan = json!({"version":4,"unverified":unverified,"processSample":process_sample,"at":now(),"scope":scope,"roots":roots,"rows":rows,"errors":errors,"fixture":fixture});
        let tx = self.db.transaction().map_err(err)?;
        tx.execute(
            "INSERT INTO workspace_scans(body) VALUES(?)",
            [scan.to_string()],
        )
        .map_err(err)?;
        tx.execute("DELETE FROM workspace_scans WHERE rowid NOT IN (SELECT rowid FROM workspace_scans ORDER BY rowid DESC LIMIT 2)",[]).map_err(err)?;
        tx.commit().map_err(err)?;
        self.project.fresh_scan = true;
        self.workspace()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    #[test]
    fn partial_scan_preserves_siblings_and_does_not_follow_archive_links() {
        let base = std::env::temp_dir().join(id());
        let root = base.join("sessions");
        let outside = base.join("outside");
        for dir in [&root, &outside] {
            fs::create_dir_all(dir).unwrap();
            let sid = id();
            fs::write(
                dir.join(format!("rollout-{sid}.jsonl")),
                json!({"type":"session_meta","payload":{"id":sid}}).to_string(),
            )
            .unwrap();
        }
        std::os::unix::fs::symlink(&outside, base.join("archived_sessions")).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("alias")).unwrap();
        let (rows, pending, skipped) = history("Codex", &root).unwrap();
        assert_eq!((rows.len(), pending.len(), skipped), (1, 0, 2));
        assert_eq!(rows[0]["archived"], false);
        assert_eq!(rows[0]["duplicateCount"], 0);
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn claude_multiple_roots_preserve_identity_but_not_ownership() {
        let base = std::env::temp_dir().join(id());
        let root = base.join("projects");
        let a = base.join("one");
        let b = base.join("two");
        for dir in [&root, &a.join(".git"), &a.join("src"), &b.join(".git")] {
            fs::create_dir_all(dir).unwrap();
        }
        let sid = id();
        for second in [a.join("src"), b.clone()] {
            let first_line = json!({"sessionId":sid,"cwd":a});
            let second_line = json!({"sessionId":sid,"cwd":second,"gitBranch":"main"});
            fs::write(
                root.join(format!("{sid}.jsonl")),
                format!("{first_line}\n{second_line}\n{first_line}"),
            )
            .unwrap();
            let (rows, pending, skipped) = history("Claude Code", &root).unwrap();
            assert_eq!((rows.len(), skipped), (1, 0));
            assert_eq!(rows[0]["nativeId"], sid);
            if second == b {
                assert_eq!(pending.len(), 1);
                for field in ["projectPath", "projectKey", "cwd", "branch", "git"] {
                    assert!(rows[0][field].is_null());
                }
            } else {
                assert!(pending.is_empty());
                assert_eq!(rows[0]["projectPath"], json!(a));
            }
        }
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn verified_identity_deduplicates_without_storing_prompts() {
        let base = std::env::temp_dir().join(id());
        let project = base.join("test");
        let root = base.join("sessions");
        let claude = base.join("projects");
        for path in [&project, &root, &claude] {
            fs::create_dir_all(path).unwrap();
        }
        let one = id();
        let two = id();
        for (i, uuid) in [&one, &two, &one].into_iter().enumerate() {
            let dir = claude.join(format!("root-{i}"));
            fs::create_dir(&dir).unwrap();
            fs::write(dir.join(format!("{uuid}.jsonl")),json!({"sessionId":uuid,"type":"user","message":{"content":"private input"},"cwd":project}).to_string()).unwrap();
            let header = json!({"type":"session_meta","payload":{"id":uuid,"cwd":project}});
            fs::write(root.join(format!("rollout-{i}-{uuid}.jsonl")),format!("{header}\n{}",json!({"type":"event_msg","payload":{"type":"user_message","message":"private input"}}))).unwrap();
        }
        fs::write(claude.join(format!("{}.jsonl", id())), "").unwrap();
        fs::write(root.join("rollout-invalid.jsonl"), "{").unwrap();
        let (codex, unverified, skipped) = history("Codex", &root).unwrap();
        let (claude, bad, other_skipped) = history("Claude Code", &claude).unwrap();
        assert_eq!((skipped, other_skipped), (0, 0));
        assert_eq!((unverified.len(), bad.len()), (1, 1));
        for rows in [&codex, &claude] {
            assert_eq!(rows.len(), 2);
            #[cfg(unix)]
            {
                let pair = rows.iter().find(|r| r["duplicateCount"] == 1).unwrap();
                assert_eq!(
                    pair["additionalFileIdentities"].as_array().unwrap().len(),
                    1
                );
                assert_ne!(pair["additionalFileIdentities"][0], pair["fileIdentity"]);
            }
            assert_eq!(
                rows.iter()
                    .map(|r| r["duplicateCount"].as_u64().unwrap())
                    .sum::<u64>(),
                1
            );
            assert!(!json!(rows).to_string().contains("private input"));
        }
        assert_ne!(codex[0]["sessionKey"], claude[0]["sessionKey"]);
        assert_eq!(codex[0]["projectKey"], claude[0]["projectKey"]);
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn codex_alias_conflict_blocks_project_in_both_directions() {
        let base = std::env::temp_dir().join(id());
        let root = base.join("sessions");
        fs::create_dir_all(&root).unwrap();
        let native = id();
        let plain = root.join(format!("rollout-{native}.jsonl"));
        let compressed = plain.with_extension("jsonl.zst");
        let header = |cwd: &Path| {
            json!({"type":"session_meta","payload":{"id":native,"cwd":cwd}}).to_string()
        };
        fs::write(&plain, header(&base)).unwrap();
        let db = Connection::open(base.join("state_5.sqlite")).unwrap();
        db.execute_batch("CREATE TABLE threads(id TEXT,rollout_path TEXT,cwd TEXT)")
            .unwrap();
        db.execute(
            "INSERT INTO threads VALUES(?,?,?)",
            params![native, compressed.to_str(), root.to_str()],
        )
        .unwrap();
        let (rows, pending, _) = history("Codex", &root).unwrap();
        assert!(rows.is_empty() && !pending.is_empty());
        db.execute(
            "UPDATE threads SET rollout_path=?, cwd=?",
            params![plain.to_str(), base.to_str()],
        )
        .unwrap();
        fs::write(
            &compressed,
            zstd::encode_all(header(&root).as_bytes(), 1).unwrap(),
        )
        .unwrap();
        let (rows, pending, _) = history("Codex", &root).unwrap();
        assert_eq!((rows.len(), pending.len()), (1, 1));
        assert!(rows[0]["projectKey"].is_null() && rows[0]["cwd"].is_null());
        assert_eq!(rows[0]["projectConflict"], true);
        fs::write(
            &compressed,
            zstd::encode_all(header(&base).as_bytes(), 1).unwrap(),
        )
        .unwrap();
        let (rows, pending, _) = history("Codex", &root).unwrap();
        assert!(pending.is_empty() && rows.len() == 1 && rows[0]["projectKey"].is_string());
        drop(db);
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn compressed_session_header_can_supply_its_own_project_without_an_index() {
        let base = std::env::temp_dir().join(id());
        let root = base.join("sessions");
        let project = base.join("project");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir(&project).unwrap();
        let native = id();
        let path = root.join(format!("rollout-session-{native}.jsonl.zst"));
        let meta = json!({"type":"session_meta","payload":{"id":native,"cwd":project,
            "git":{"branch":"dev"},"instructions":"never-save-this"}});
        let text = format!("{meta}\nnever-save-this\n");
        let frame = zstd::encode_all(text.as_bytes(), 1).unwrap();
        fs::write(&path, &frame).unwrap();
        let (rows, pending, skipped) = history("Codex", &root).unwrap();
        assert_eq!((rows.len(), pending.len(), skipped), (1, 0, 0));
        assert_eq!(rows[0]["nativeId"], native);
        assert_eq!(rows[0]["branch"], "dev");
        assert_eq!(rows[0]["projectPath"], json!(project));
        assert_eq!(rows[0]["cwdFromHeader"], true);
        assert_eq!(rows[0]["bytes"], frame.len());
        assert_eq!(rows[0]["storage"], "jsonl.zst");
        assert!(!json!(rows).to_string().contains("never-save-this"));
        assert_eq!(fs::read(&path).unwrap(), frame);
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
        let db = Connection::open(base.join("state_5.sqlite")).unwrap();
        db.execute_batch("CREATE TABLE threads(id TEXT,rollout_path TEXT,cwd TEXT)")
            .unwrap();
        db.execute(
            "INSERT INTO threads VALUES(?,?,?)",
            params![native, path.with_extension("").to_str(), project.to_str()],
        )
        .unwrap();
        assert_eq!(history("Codex", &root).unwrap().0[0]["cwdFromHeader"], true);
        db.execute("UPDATE threads SET cwd=?", [base.to_str()])
            .unwrap();
        let (rows, pending, _) = history("Codex", &root).unwrap();
        assert!(rows.is_empty());
        assert_eq!(pending[0]["reason"], "记录与索引工作目录冲突");
        db.execute("UPDATE threads SET id=?", [id()]).unwrap();
        let (rows, pending, _) = history("Codex", &root).unwrap();
        assert!(rows.is_empty());
        assert_eq!(pending[0]["reason"], "索引与文件身份冲突");
        db.execute(
            "INSERT INTO threads VALUES(?,?,?)",
            params![native, path.to_str(), project.to_str()],
        )
        .unwrap();
        let (rows, pending, _) = history("Codex", &root).unwrap();
        assert!(rows.is_empty());
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0]["reason"], "普通记录与压缩记录的索引身份冲突");
        drop(db);
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn broken_conflicting_and_oversized_compressed_metadata_never_authorize_projects() {
        let base = std::env::temp_dir().join(id());
        let root = base.join("sessions");
        fs::create_dir_all(&root).unwrap();
        let native = id();
        let path = root.join(format!("rollout-session-{native}.jsonl.zst"));
        let header = |key: &str, size: usize| {
            let value = json!({"type":"session_meta","payload":{"id":key,"cwd":base,"extra":"x".repeat(size)}});
            zstd::encode_all(value.to_string().as_bytes(), 1).unwrap()
        };
        let mut truncated = header(&native, 0);
        truncated.pop();
        for frame in [
            truncated,
            header(&id(), 0),
            header(&native, 512 * 1024),
            vec![0x28, 0xb5, 0x2f, 0xfd],
        ] {
            fs::write(&path, frame).unwrap();
            let (rows, pending, _) = history("Codex", &root).unwrap();
            assert!(rows.is_empty());
            assert_eq!(pending.len(), 1);
        }
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn indexed_compressed_identity_is_discovery_only() {
        let base = std::env::temp_dir().join(id());
        let root = base.join("sessions");
        fs::create_dir_all(&root).unwrap();
        let native = id();
        let path = root.join(format!("rollout-session-{native}.jsonl.zst"));
        // Valid empty zstd frame. The reader must not claim to have verified its contents.
        fs::write(&path, [0x28, 0xb5, 0x2f, 0xfd, 0x20, 0, 1, 0, 0]).unwrap();
        let db = Connection::open(base.join("state_5.sqlite")).unwrap();
        db.execute_batch("CREATE TABLE threads(id TEXT,rollout_path TEXT,cwd TEXT)")
            .unwrap();
        db.execute(
            "INSERT INTO threads VALUES(?,?,?)",
            params![native, path.with_extension("").to_str(), base.to_str()],
        )
        .unwrap();
        drop(db);
        let (rows, unverified, _) = history("Codex", &root).unwrap();
        assert!(unverified.is_empty());
        assert_eq!(rows[0]["storage"], "jsonl.zst");
        assert_eq!(rows[0]["nativeId"], native);
        assert_eq!(rows[0]["cwdFromHeader"], false);
        assert!(rows[0]["evidence"].as_str().unwrap().contains("未核验内容"));
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
        fs::write(
            path.with_extension(""),
            json!({"type":"session_meta","payload":{"id":native,"cwd":base}}).to_string(),
        )
        .unwrap();
        let (rows, bad, _) = history("Codex", &root).unwrap();
        assert!(bad.is_empty());
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["storage"], "jsonl");
        assert_eq!(rows[0]["duplicateCount"], 1);
        fs::remove_dir_all(base).unwrap();
    }
}
