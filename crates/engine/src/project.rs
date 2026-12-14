//! Project previews live only for this connection. A durable intent precedes every system call.
use super::*;

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq)]
struct Target {
    root: PathBuf,
    root_key: String,
    parent_key: String,
    relative: String,
    identity: FileIdentity,
    manifest: FileIdentity,
    allocated: u64,
    change_time: (i64, i64),
    // Only live previews can authorize a move. Old receipts remain readable for recovery.
    #[serde(skip)]
    guard: Option<ReleaseGuard>,
}

#[derive(Clone, PartialEq, Eq)]
struct DirectoryAccess {
    uid: u32,
    gid: u32,
    mode: u32,
}

#[derive(Clone, PartialEq, Eq)]
struct ReleaseGuard {
    root_access: DirectoryAccess,
    root_changed: (i64, i64),
    parent_access: DirectoryAccess,
    git_key: String,
    current_key: (u64, u64),
    current_length: u64,
    current_changed: (i64, i64),
    current_links: u64,
}

impl Target {
    fn path(&self) -> PathBuf {
        self.root.join(&self.relative)
    }
    fn receipt(&self, key: &str, status: &str, reason: &str) -> Value {
        json!({"id":key,"path":self.path(),"bytes":self.allocated,"at":now(),
        "status":status,"reason":reason,"canRestore":false})
    }
}

#[derive(Default)]
pub(super) struct ProjectSelection {
    pub(super) fresh_scan: bool,
    inventory: String,
    epoch: i64,
    candidates: Vec<(Value, Target)>,
    preview: Option<(String, i64, Vec<Target>)>,
}

#[cfg(unix)]
mod inventory {
    use super::*;
    use std::{os::unix::fs::MetadataExt, process::Command};

    fn root_check(root: &Path) -> PResult<u64> {
        if !root.is_absolute()
            || root.starts_with("/System")
            || root.starts_with("/Library")
            || root.starts_with("/usr")
            || root.starts_with("/bin")
            || root.starts_with("/sbin")
            || root.starts_with("/private/etc")
            || root == Path::new("/private/tmp")
            || root == Path::new("/private/var")
            || root.parent() == Some(Path::new("/Users"))
            || root.parent() == Some(Path::new("/Volumes"))
            || root.to_string_lossy().chars().any(char::is_control)
            || root.components().count() < 3
            || root
                .components()
                .any(|p| matches!(p, std::path::Component::ParentDir))
            || root.canonicalize().map_err(err)? != root
            || std::env::home_dir().is_some_and(|h| h.starts_with(root))
            || root.ancestors().any(|p| {
                matches!(
                    p.file_name().and_then(|x| x.to_str()),
                    Some(".Trash" | ".Trashes" | ".git")
                )
            })
        {
            return Err("请选择项目的本地绝对路径，避开链接、主目录和系统目录".into());
        }
        check_directory(root)?;
        Ok(root.symlink_metadata().map_err(err)?.dev())
    }

    fn version(s: &str) -> Option<[u64; 3]> {
        let mut bits = s.split('.');
        let mut v = [0; 3];
        for n in &mut v {
            let x = bits.next()?;
            *n = x.parse().ok()?;
            if n.to_string() != x {
                return None;
            }
        }
        bits.next().is_none().then_some(v)
    }

    fn ensure_closed(path: &Path) -> PResult<()> {
        let result = Command::new("/usr/sbin/lsof")
            .args(["-n", "-P", "-F", "p", "--"])
            .arg(path)
            .output()
            .map_err(err)?;
        if result.status.code() != Some(1) || !result.stdout.is_empty() || !result.stderr.is_empty()
        {
            return Err("文件正在使用或无法核实占用".into());
        }
        Ok(())
    }

