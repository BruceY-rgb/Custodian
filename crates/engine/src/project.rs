//! Project previews live only for this connection. A durable intent precedes every system call.
use super::*;
#[cfg(unix)]
mod cache;
#[cfg(target_os = "macos")]
pub(crate) use cache::large::Memo;
#[cfg(unix)]
mod folder;
#[cfg(target_os = "macos")]
pub(crate) mod provenance;

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq)]
#[serde(untagged)]
enum Manifest {
    Project(FileIdentity),
    #[cfg(target_os = "macos")]
    Tool { directories: Vec<(u64, u32)>, #[serde(default)] attributes: String },
    #[cfg(target_os = "macos")]
    Extension { parents: Vec<(u64, u32)> },
    #[cfg(target_os = "macos")]
    Graphics { #[serde(rename="graphicsParents")] parents: Vec<(u64,u32)>, attributes: String },
}

#[cfg(target_os = "macos")]
pub(crate) mod tools;

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq)]
struct Target {
    root: PathBuf,
    root_key: String,
    parent_key: String,
    relative: String,
    identity: FileIdentity,
    manifest: Manifest,
    allocated: u64,
    change_time: (i64, i64),
    // Only live previews can authorize a move. Old receipts remain readable for recovery.
    #[serde(skip)]
    guard: Option<ReleaseGuard>,
    #[cfg(unix)]
    #[serde(skip)]
    cache_guard: Option<cache::Guard>,
    // Persisted so a later restore knows the entry is a directory.
    #[cfg(unix)]
    #[serde(default)]
    folder: Option<folder::Folder>,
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

// The data-fork digest does not cover a second, possibly irreplaceable stream.
#[cfg(unix)]
fn require_plain_data(path: &Path) -> PResult<()> {
    #[cfg(target_os = "macos")]
    match path.join("..namedfork/rsrc").metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
        Ok(m) if m.len() == 0 => (),
        _ => return Err("包含额外资源或无法核实资源分支，保留原文件".into()),
    }
    let _ = path;
    Ok(())
}