    fn release_guard(
        platform: &dyn Platform,
        root: &Path,
        newest: &Path,
        dev: u64,
    ) -> PResult<ReleaseGuard> {
        let directory = |path: &Path| -> PResult<fs::Metadata> {
            let m = path.symlink_metadata().map_err(err)?;
            if !m.is_dir() || m.dev() != dev {
                return Err("项目目录类型或所在卷已变化".into());
            }
            Ok(m)
        };
        let access = |m: &fs::Metadata| DirectoryAccess {
            uid: m.uid(),
            gid: m.gid(),
            mode: m.mode(),
        };
        let base = directory(root)?;
        let release = directory(&root.join("release"))?;
        let git_key = platform.directory_key(&root.join(".git"))?;
        let current = newest
            .symlink_metadata()
            .map_err(|_| "未找到匹配的当前版本发布包")?;
        if !current.is_file() || current.dev() != dev || current.len() == 0 || current.nlink() != 1
        {
            return Err("无法核实当前版本或当前版本存在硬链接".into());
        }
        Ok(ReleaseGuard {
            root_access: access(&base),
            root_changed: (base.ctime(), base.ctime_nsec()),
            // Moving a preceding item in this batch changes release's ctime.
            parent_access: access(&release),
            git_key,
            current_key: (current.dev(), current.ino()),
            current_length: current.len(),
            current_changed: (current.ctime(), current.ctime_nsec()),
            current_links: current.nlink(),
        })
    }

    pub(super) fn candidate(
        platform: &dyn Platform,
        root: &Path,
        relative: &str,
        check: &dyn Fn() -> PResult<()>,
    ) -> PResult<Target> {
        if !cfg!(target_os = "macos") {
            return Err("该平台尚未验证回收".into());
        }
        let dev = root_check(root)?;
        let parent = root.join("release");
        let path = root.join(relative);
        if path.parent() != Some(parent.as_path())
            || path.extension().and_then(|s| s.to_str()) != Some("dmg")
        {
            return Err("只支持 release 下的普通 DMG 发布包".into());
        }
        let root_key = platform.directory_key(root)?;
        let parent_key = platform.directory_key(&parent)?;
        let manifest_path = root.join("package.json");
        for p in [&parent, &path, &manifest_path, &root.join(".git")] {
            let m = p.symlink_metadata().map_err(err)?;
            if m.is_symlink() || m.dev() != dev {
                return Err("存在链接或卷边界".into());
            }
        }
        check_directory(&root.join(".git"))?;
        let m = manifest_path.symlink_metadata().map_err(err)?;
        if !m.is_file() || m.nlink() != 1 || m.len() > 1_048_576 {
            return Err("无法核实项目配置".into());
        }
        if !matches!(parent.join(".git").symlink_metadata(), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
        {
            return Err("发布目录可能属于另一仓库".into());
        }
        let manifest = identify(platform, &manifest_path)?;
        let bytes = fs::read(&manifest_path).map_err(err)?;
        if format!("{:x}", Sha256::digest(&bytes)) != manifest.sha256 {
            return Err("读取时项目配置已变化".into());
        }
        let config: Value = serde_json::from_slice(&bytes).map_err(err)?;
        if config["build"]["directories"]["output"] != "release" {
            return Err("没有声明 release 为 Electron 输出目录".into());
        }
        let name = config["name"]
            .as_str()
            .filter(|s| {
                !s.is_empty()
                    && s.bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
            })
            .ok_or("无法核实包名")?;
        let current = config["version"].as_str().ok_or("缺少发布版本")?;
        let old = relative
            .strip_prefix(&format!("release/{name}-"))
            .and_then(|s| s.strip_suffix(".dmg"))
            .and_then(version)
            .ok_or("文件名与包名或版本不符")?;
        if old >= version(current).ok_or("无法比较版本")? {
            return Err("保留当前或更新版本".into());
        }
        let newest = parent.join(format!("{name}-{current}.dmg"));
        let guard = release_guard(platform, root, &newest, dev)?;
        let target = path.symlink_metadata().map_err(err)?;
        if !target.is_file() || target.nlink() != 1 || target.len() == 0 {
            return Err("需要非空、独占的普通文件".into());
        }
        let clt_git = Path::new("/Library/Developer/CommandLineTools/usr/bin/git");
        let git = Command::new(if clt_git.is_file() {
            clt_git
        } else {
            Path::new("/usr/bin/git")
        })
        .env_clear()
        // Never discover an ancestor when .git is missing or incomplete.
        .env("GIT_DIR", root.join(".git"))
        .env("GIT_WORK_TREE", root)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("GIT_NO_LAZY_FETCH", "1")
        .args(["--no-optional-locks", "-c", "core.fsmonitor=false", "-C"])
        .arg(root)
        .args(["check-ignore", "-q", "--", relative])
        .output()
        .map_err(err)?;
        if !git.status.success() || !git.stderr.is_empty() {
            return Err("只处理明确被 Git 忽略且未跟踪的发布包".into());
        }
        let identity = identify_checked(platform, &path, check)?;
        let confirmed = path.symlink_metadata().map_err(err)?;
        if (target.ino(), target.ctime(), target.ctime_nsec())
            != (confirmed.ino(), confirmed.ctime(), confirmed.ctime_nsec())
        {
            return Err("读取期间文件发生变化".into());
        }
        ensure_closed(&path)?;
        if guard != release_guard(platform, root, &newest, dev)?
            || root_key != platform.directory_key(root)?
            || parent_key != platform.directory_key(&parent)?
        {
            return Err("核验过程中项目、访问权限或当前版本发布包已变化".into());
        }
        Ok(Target {
            root: root.into(),
            root_key,
            parent_key,
            relative: relative.into(),
            identity,
            manifest,
            allocated: target.blocks() * 512,
            change_time: (target.ctime(), target.ctime_nsec()),
            guard: Some(guard),
        })
    }

    #[cfg(target_os = "macos")]
    fn releases(
        platform: &dyn Platform,
        root: &Path,
        key: &str,
        local: &fs::Metadata,
        check: &dyn Fn() -> PResult<()>,
    ) -> PResult<Vec<PathBuf>> {
        if root.starts_with("/Volumes")
            || root_check(root)? != local.dev()
            || platform.directory_key(root)? != key
        {
            return Err("项目路径或身份无法核实".into());
        }
        let local_dir = |path: &Path| -> PResult<()> {
            let m = path.symlink_metadata().map_err(err)?;
            if !m.is_dir() || m.dev() != local.dev() || m.uid() != local.uid() {
                return Err("跳过链接、共享或跨卷目录".into());
            }
            Ok(())
        };
        local_dir(root)?;
        let git = root.join(".git");
        local_dir(&git)?;
        let head = git.join("HEAD").symlink_metadata().map_err(err)?;
        if !head.is_file() || head.dev() != local.dev() || head.uid() != local.uid() {
            return Err("无法核实仓库 HEAD".into());
        }
        local_dir(&git.join("objects"))?;
        local_dir(&git.join("refs"))?;
        let release = root.join("release");
        if matches!(release.symlink_metadata(),Err(e) if e.kind()==std::io::ErrorKind::NotFound) {
            return Ok(vec![]);
        }
        local_dir(&release)?;
        let mut paths = vec![];
        for (index, entry) in fs::read_dir(&release).map_err(err)?.enumerate() {
            check()?;
            if index >= 4096 {
                return Err("发布目录条目过多".into());
            }
            let path = entry.map_err(err)?.path();
            if path.extension().is_some_and(|ext| ext == "dmg") {
                paths.push(path);
            }
        }
        paths.sort();
        Ok(paths)
    }

    // No recursion or direct path input. A session points to a project, never to a
    // removable file. Every item must independently pass the normal release checks.
    #[cfg(target_os = "macos")]
    pub(super) fn recommendations(
        platform: &dyn Platform,
        local: &fs::Metadata,
        scan: &Value,
        selection: &mut ProjectSelection,
        check: &dyn Fn() -> PResult<()>,
    ) -> PResult<Value> {
        let mut roots = HashSet::new();
        let mut files = HashSet::new();
        let (mut projects, mut inspected, mut protected) = (0, 0, 0);
        let (mut skipped, mut limited, mut index_only) = (false, false, false);
        let mut budget = 2u64 * 1024 * 1024 * 1024;
        let mut bytes = 0;
        'projects: for row in scan["rows"].as_array().ok_or("缺少会话列表")? {
            check()?;
            let (Some(path), Some(key)) = (row["projectPath"].as_str(), row["projectKey"].as_str())
            else {
                skipped = true;
                continue;
            };
            if row["projectConflict"] == true {
                skipped = true;
                continue;
            }
            if row["cwdFromHeader"] != true {
                index_only = true;
                continue;
            }
            if roots.contains(key) {
                continue;
            }
            // Discovery can use lexical ancestors. Authorization needs a live directory.
            let root = Path::new(path);
            let cwd = row["cwd"].as_str().unwrap_or_default();
            let dir = Path::new(cwd);
            if !dir.is_absolute()
                || !dir.starts_with(root)
                || dir.starts_with("/Volumes")
                || dir.canonicalize().as_deref().ok() != Some(dir)
                || !dir
                    .symlink_metadata()
                    .is_ok_and(|m| m.is_dir() && m.dev() == local.dev() && m.uid() == local.uid())
                || session_metadata::project_root(cwd) != root
            {
                skipped = true;
                continue;
            }
            roots.insert(key);
            if roots.len() > 64 {
                limited = true;
                break;
            }
            let Ok(paths) = releases(platform, root, key, local, check) else {
                check()?;
                skipped = true;
                continue;
            };
            projects += 1;
            for path in paths {
                check()?;
                if inspected >= 64 {
                    limited = true;
                    break 'projects;
                }
                inspected += 1;
                protected += 1;
                let Some(relative) = path.strip_prefix(root).ok().and_then(Path::to_str) else {
                    continue;
                };
                let Ok(meta) = path.symlink_metadata() else {
                    skipped = true;
                    continue;
                };
                if !meta.is_file() || meta.uid() != local.uid() {
                    continue;
                }
                if meta.len() > budget {
                    limited = true;
                    continue;
                }
                budget -= meta.len();
                let Ok(target) = candidate(platform, root, relative, check) else {
                    check()?;
                    continue;
                };
                if target.root_key != key || !files.insert(target.identity.key.clone()) {
                    skipped = true;
                    continue;
                }
                protected -= 1;
                bytes += target.allocated;
                let item = json!({"id":id(),"root":root,"path":relative,"kind":"旧版发布包","bytes":target.allocated,
                    "selectable":true,"reason":"包名匹配，版本低于项目声明，当前包存在且 Git 已忽略旧包。旧包可能是唯一副本。"});
                selection.candidates.push((item, target));
            }
        }
        let mut warnings = vec![];
        if ["errors", "unverified"]
            .iter()
            .any(|field| scan[*field].as_array().is_some_and(|v| !v.is_empty()))
        {
            warnings.push("部分来源或会话未核实，建议仅覆盖已确认的关联项目。");
        }
        if index_only {
            warnings.push("压缩记录或仅有索引的路径不用于自动检查。可从项目页单独盘点。");
        }
        if skipped {
            warnings.push("部分会话缺少可核实的本地 Git 主目录，或发布目录受限，已跳过。");
        }
        if limited {
            warnings.push("达到自动检查上限，未检查的项目和文件全部保留。可单独盘点项目。");
        }
        selection.inventory = id();
        selection
            .candidates
            .sort_by_key(|(_, t)| std::cmp::Reverse(t.allocated));
        let items = selection
            .candidates
            .iter()
            .map(|(row, _)| row)
            .collect::<Vec<_>>();
        Ok(
            json!({"id":selection.inventory,"items":items,"projects":projects,"bytes":bytes,
            "protected":protected,"warnings":warnings}),
        )
    }