impl Target {
    fn path(&self) -> PathBuf {
        self.root.join(&self.relative)
    }
    fn is_extension(&self) -> bool {
        #[cfg(target_os = "macos")]
        if matches!(self.manifest, Manifest::Extension { .. }) {return true}
        false
    }
    fn is_graphics(&self) -> bool {
        #[cfg(target_os = "macos")]
        if matches!(self.manifest, Manifest::Graphics { .. }) {return true}
        false
    }
    fn is_folder(&self) -> bool {
        #[cfg(unix)]
        {
            self.folder.is_some() || self.is_extension() || self.is_graphics()
        }
        #[cfg(not(unix))]
        {
            false
        }
    }
    fn moved_note(&self) -> &'static str {
        if self.is_graphics() { return "图形缓存会重新生成。撤销不会覆盖新目录。" }
        if self.is_extension() { return "已移走过期版本。撤销可恢复目录，不改变编辑器的过期标记。" }
        #[cfg(unix)]
        match &self.folder {
            Some(f) if f.worktree => {
                return "分支和提交仍在原仓库。清空废纸篓后，可在原仓库运行 git worktree prune 清除登记。"
            }
            Some(_) => return "下次构建会重新生成。如果原位置已有新文件夹，将无法直接恢复。",
            None => {}
        }
        "已核对系统返回位置。可用空间变化是卷观测值，未必来自本次操作。"
    }
    fn is_worktree(&self) -> bool {
        #[cfg(unix)]
        {
            self.folder.as_ref().is_some_and(|f| f.worktree)
        }
        #[cfg(not(unix))]
        {
            false
        }
    }
    fn gone_note(&self) -> &'static str {
        if self.is_worktree() {
            "废纸篓已清空，或已移到别处，无法在这里恢复。分支和提交仍在原仓库，可以重新创建工作树。"
        } else if self.is_folder() && !self.is_extension() && !self.is_graphics() {
            "废纸篓已清空，或已移到别处，无法在这里恢复。下次构建会重新生成。"
        } else {
            "废纸篓已清空，或已移到别处，无法在这里恢复。"
        }
    }
    fn incomplete_note(&self) -> &'static str {
        if self.is_worktree() {
            "里面的文件有缺少或改动，可能是清空废纸篓时中断，已留在废纸篓。分支和提交仍在原仓库，可以重新创建工作树。"
        } else {
            "里面的文件有缺少或改动，可能是清空废纸篓时中断，已留在废纸篓。下次构建会重新生成。"
        }
    }
    fn restored_note(&self) -> &'static str {
        if self.is_folder() {
            "已在原路径核对文件夹，里面的文件没有缺少或改动"
        } else {
            "已在原路径复核文件身份和内容"
        }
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

    pub(super) fn root_check(root: &Path) -> PResult<u64> {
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
            || std::env::home_dir().is_some_and(|h| {
                h.starts_with(root)
                    || [".npm", ".yarn/berry", "Library/pnpm/store"]
                        .iter()
                        .any(|s| root.starts_with(h.join(s)))
            })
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

    pub(super) fn version(s: &str) -> Option<[u64; 3]> {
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

    pub(super) fn ensure_closed(path: &Path) -> PResult<()> {
        closed_group(&[path.to_owned()])
    }

    pub(super) fn closed_group(paths: &[PathBuf]) -> PResult<()> {
        for chunk in path_chunks(paths) {
            closed_chunk(chunk)?;
        }
        Ok(())
    }

    // Bound the actual argv size, not the number of files in the inventory.
    fn path_chunks(mut paths: &[PathBuf]) -> impl Iterator<Item = &[PathBuf]> {
        std::iter::from_fn(move || {
            if paths.is_empty() { return None; }
            let mut size = 0;
            let n = paths.iter().take_while(|p| {
                size += p.as_os_str().len() + 16;
                size <= 96 * 1024
            }).count().max(1);
            let (chunk, rest) = paths.split_at(n);
            paths = rest;
            Some(chunk)
        })
    }

    fn closed_chunk(paths: &[PathBuf]) -> PResult<()> {
        let result = Command::new("/usr/sbin/lsof")
            .args(["-n", "-P", "-F", "p", "--"])
            .args(paths)
            .output()
            .map_err(err)?;
        if result.status.code() != Some(1) || !result.stdout.is_empty() || !result.stderr.is_empty()
        {
            return Err("文件正在使用或无法核实占用".into());
        }
        Ok(())
    }

    fn ignore_command(root: &Path) -> Command {
        let clt_git = Path::new("/Library/Developer/CommandLineTools/usr/bin/git");
        let mut git = Command::new(if clt_git.is_file() {
            clt_git
        } else {
            Path::new("/usr/bin/git")
        });
        git.env_clear()
            // Never discover an ancestor when .git is missing or incomplete.
            .env("GIT_DIR", root.join(".git"))
            .env("GIT_WORK_TREE", root)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_ALLOW_PROTOCOL", "")
            .env("GIT_NO_LAZY_FETCH", "1")
            .args(["--no-optional-locks", "-c", "core.fsmonitor=false", "-C"])
            .arg(root)
            .arg("check-ignore");
        git
    }

    // All allowed cache paths use a restricted ASCII grammar. Git returns
    // one literal name per line. Never apply a batch exit status to a path.
    fn ignored_caches(root: &Path, paths: &[PathBuf], remaining: usize) -> HashSet<String> {
        let wanted: Vec<_> = paths
            .iter()
            .take(remaining)
            .filter_map(|p| p.strip_prefix(root).ok()?.to_str())
            .filter(|p| crate::automatic::cache_path(p))
            .collect();
        if wanted.is_empty() {
            return HashSet::new();
        }
        let Ok(out) = ignore_command(root).arg("--").args(&wanted).output() else {
            return HashSet::new();
        };
        if !out.status.success() || !out.stderr.is_empty() || !out.stdout.ends_with(b"\n") {
            return HashSet::new();
        }
        let Ok(names) = std::str::from_utf8(&out.stdout) else {
            return HashSet::new();
        };
        names
            .lines()
            .filter(|s| wanted.contains(s))
            .map(String::from)
            .collect()
    }

    pub(super) fn require_ignored(root: &Path, relative: &str) -> PResult<()> {
        let git = ignore_command(root)
            .args(["-q", "--", relative])
            .output()
            .map_err(err)?;
        if !git.status.success() || !git.stderr.is_empty() {
            return Err("只处理明确被 Git 忽略且未跟踪的文件".into());
        }
        Ok(())
    }

    // Only single-segment UDIF images. This checks structure without
    // mounting the image, opening the embedded file system or trusting a suffix.
    fn disk_image(path: &Path, expected: &fs::Metadata) -> PResult<()> {
        use std::os::unix::fs::{FileExt, OpenOptionsExt};
        let invalid = "文件不符合可识别的磁盘映像格式，保留原件";
        let mut options = fs::OpenOptions::new();
        options.read(true);
        #[cfg(target_os = "macos")]
        options.custom_flags(0x20000000 | 0x4); // O_NOFOLLOW_ANY | O_NONBLOCK
        let file = options.open(path).map_err(err)?;
        let m = file.metadata().map_err(err)?;
        if (m.dev(), m.ino(), m.len()) != (expected.dev(), expected.ino(), expected.len())
            || !m.is_file()
            || m.len() <= 512
        {
            return Err(invalid.into());
        }
        let mut footer = [0u8; 512];
        let end = m.len() - 512;
        file.read_exact_at(&mut footer, end).map_err(err)?;
        let number = |i: usize| u64::from_be_bytes(footer[i..i + 8].try_into().unwrap());
        if &footer[..12] != b"koly\0\0\0\x04\0\0\x02\0"
            || number(56) != 0x0000000100000001
            || number(32) == 0
            || number(224) == 0
            || number(24)
                .checked_add(number(32))
                .is_none_or(|n| n > number(216))
            || number(216).checked_add(number(224)).is_none_or(|n| n > end)
        {
            return Err(invalid.into());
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
        if crate::automatic::cache_path(relative) {
            return cache::candidate(platform, root, relative, check, None);
        }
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
        require_plain_data(&path)?;
        disk_image(&path, &target)?;
        disk_image(&newest, &newest.symlink_metadata().map_err(err)?)
            .map_err(|_| "无法核实当前版本的磁盘映像，保留所有旧版本")?;
        require_ignored(root, relative)?;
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
            manifest: Manifest::Project(manifest),
            allocated: target.blocks() * 512,
            change_time: (target.ctime(), target.ctime_nsec()),
            guard: Some(guard),
            cache_guard: None,
            folder: None,
        })
    }

    #[cfg(target_os = "macos")]
    fn absent(path: &Path) -> bool {
        matches!(path.symlink_metadata(),Err(e) if e.kind()==std::io::ErrorKind::NotFound)
    }
    #[cfg(target_os = "macos")]
    fn artifacts(
        platform: &dyn Platform,
        root: &Path,
        key: &str,
        local: &fs::Metadata,
        catalog: &mut cache::shared::Scan,
        usage: Option<&folder::Usage>,
        check: &dyn Fn() -> PResult<()>,
    ) -> PResult<(Vec<PathBuf>, bool)> {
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
        let mut partial = false;
        let mut paths = vec![];
        use crate::automatic::{CARGO_DIRS, NPM, TS_DIRS};
        let mut rust = Vec::new();
        'directories: for sub in TS_DIRS
            .into_iter()
            .chain(["release", "node_modules"])
            .chain(CARGO_DIRS)
        {
            let mut dir = root.to_owned();
            for component in Path::new(sub) {
                dir.push(component);
                if absent(&dir) {
                    continue 'directories;
                }
                if local_dir(&dir).is_err() || !absent(&dir.join(".git")) {
                    // A redirected release directory invalidates the project boundary.
                    // Optional cache locations may be absent or redirected independently.
                    if sub == "release" {
                        return Err("发布目录无法核实".into());
                    }
                    partial = true;
                    continue 'directories;
                }
            }
            if sub == "node_modules" {
                let index = root.join(NPM);
                if !absent(&index) {
                    paths.push(index);
                }
                continue;
            }
            let Ok(entries) = fs::read_dir(&dir) else {
                partial = true;
                continue;
            };
            let cargo = CARGO_DIRS.contains(&sub);
            let ext = if cargo {
                "rmeta"
            } else if sub == "release" {
                "dmg"
            } else {
                "tsbuildinfo"
            };
            let mut found = Vec::new();
            for (index, entry) in entries.enumerate() {
                check()?;
                if index >= 4096 {
                    partial = true;
                    continue 'directories;
                }
                let path = entry.map_err(err)?.path();
                if path.extension().is_some_and(|s| s == ext) {
                    if cargo
                        && (absent(&path.with_extension("rlib"))
                            || !path
                                .symlink_metadata()
                                .is_ok_and(|m| m.is_file() && m.nlink() == 1))
                    {
                        continue;
                    }
                    found.push(path);
                }
            }
            if cargo {
                rust.extend(found);
            } else {
                paths.extend(found);
            }
        }
        paths.sort();
        // Apply the existing per-project cap after ranking by allocated
        // size. A matching path alone never counts as reclaimable space.
        let rank = |p: &PathBuf| {
            (
                std::cmp::Reverse(p.symlink_metadata().map_or(0, |m| m.blocks())),
                p.clone(),
            )
        };
        rust.retain(|p| {
            p.symlink_metadata()
                .is_ok_and(|m| m.len() <= cache::large::LIMIT)
                && p.with_extension("rlib").symlink_metadata().is_ok_and(|m| {
                    m.is_file() && m.nlink() == 1 && m.len() <= cache::large::LIB_LIMIT
                })
        });
        rust.sort_by_cached_key(rank);
        if rust.len() > 12 {
            partial = true;
            rust.truncate(12);
        }
        match usage
            .ok_or_else(|| String::from("无法核实缓存占用"))
            .and_then(|u| cache::large::discover(platform, root, local, check, catalog, u))
        {
            Ok(mut blobs) => {
                blobs.sort_by_cached_key(rank);
                if blobs.len() > 12 {
                    partial = true;
                    blobs.truncate(12);
                }
                rust.extend(blobs);
            }
            Err(_) => {
                check()?;
                partial = true;
            }
        }
        for possible in [
            cache::incremental::discover(root, local, check),
            cache::stores::discover(platform, root, local, check, catalog),
        ] {
            check()?;
            if let Ok(mut found) = possible {
                found.sort_by_cached_key(rank);
                found.dedup();
                if found.len() > 12 {
                    partial = true;
                    found.truncate(12)
                }
                rust.extend(found);
            }
        }
        rust.sort_by_cached_key(rank);
        paths.extend(rust);
        Ok((paths, partial))
    }

    // No recursion or direct path input. A session points to a project, never to a
    // removable file. Each artifact must pass its own checks.
    #[cfg(target_os = "macos")]
    pub(super) fn recommendations(
        memo: &mut Memo,
        platform: &dyn Platform,
        data: &Path,
        scan: &Value,
        selection: &mut ProjectSelection,
        check: &dyn Fn() -> PResult<()>,
        progress: Progress,
    ) -> PResult<Value> {
        let local = data.metadata().map_err(err)?;
        let mut roots = HashSet::new();
        let mut files = HashSet::new();
        let mut inspected_roots = vec![];
        let mut linked = Vec::new();
        let mut markers = std::collections::HashMap::new();
        let mut retained = vec![];
        let mut inspected = 0;
        let (mut skipped, mut limited, mut index_only) = (false, false, false);
        let mut usage_unknown = false;
        let mut catalog = cache::shared::Scan::default();
        catalog.memo = std::mem::take(memo);
        catalog.memo.hashed = 0;
        catalog.memo.reused = 0;
        let mut budget = 2u64 * 1024 * 1024 * 1024;
        let mut bytes = 0;
        // One sample for the scan. Every move samples again.
        let usage = folder::Usage::sample();
        let mut activity = std::collections::BTreeMap::<PathBuf, i64>::new();
        for row in scan["rows"].as_array().into_iter().flatten() {
            if let (Some(cwd), Some(at)) = (row["cwd"].as_str(), row["activity"].as_i64()) {
                let last = activity.entry(cwd.into()).or_default();
                *last = at.max(*last);
            }
        }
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
            if root_check(root).is_ok_and(|dev| dev == local.dev())
                && platform.directory_key(root).as_deref().ok() == Some(key)
            {
                if let Some(target) = checkouts::linked_target(root) {
                    markers.insert(root.to_owned(), target);
                    linked.push(root);
                    continue;
                }
            }
            let report = |checked: usize, files: usize, bytes: u64| {
                progress(
                    json!({"stage":"projects","project":root.file_name().and_then(|s| s.to_str()),
                    "checked":checked,"files":files,"bytes":bytes}),
                )
            };
            report(inspected_roots.len(), selection.candidates.len(), bytes);
            let charged = catalog.read;
            catalog.ceiling = catalog.read.saturating_add(budget).min(512 * 1024 * 1024);
            let Ok((paths, partial)) = artifacts(
                platform,
                root,
                key,
                &local,
                &mut catalog,
                usage.as_ref().ok(),
                check,
            ) else {
                check()?;
                skipped = true;
                continue;
            };
            budget = budget.saturating_sub(catalog.read - charged);
            catalog.ignored = ignored_caches(root, &paths, 64 - inspected);
            skipped |= partial;
            inspected_roots.push(root);
            for (dir, label) in [
                ("node_modules/.vite/deps", "Vite"),
                ("node_modules/.cache/webpack", "Webpack"),
            ] {
                if cache::large::confined(root, &format!("{dir}/entry"), &local).is_ok() {
                    retained.push(json!({"root":root,"path":dir,"kind":"构建缓存","reason":format!("{label} 缓存没有可独立验证的完整副本，保留。")}));
                }
            }
            match &usage {
                Ok(usage) => {
                    let result = folder::collect(
                        platform,
                        data,
                        root,
                        &activity,
                        usage,
                        &mut retained,
                        check,
                        &mut |item| {
                            if files.insert(item.target.identity.key.clone()) {
                                bytes += item.target.allocated;
                                selection.candidates.push((item.row, item.target));
                                report(inspected_roots.len(), selection.candidates.len(), bytes);
                            }
                        },
                    );
                    check()?;
                    skipped |= result.is_err();
                }
                Err(_) => usage_unknown = true,
            }
            for path in paths {
                check()?;
                if selection
                    .candidates
                    .iter()
                    .any(|(_, t)| t.is_folder() && path.starts_with(t.path()))
                {
                    continue;
                }
                if inspected >= 64 {
                    limited = true;
                    break 'projects;
                }
                inspected += 1;
                let Some(relative) = path.strip_prefix(root).ok().and_then(Path::to_str) else {
                    skipped = true;
                    continue;
                };
                let cache = !relative.ends_with(".dmg");
                let target = (|| -> PResult<Target> {
                    let meta = path.symlink_metadata().map_err(|_| "无法读取文件身份")?;
                    if !meta.is_file() || meta.uid() != local.uid() {
                        return Err("非本人普通文件或存在链接".into());
                    }
                    let mut cost = meta.len();
                    if relative.ends_with(".rmeta") {
                        cost = cost.saturating_add(
                            path.with_extension("rlib")
                                .symlink_metadata()
                                .map_err(err)?
                                .len(),
                        );
                    }
                    if crate::automatic::incremental(relative).is_some() {
                        let library = cache::incremental::library(root, relative, &local, check)?;
                        cost = cost.saturating_add(library.symlink_metadata().map_err(err)?.len());
                    }
                    if crate::automatic::store_copy(relative) {
                        cost = cost.saturating_mul(2).saturating_add(24 * 1024 * 1024);
                    }
                    if crate::automatic::npm_blob(relative) {
                        // Original tarball, manifest, lock and index are read again.
                        cost = cost.saturating_mul(2).saturating_add(10 * 1024 * 1024);
                    }
                    if cost > budget {
                        limited = true;
                        return Err("超出本轮自动检查上限".into());
                    }
                    budget -= cost;
                    let t = if cache {
                        root_check(root)?;
                        cache::candidate(
                            platform,
                            root,
                            relative,
                            check,
                            Some((usage.as_ref().map_err(Clone::clone)?, &mut catalog)),
                        )?
                    } else {
                        candidate(platform, root, relative, check)?
                    };
                    if t.root_key != key || !files.insert(t.identity.key.clone()) {
                        skipped = true;
                        return Err("项目身份变化或重复文件".into());
                    }
                    Ok(t)
                })();
                let target = match target {
                    Ok(t) => t,
                    Err(reason) => {
                        check()?;
                        retained.push(json!({"root":root,"path":relative,"kind":if cache {"编译缓存"} else {"安装包"},"reason":reason}));
                        continue;
                    }
                };
                bytes += target.allocated;
                let mut item = json!({"id":id(),"root":root,"path":relative,"kind":if cache {"编译缓存"} else {"旧版发布包"},"bytes":target.allocated,
                    "selectable":true,"suggested":cache,"reason":if cache {cache::REASON} else {"包名匹配，版本低于项目声明，当前包存在且 Git 已忽略旧包。旧包可能是唯一副本。"}});
                if crate::automatic::incremental(relative).is_some() {
                    item["provenance"] = json!("cargo-incremental-object-v1");
                    item["reason"]=json!("同名编译库中有完整对象。下次重编可能提示旧对象缺失，重建后原增量目录可能失效。");
                } else if crate::automatic::store_copy(relative) {
                    item["provenance"] = json!(if relative.starts_with(".yarn/") {
                        "yarn-archive-v1"
                    } else {
                        "pnpm-store-file-v1"
                    });
                    item["reason"]=json!("已核对锁文件、安装方式和全局原件，仅移除闲置的项目副本。切回旧缓存可能需重新下载。");
                } else if relative.ends_with(".rmeta") {
                    item["provenance"] = json!("cargo-rlib-v1");
                    item["reason"]=json!("已核对 Cargo 编译记录，同名库含完整副本。只移除元数据，下次构建可能重新编译依赖。");
                } else if target.cache_guard.as_ref().is_some_and(|g| g.registry) {
                    item["provenance"] = json!("npm-registry-copy-v1");
                    item["reason"]=json!("已核对锁文件、两份 npm 索引和内容。仅移除项目缓存副本，保留全局缓存和已安装依赖。另行指定项目缓存时可能需重新下载。");
                } else if crate::automatic::npm_blob(relative) {
                    item["provenance"] = json!("npm-local-tarball-v1");
                    item["reason"]=json!("已核对本地原包、锁文件和 npm 缓存摘要。仅移除项目内的重复缓存，保留原包及已安装依赖。");
                } else if relative == crate::automatic::NPM {
                    item["provenance"] = json!("npm-lock-v3");
                    item["reason"]=json!("已核对 npm 锁文件。只移除重复的安装索引，保留依赖和项目锁文件，下次安装时重建。");
                }
                selection.candidates.push((item, target));
                report(inspected_roots.len(), selection.candidates.len(), bytes);
            }
        }
        limited |= catalog.limited;
        catalog.report(&mut retained);
        *memo = catalog.memo;
        let mut warnings = vec![];
        let tool_progress = |source:&str, count:usize, size:u64| {
            progress(json!({"stage":"projects","tool":source,"toolFiles":count,"bytes":bytes+size}));
        };
        let tool_bytes = tools::collect(
            platform, scan, usage.as_ref().ok(), selection, &mut retained, &mut warnings, check, &tool_progress,
        )?;
        bytes += tool_bytes;
        let check_file = |t: &Target| t.cache_guard.is_some() || matches!(t.manifest, Manifest::Tool { .. });
        // A silent negative result clears the whole batch. Never infer which
        // paths are idle from partial output, PID lists or an error message.
        check()?;
        let paths: Vec<_> = selection
            .candidates
            .iter()
            .filter(|(_, t)| check_file(t))
            .map(|(_, t)| t.path())
            .collect();
        let mut uncertain = HashSet::new();
        let mut inspected_paths = 0;
        for chunk in path_chunks(&paths) {
            check()?;
            if paths.len() > 128 {
                progress(json!({"stage":"projects","checkingPaths":inspected_paths,"totalPaths":paths.len(),"bytes":bytes}));
            }
            inspected_paths += chunk.len();
            if closed_chunk(chunk).is_err() {
                uncertain.extend(chunk.iter().cloned());
            }
        }
        if !uncertain.is_empty() {
            for (item, target) in std::mem::take(&mut selection.candidates) {
                check()?;
                if uncertain.contains(&target.path()) && ensure_closed(&target.path()).is_err() {
                    bytes -= target.allocated;
                    retained.push(json!({"root":target.root,"path":target.relative,"kind":item.get("tool").unwrap_or(&item["kind"]),"bytes":target.allocated,"reason":"文件正在使用或无法核实占用"}));
                } else {
                    selection.candidates.push((item, target));
                }
            }
        }
        progress(
            json!({"stage":"projects","checked":inspected_roots.len(),"files":selection.candidates.len(),"bytes":bytes}),
        );
        if ["errors", "unverified"]
            .iter()
            .any(|field| scan[*field].as_array().is_some_and(|v| !v.is_empty()))
        {
            warnings.push("部分来源或会话未核实，建议仅覆盖已确认的关联项目。");
        }
        if index_only {
            warnings.push("部分记录仅有索引或未核实目录，已跳过自动检查。可单独检查项目。");
        }
        if skipped {
            warnings.push("部分会话缺少可核实的本地 Git 主目录，或检查目录受限，已跳过。");
        }
        if usage_unknown {
            warnings.push("无法核实文件是否正在使用，构建产物和工作树全部保留。");
        }
        if limited {
            warnings.push("达到自动检查上限，未检查的项目和文件全部保留。可单独盘点项目。");
        }
        warnings.sort_unstable();
        warnings.dedup();
        check()?;
        // A preference key is stable across scan-local IDs. It never authorizes a move.
        for (row, target) in &mut selection.candidates {
            let inputs = target.cache_guard.as_ref().map(|guard| &guard.sources);
            let proof = serde_json::to_vec(&(&*target, inputs)).map_err(err)?;
            row["fingerprint"] = json!(format!("{:x}", Sha256::digest(proof)));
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
        let mut report = json!({"id":selection.inventory,"items":items,"projects":inspected_roots.len(),"bytes":bytes,
            "protected":retained.len(),"retained":retained,"inspectedRoots":inspected_roots,"linkedRoots":linked,"warnings":warnings});
        report["editorNotices"] = tools::editor_notices(scan, usage.as_ref().ok());
        super::super::resources::annotate(scan, &mut report, &markers, check)?;
        // Folder rules already explain these entries more precisely.
        let explained: HashSet<String> = report["items"]
            .as_array()
            .into_iter()
            .chain(report["retained"].as_array())
            .flatten()
            .filter_map(|r| match r["location"].as_str() {
                Some(location) => Some(location.to_owned()),
                None => Some(format!("{}/{}", r["root"].as_str()?, r["path"].as_str()?)),
            })
            .collect();
        if let Some(rows) = report["observed"].as_array_mut() {
            rows.retain(|r| {
                let path = r["location"]
                    .as_str()
                    .map(str::to_owned)
                    .or_else(|| Some(format!("{}/{}", r["root"].as_str()?, r["path"].as_str()?)));
                !path.is_some_and(|p| explained.contains(&p))
            });
        }
        Ok(report)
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

    #[cfg(test)]
    mod meter_tests {
        use super::*;
        fn tree(files: usize) -> PathBuf {
            let dir = std::env::temp_dir().canonicalize().unwrap().join(id());
            fs::create_dir_all(&dir).unwrap();
            for n in 0..files {
                fs::write(dir.join(format!("f{n}")), vec![1u8; 4096]).unwrap();
            }
            dir
        }
        fn meter(dir: &Path, remaining: usize) -> Meter<'static> {
            Meter {
                check: &|| Ok(()),
                dev: dir.symlink_metadata().unwrap().dev(),
                seen: HashSet::new(),
                remaining,
                skipped: 0,
                links: 0,
            }
        }
        #[test]
        fn a_complete_walk_is_exact_and_a_capped_walk_is_a_flagged_lower_bound() {
            let dir = tree(20);
            let mut whole = meter(&dir, 1000);
            let full = whole.size(&dir, 0);
            assert!(full >= 20 * 4096 && whole.skipped == 0);
            let mut capped = meter(&dir, 6);
            let part = capped.size(&dir, 0);
            assert!(part < full, "capped {part} vs full {full}");
            assert!(capped.skipped > 0, "a truncated walk must be flagged");
            fs::remove_dir_all(dir).unwrap();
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
        // Meter individual nested caches before their directory to avoid
        // counting their blocks twice in the rollup.
        let modules = root.join("node_modules");
        let tmp = root.join(cache::TEMP);
        if [&modules, &tmp].iter().all(|dir| {
            dir.symlink_metadata()
                .is_ok_and(|m| m.is_dir() && m.dev() == dev)
        }) {
            for child in fs::read_dir(&tmp).map_err(err)? {
                check()?;
                let path = child.map_err(err)?.path();
                if path.extension().is_some_and(|ext| ext == "tsbuildinfo") {
                    paths.push(path);
                }
                if paths.len() >= 10000 {
                    return Err("顶层条目过多，请缩小范围".into());
                }
            }
        }
        paths.sort_by_key(|p| (!p.starts_with(&tmp), p.clone()));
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
            let cache = relative.ends_with(".tsbuildinfo") && !relative.starts_with("release/");
            let kind = match relative {
                ".git" => "Git 元数据",
                "node_modules" | ".venv" | "venv" => "依赖目录",
                "dist" | "out" | "build" | "target" | ".next" => "构建目录",
                "logs" | ".cache" | ".pytest_cache" => "日志或缓存",
                _ if release => "发布包",
                _ if cache => "编译缓存",
                _ => "项目文件",
            };
            let key = id();
            let candidate = if release || cache {
                inspected += 1;
                if inspected <= 64 {
                    candidate(platform, root, relative, check)
                } else {
                    Err("超出文件核验上限".into())
                }
            } else {
                Err("只读盘点，保留原件".into())
            };
            let reason = match &candidate {
                Ok(_) if cache => cache::REASON,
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
            json!({"id":selection.inventory,"root":root,"items":items,"warnings":warnings,"bytes":total,
                // A capped or unreadable walk undercounts: `bytes` is then only a lower bound.
                "partial":meter.skipped > 0}),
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
        self.scan_recommendations_with(scan, check, &|_| {})
    }
    pub fn scan_recommendations_with(
        &mut self,
        scan: &Value,
        check: &dyn Fn() -> PResult<()>,
        progress: Progress,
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
            let mut report = inventory::recommendations(
                &mut self.memo,
                self.platform.as_ref(),
                &self.data,
                scan,
                &mut selection,
                check,
                progress,
            )?;
            check()?;
            report["verification"] = json!({"hashed":self.memo.hashed,"reused":self.memo.reused});
            self.project = selection;
            Ok(report)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (scan, fresh, progress);
            Err("自动检查仅支持 macOS".into())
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
    fn recycle_target(&self, t: &Target) -> PResult<RecycleResult> {
        if t.is_folder() {
            return self.platform.recycle_folder(
                &t.root,
                &t.path(),
                &t.identity.key,
                &t.root_key,
                &t.parent_key,
            );
        }
        self.platform
            .recycle_release(&t.root, &t.path(), &t.identity, &t.root_key, &t.parent_key)
    }
    fn restore_target(&self, t: &Target, token: &str) -> PResult<()> {
        if t.is_folder() {
            return self
                .platform
                .restore_folder(&t.root, &t.path(), &t.identity.key, token);
        }
        self.platform
            .restore_release(&t.root, &t.path(), &t.identity, token)
    }
    fn verify_artifact(&self, target: &Target) -> PResult<()> {
        #[cfg(unix)]
        {
            #[cfg(target_os = "macos")]
            if target.is_graphics() {
                return tools::gpu::verify_move(self.platform.as_ref(), target);
            }
            #[cfg(target_os = "macos")]
            if target.is_extension() {
                return tools::obsolete::verify_move(self.platform.as_ref(), target);
            }
            #[cfg(target_os = "macos")]
            if matches!(target.manifest, Manifest::Tool { .. }) {
                tools::verify(self.platform.as_ref(), target, &folder::Usage::sample()?)?;
                return inventory::ensure_closed(&target.path());
            }
            if let Some(folder) = &target.folder {
                return folder::verify(self.platform.as_ref(), &self.data, target, folder);
            }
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
                "文件内容或身份已变化"
            } else if actual.change_time != target.change_time {
                "文件属性已变化"
            } else if actual.allocated != target.allocated {
                "文件的磁盘占用已变化"
            } else if actual.manifest != target.manifest {
                "项目配置已变化"
            } else if actual.cache_guard != target.cache_guard {
                "源码或缓存目录身份已变化"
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
            return Err("请选择本次核实的文件".into());
        }
        let mut seen = HashSet::new();
        let mut targets = vec![];
        let mut items = vec![];
        let mut total = 0;
        // Preview shares a single system sample. Execution still rechecks each move.
        #[cfg(target_os = "macos")]
        let mut tool_usage = None;
        #[cfg(target_os = "macos")]
        let mut tool_paths = vec![];
        let candidates: std::collections::HashMap<_,_> = self.project.candidates.iter()
            .filter_map(|pair|pair.0["id"].as_str().map(|key|(key,pair))).collect();
        for key in ids {
            let (item, target) = *candidates.get(key.as_str()).ok_or("该文件不在可操作清单")?;
            if !seen.insert(&target.identity.key) {
                return Err("不可重复处理同一文件".into());
            }
            #[cfg(target_os = "macos")]
            if matches!(target.manifest, Manifest::Tool { .. } | Manifest::Extension { .. } | Manifest::Graphics { .. }) {
                let usage = match &tool_usage {
                    Some(sample) => sample,
                    None => tool_usage.insert(folder::Usage::sample()?),
                };
                if target.is_graphics() {
                    tools::gpu::verify(self.platform.as_ref(), target, usage)?;
                } else if target.is_extension() {
                    tools::obsolete::verify(self.platform.as_ref(),target,usage)?;
                } else {
                    tools::verify(self.platform.as_ref(), target, usage)?;
                    tool_paths.push(target.path());
                }
            } else {
                self.verify_artifact(target)?;
            }
            #[cfg(not(target_os = "macos"))]
            self.verify_artifact(target)?;
            targets.push(target.clone());
            items.push(item.clone());
            total += target.allocated;
        }
        #[cfg(target_os = "macos")]
        inventory::closed_group(&tool_paths)?;
        // Moving a top-level cache changes the root ctime guarded by DMGs.
        targets.sort_by_key(|t| !t.relative.contains('/'));
        let preview = id();
        self.project.preview = Some((preview.clone(), now(), targets));
        Ok(json!({"id":preview,"bytes":total,"items":items}))
    }

    /// A late cancellation must never revoke a different window's newer preview.
    pub fn cancel_project_preview(&mut self, preview_id: &str) {
        if self
            .project
            .preview
            .as_ref()
            .is_some_and(|p| p.0 == preview_id)
        {
            self.project.preview = None;
        }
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
        #[cfg(target_os = "macos")]
        let mut occupancy = None;
        for (index, (key, target)) in batch.iter().enumerate() {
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
            #[cfg(target_os = "macos")]
            let verified = if matches!(target.manifest,Manifest::Tool { .. }) {
                // Recheck live usage in short batches. Always verify identity, parent
                // chain and contents individually, including the native file descriptor.
                tools::verify_move(self.platform.as_ref(), &batch[index..], &mut occupancy)
            } else {
                occupancy = None;
                self.verify_artifact(target)
            };
            #[cfg(not(target_os = "macos"))]
            let verified = { let _ = index; self.verify_artifact(target) };
            let (state, receipt) = match verified {
                Err(reason) => ("skipped", target.receipt(&key, "已跳过", &reason)),
                Ok(()) => match self.recycle_target(target) {
                    Ok(result) => {
                        let mut row = target.receipt(&key, "已移入废纸篓", target.moved_note());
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
        // Nothing is left to move: report that and keep the stored receipt.
        if let Some(row) = self.settled(&t, &token, &original) {
            return Ok(row);
        }
        #[cfg(target_os = "macos")]
        if matches!(t.manifest, Manifest::Tool { .. }) {
            tools::verify_restore(&t)?;
        }
        #[cfg(target_os = "macos")]
        if t.is_extension() || t.is_graphics() {
            tools::obsolete::restore_check(self.platform.as_ref(),&t,&token)?;
        }
        if t.root.canonicalize().map_err(err)? != t.root
            || self.platform.directory_key(&t.root)? != t.root_key
            || self
                .platform
                .directory_key(t.path().parent().ok_or("恢复目录无效")?)?
                != t.parent_key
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
            .restore_target(&t, &token)
            .and_then(|()| self.return_incomplete(&t));
        let mut token = token;
        let (state, mut row) = match result {
            Ok(None) => (
                "restored",
                t.receipt(&receipt_id, "已恢复", t.restored_note()),
            ),
            Ok(Some(returned)) => {
                token = returned;
                (
                    "moved",
                    t.receipt(&receipt_id, "内容不完整", t.incomplete_note()),
                )
            }
            Err(reason) => ("unknown", t.receipt(&receipt_id, "待核实", &reason)),
        };
        row["recycleReceipt"] = original;
        self.db
            .execute(
                "UPDATE project_actions SET state=?,receipt=?,token=? WHERE id=?",
                params![state, row.to_string(), token, receipt_id],
            )
            .map_err(err)?;
        Ok(row)
    }
    /// A restored folder must hold everything it had. Otherwise it goes back to
    /// the Trash, and the new recovery token is returned.
    fn return_incomplete(&self, t: &Target) -> PResult<Option<String>> {
        #[cfg(target_os = "macos")]
        if (t.is_extension() || t.is_graphics()) && !tools::obsolete::intact(self.platform.as_ref(),t,&t.path())? {
            return Err("恢复后的目录内容不符，请检查原目录".into());
        }
        #[cfg(unix)]
        if let Some(folder) = &t.folder {
            let reason = match folder::intact(self.platform.as_ref(), t, folder) {
                Ok(true) => return Ok(None),
                Ok(false) => "内容不完整".to_owned(),
                Err(reason) => return Err(format!("已移回原路径，但未能核对内容：{reason}")),
            };
            return match self.recycle_target(t) {
                Ok(result) => Ok(Some(result.token)),
                Err(e) => Err(format!("已移回原路径，但{reason}，也未能放回废纸篓：{e}")),
            };
        }
        let _ = t;
        Ok(None)
    }
    /// The Trash can be emptied or put back outside the app, so a moved receipt
    /// is checked when read. `None` means the item is still where it was left.
    fn settled(&self, t: &Target, token: &str, receipt: &Value) -> Option<Value> {
        let location = parse::<Value>(token).ok()?["location"].as_str()?.to_owned();
        let key = &t.identity.key;
        // An unreadable location proves nothing, so the receipt stays as it is.
        if self
            .platform
            .entry_present(Path::new(&location), key)
            .ok()?
        {
            return None;
        }
        let mut row = receipt.clone();
        let (status, reason) = if self.platform.entry_present(&t.path(), key).unwrap_or(false) {
            ("已恢复", "已在应用外放回原路径，未核对里面的文件")
        } else {
            ("已不在废纸篓", t.gone_note())
        };
        row["status"] = json!(status);
        row["reason"] = json!(reason);
        row["canRestore"] = json!(false);
        Some(row)
    }
    fn project_rows(&self, preview: Option<&str>) -> PResult<Vec<Value>> {
        let mut stmt=self.db.prepare("SELECT receipt,state,target,token FROM project_actions WHERE ?1 IS NULL OR preview=?1 ORDER BY CASE WHEN ?1 IS NULL THEN -rowid ELSE rowid END").map_err(err)?;
        let rows = stmt
            .query_map([preview], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3)?,
                ))
            })
            .map_err(err)?;
        rows.map(|r| {
            let (receipt, state, target, token) = r.map_err(err)?;
            let receipt: Value = parse(&receipt)?;
            let token = token.filter(|_| state == "moved");
            Ok(token
                .and_then(|token| self.settled(&parse(&target).ok()?, &token, &receipt))
                .unwrap_or(receipt))
        })
        .collect()
    }
    pub fn project_receipts(&mut self) -> PResult<Value> {
        Ok(Value::Array(self.project_rows(None)?))
    }
}