    struct Meter<'a> {
        check: &'a dyn Fn() -> PResult<()>,
        dev: u64,
        seen: HashSet<(u64, u64)>,
        remaining: usize,
        skipped: usize,
        links: usize,
    }
    impl Meter<'_> {
        fn size(&mut self, path: &Path, depth: u32) -> u64 {
            match self.measure(path, depth) {
                Ok(n) => n,
                Err(_) => {
                    self.skipped += 1;
                    0
                }
            }
        }
        fn measure(&mut self, path: &Path, depth: u32) -> PResult<u64> {
            (self.check)()?;
            if self.remaining == 0 || depth > 96 {
                return Err("盘点达到上限".into());
            }
            self.remaining -= 1;
            let m = path.symlink_metadata().map_err(err)?;
            if m.is_symlink() {
                self.links += 1;
                return Ok(0);
            }
            if m.dev() != self.dev {
                return Err("越界".into());
            }
            if !self.seen.insert((m.dev(), m.ino())) {
                return Ok(0);
            }
            if m.is_file() {
                return Ok(m.blocks() * 512);
            }
            if !m.is_dir() {
                return Err("特殊对象".into());
            }
            let mut sum = 0;
            for child in fs::read_dir(path).map_err(err)? {
                if self.remaining == 0 || (self.check)().is_err() {
                    self.skipped += 1;
                    break;
                }
                match child {
                    Ok(e) => sum += self.size(&e.path(), depth + 1),
                    Err(_) => self.skipped += 1,
                }
            }
            Ok(sum)
        }
    }

    pub(super) fn scan(
        platform: &dyn Platform,
        root: &Path,
        selection: &mut ProjectSelection,
        check: &dyn Fn() -> PResult<()>,
    ) -> PResult<Value> {
        let dev = root_check(root)?;
        let mut meter = Meter {
            check,
            dev,
            seen: HashSet::new(),
            remaining: 250_000,
            skipped: 0,
            links: 0,
        };
        let mut items = vec![];
        let mut total = 0u64;
        let mut warnings = vec![];
        let mut paths = vec![];
        for entry in fs::read_dir(root).map_err(err)? {
            check()?;
            let path = entry.map_err(err)?.path();
            if path == root.join("release")
                && path
                    .symlink_metadata()
                    .is_ok_and(|m| m.is_dir() && m.dev() == dev)
            {
                for child in fs::read_dir(path).map_err(err)? {
                    check()?;
                    paths.push(child.map_err(err)?.path());
                    if paths.len() >= 10000 {
                        return Err("顶层条目过多，请缩小范围".into());
                    }
                }
            } else {
                paths.push(path)
            }
            if paths.len() >= 10000 {
                return Err("顶层条目过多，请缩小范围".into());
            }
        }
        paths.sort();
        let mut inspected = 0;
        for path in paths {
            let bytes = meter.size(&path, 0);
            check()?;
            total += bytes;
            let Some(relative) = path.strip_prefix(root).map_err(err)?.to_str() else {
                meter.skipped += 1;
                continue;
            };
            let release = relative.starts_with("release/") && relative.ends_with(".dmg");
            let kind = match relative {
                ".git" => "Git 元数据",
                "node_modules" | ".venv" | "venv" => "依赖目录",
                "dist" | "out" | "build" | "target" | ".next" => "构建目录",
                "logs" | ".cache" | ".pytest_cache" => "日志或缓存",
                _ if release => "发布包",
                _ => "项目文件",
            };
            let key = id();
            let candidate = if release {
                inspected += 1;
                if inspected <= 64 {
                    candidate(platform, root, relative, check)
                } else {
                    Err("超出发布包核验上限".into())
                }
            } else {
                Err("只读盘点，保留原件".into())
            };
            let reason = match &candidate {
                Ok(_) => "包名与旧版本匹配，Git 已忽略。可能是唯一副本，仅支持手动移入废纸篓。",
                Err(message) => message,
            };
            let row = json!({"id":key,"path":relative,"kind":kind,"bytes":bytes,"selectable":candidate.is_ok(),"reason":reason});
            if let Ok(t) = candidate {
                selection.candidates.push((row.clone(), t));
            }
            items.push(row);
        }
        if meter.links > 0 {
            warnings.push(format!(
                "跳过 {} 个符号链接，未跟随链接读取目标。",
                meter.links
            ));
        }
        if meter.skipped > 0 {
            warnings.push(format!(
                "不完整盘点，跳过 {} 处跨卷、特殊文件、不可读或超限对象。保留所有文件。",
                meter.skipped
            ));
            selection.candidates.clear();
            for item in &mut items {
                if item["selectable"] == true {
                    item["selectable"] = json!(false);
                    item["reason"] = json!("扫描不完整，请先核查");
                }
            }
        }
        items.sort_by_key(|x| std::cmp::Reverse(x["bytes"].as_u64().unwrap_or(0)));
        check()?;
        selection.inventory = id();
        Ok(
            json!({"id":selection.inventory,"root":root,"items":items,"warnings":warnings,"bytes":total}),
        )
    }
}

impl Engine {
    pub(super) fn open_projects(&self) -> PResult<()> {
        self.db.execute("UPDATE project_actions SET state='skipped',receipt=json_set(receipt,'$.status','已跳过','$.reason','应用关闭前尚未执行，请重新预览') WHERE state='queued'",[]).map_err(err)?;
        self.db.execute("UPDATE project_actions SET state='unknown',receipt=json_set(receipt,'$.status','待核实','$.canRestore',json('false'),'$.reason','操作中断，请核对原路径和废纸篓，不会自动重试') WHERE state IN ('moving','restoring')",[]).map_err(err)?;
        Ok(())
    }
    fn project_epoch(&self) -> PResult<i64> {
        self.db
            .query_row(
                "SELECT coalesce(max(rowid),0) FROM workspace_scans",
                [],
                |r| r.get(0),
            )
            .map_err(err)
    }
    /// Consume only the immediately preceding workspace scan on this connection.
    pub fn scan_recommendations(
        &mut self,
        scan: &Value,
        check: &dyn Fn() -> PResult<()>,
    ) -> PResult<Value> {
        let fresh = self.project.fresh_scan;
        self.project = ProjectSelection::default();
        check()?;
        #[cfg(target_os = "macos")]
        {
            let epoch = self.project_epoch()?;
            if !fresh
                || !self
                    .db
                    .query_row(
                        "SELECT body=?1 FROM workspace_scans WHERE rowid=?2",
                        params![scan.to_string(), epoch],
                        |r| r.get::<_, bool>(0),
                    )
                    .map_err(err)?
            {
                return Err("请重新扫描所选来源".into());
            }
            let mut selection = ProjectSelection {
                epoch,
                ..Default::default()
            };
            let report = inventory::recommendations(
                self.platform.as_ref(),
                &self.data.metadata().map_err(err)?,
                scan,
                &mut selection,
                check,
            )?;
            check()?;
            self.project = selection;
            Ok(report)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (scan, fresh);
            Err("自动检查旧发布包仅支持 macOS".into())
        }
    }
    pub fn project_inventory(&mut self, root: String) -> PResult<Value> {
        self.project_inventory_checked(root, &|| Ok(()))
    }
    pub fn project_inventory_checked(
        &mut self,
        root: String,
        check: &dyn Fn() -> PResult<()>,
    ) -> PResult<Value> {
        self.project = ProjectSelection::default();
        check()?;
        #[cfg(unix)]
        {
            let mut selection = ProjectSelection {
                epoch: self.project_epoch()?,
                ..Default::default()
            };
            let mut report = inventory::scan(
                self.platform.as_ref(),
                Path::new(&root),
                &mut selection,
                check,
            )?;
            checkouts::annotate(Path::new(&root), &mut report);
            report["receipts"] = self.project_receipts()?;
            check()?;
            self.project = selection;
            Ok(report)
        }
        #[cfg(not(unix))]
        {
            let _ = root;
            Err("项目盘点优先在 macOS 验证".into())
        }
    }
    fn verify_release(&self, target: &Target) -> PResult<()> {
        #[cfg(unix)]
        {
            let actual = inventory::candidate(
                self.platform.as_ref(),
                &target.root,
                &target.relative,
                &|| Ok(()),
            )?;
            if actual == *target {
                return Ok(());
            }
            let reason = if actual.identity != target.identity {
                "旧安装包内容或身份已变化"
            } else if actual.change_time != target.change_time {
                "旧安装包的文件属性已变化"
            } else if actual.allocated != target.allocated {
                "旧安装包的磁盘占用已变化"
            } else if actual.manifest != target.manifest {
                "项目发布配置已变化"
            } else if actual.guard.as_ref().map(|g| g.root_changed)
                != target.guard.as_ref().map(|g| g.root_changed)
            {
                "项目根目录已变化"
            } else {
                "当前版本、仓库身份或目录权限已变化"
            };
            Err(format!("{reason}，请重新扫描"))
        }
        #[cfg(not(unix))]
        {
            let _ = target;
            Err("此平台尚未开放项目回收".into())
        }
    }
    pub fn preview_project(&mut self, inventory_id: String, ids: Vec<String>) -> PResult<Value> {
        self.project.preview = None;
        if ids.is_empty()
            || inventory_id != self.project.inventory
            || self.project.epoch != self.project_epoch()?
        {
            return Err("请选择当前盘点中的旧发布包".into());
        }
        let mut seen = HashSet::new();
        let mut targets = vec![];
        let mut items = vec![];
        let mut total = 0;
        for key in ids {
            let (item, target) = self
                .project
                .candidates
                .iter()
                .find(|(r, _)| r["id"] == key)
                .ok_or("该文件不在可操作清单")?;
            if !seen.insert(&target.identity.key) {
                return Err("不可重复处理同一文件".into());
            }
            self.verify_release(target)?;
            targets.push(target.clone());
            items.push(item.clone());
            total += target.allocated;
        }
        let preview = id();
        self.project.preview = Some((preview.clone(), now(), targets));
        Ok(json!({"id":preview,"bytes":total,"items":items}))
    }

    pub fn execute_project(&mut self, preview_id: String) -> PResult<Value> {
        let prior = self.project_rows(Some(&preview_id))?;
        if !prior.is_empty() {
            return Ok(json!({"receipts":prior}));
        }
        let (preview, at, targets) = self.project.preview.take().ok_or("缺少有效预览")?;
        if self.project.epoch != self.project_epoch()?
            || preview != preview_id
            || !(0..=300_000).contains(&(now() - at))
        {
            return Err("预览已失效".into());
        }
        self.project = ProjectSelection::default();
        let batch: Vec<_> = targets.into_iter().map(|t| (id(), t)).collect();
        let tx = self.db.transaction().map_err(err)?;
        for (key, target) in &batch {
            let pending = target.receipt(&key, "待核实", "执行中，请勿重复操作");
            tx.execute("INSERT INTO project_actions(id,preview,root,target,state,receipt) VALUES(?,?,?,?,'queued',?)",
                params![key,preview,target.root.to_str(),json!(target).to_string(),pending.to_string()]).map_err(err)?;
        }
        tx.commit().map_err(err)?;
        let mut receipts = vec![];
        for (key, target) in batch {
            if self
                .db
                .execute(
                    "UPDATE project_actions SET state='moving' WHERE id=? AND state='queued'",
                    [&key],
                )
                .map_err(err)?
                != 1
            {
                return Err("该清理任务不再有效".into());
            }
            let mut token = None;
            let (state, receipt) = match self.verify_release(&target) {
                Err(reason) => ("skipped", target.receipt(&key, "已跳过", &reason)),
                Ok(()) => match self.platform.recycle_release(
                    &target.root,
                    &target.path(),
                    &target.identity,
                    &target.root_key,
                    &target.parent_key,
                ) {
                    Ok(result) => {
                        let mut row = target.receipt(
                            &key,
                            "已移入废纸篓",
                            "已核对系统返回位置。可用空间变化是卷观测值，未必来自本次操作。",
                        );
                        row["freeDelta"] =
                            json!(result.after_bytes as i64 - result.before_bytes as i64);
                        row["canRestore"] = json!(true);
                        token = Some(result.token);
                        ("moved", row)
                    }
                    Err(reason) => ("unknown", target.receipt(&key, "待核实", &reason)),
                },
            };
            self.db
                .execute(
                    "UPDATE project_actions SET state=?,receipt=?,token=? WHERE id=?",
                    params![state, receipt.to_string(), token, key],
                )
                .map_err(err)?;
            receipts.push(receipt)
        }
        Ok(json!({"receipts":receipts}))
    }
    pub fn restore_project(&mut self, receipt_id: String) -> PResult<Value> {
        let (raw, token, original): (String, String, String) = self
            .db
            .query_row(
                "SELECT target,token,receipt FROM project_actions WHERE id=? AND state='moved'",
                [&receipt_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .map_err(|_| "缺少可恢复的回执")?;
        let t: Target = parse(&raw)?;
        let original: Value = parse(&original)?;
        if t.root.canonicalize().map_err(err)? != t.root
            || self.platform.directory_key(&t.root)? != t.root_key
            || self.platform.directory_key(&t.root.join("release"))? != t.parent_key
        {
            return Err("恢复目录身份已变化，请检查废纸篓".into());
        }
        if t.path().symlink_metadata().is_ok() || t.path().try_exists().map_err(err)? {
            return Err("原路径已被占用，将保留同名文件".into());
        }
        if self
            .db
            .execute(
                "UPDATE project_actions SET state='restoring' WHERE id=? AND state='moved'",
                [&receipt_id],
            )
            .map_err(err)?
            != 1
        {
            return Err("回执状态改变".into());
        }
        let result = self
            .platform
            .restore_release(&t.root, &t.path(), &t.identity, &token);
        let (state, mut row) = match result {
            Ok(()) => (
                "restored",
                t.receipt(&receipt_id, "已恢复", "已在原路径复核文件身份和内容"),
            ),
            Err(reason) => ("unknown", t.receipt(&receipt_id, "待核实", &reason)),
        };
        row["recycleReceipt"] = original;
        self.db
            .execute(
                "UPDATE project_actions SET state=?,receipt=? WHERE id=?",
                params![state, row.to_string(), receipt_id],
            )
            .map_err(err)?;
        Ok(row)
    }
    fn project_rows(&self, preview: Option<&str>) -> PResult<Vec<Value>> {
        let mut stmt=self.db.prepare("SELECT receipt FROM project_actions WHERE ?1 IS NULL OR preview=?1 ORDER BY CASE WHEN ?1 IS NULL THEN -rowid ELSE rowid END").map_err(err)?;
        let rows = stmt
            .query_map([preview], |r| r.get::<_, String>(0))
            .map_err(err)?;
        rows.map(|r| parse(&r.map_err(err)?)).collect()
    }
    pub fn project_receipts(&mut self) -> PResult<Value> {
        Ok(Value::Array(self.project_rows(None)?))
    }
}
