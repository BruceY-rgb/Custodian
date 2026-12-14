//! Whole folders: build output a tool can recreate, and idle agent worktrees.
//! Rules describe a class of data plus what must be true for losing it to be
//! harmless. Everything here is rechecked immediately before a move.
use super::*;
use std::{
    collections::{BTreeMap, HashMap},
    os::unix::fs::MetadataExt,
    process::Command,
};

const DAY: i64 = 86_400_000;
const IDLE_DAYS: i64 = 7;
const SETTLE: i64 = 10 * 60_000;
const MAX_ENTRIES: usize = 400_000;
pub(super) const BUILD: &str = "构建产物";
pub(super) const WORKTREE: &str = "闲置工作树";

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq)]
pub(super) struct Folder {
    pub(super) worktree: bool,
    /// The main repository for a worktree, otherwise the checkout itself.
    pub(super) project: PathBuf,
    /// Set when the folder belongs to a linked worktree.
    registration: Option<PathBuf>,
    head: Option<String>,
}

pub(super) struct Found {
    pub(super) target: Target,
    pub(super) row: Value,
}

/// One listing of this user's open files. Custodian never probes per folder.
pub(super) struct Usage {
    open: Vec<PathBuf>,
    servers: Vec<PathBuf>,
}

impl Usage {
    pub(super) fn sample() -> PResult<Self> {
        let output = Command::new("/usr/sbin/lsof")
            .args(["-n", "-P", "-w", "-F", "pcfnT"])
            .output()
            .map_err(err)?;
        let text = String::from_utf8_lossy(&output.stdout);
        let own = format!("p{}", std::process::id());
        // A listing that misses this very process cannot prove anything is unused.
        if !text.lines().any(|l| l == own) {
            return Err("无法核实文件是否正在使用".into());
        }
        Ok(Self::parse(&text))
    }
    fn parse(text: &str) -> Self {
        let (mut open, mut servers) = (vec![], vec![]);
        let (mut command, mut cwd, mut listening) = (String::new(), None, false);
        let mut descriptor = "";
        let mut finish = |command: &str, cwd: &mut Option<PathBuf>, listening: &mut bool| {
            let cwd = cwd.take();
            // Agents also listen locally, but they do not serve build output.
            let agent = command.starts_with("claude") || command.starts_with("codex");
            if std::mem::take(listening) && !agent {
                servers.extend(cwd);
            }
        };
        for line in text.lines() {
            let Some(tag) = line.chars().next() else { continue };
            let value = &line[tag.len_utf8()..];
            match tag {
                'p' => {
                    finish(&command, &mut cwd, &mut listening);
                    command.clear();
                }
                'c' => command = value.to_lowercase(),
                'f' => descriptor = value,
                'T' if value == "ST=LISTEN" => listening = true,
                'n' if value.starts_with('/') => {
                    if descriptor == "cwd" {
                        cwd = Some(value.into());
                    }
                    open.push(value.into());
                }
                _ => {}
            }
        }
        finish(&command, &mut cwd, &mut listening);
        Self { open, servers }
    }
    fn inside(&self, dir: &Path) -> bool {
        self.open.iter().any(|p| p.starts_with(dir))
    }
    fn serving(&self, dir: &Path) -> bool {
        self.servers.iter().any(|p| p.starts_with(dir))
    }
}

struct Tree {
    digest: String,
    logical: u64,
    occupied: u64,
    exclusive: u64,
    newest: i64,
}

/// Fingerprints names, identities, sizes and write times without reading contents.
/// `exclusive` excludes blocks shared with clones or with links outside the folder.
fn measure(
    platform: &dyn Platform,
    dir: &Path,
    own_marker: Option<&Path>,
    check: &dyn Fn() -> PResult<()>,
) -> PResult<Tree> {
    let base = dir.symlink_metadata().map_err(err)?;
    if !base.is_dir() {
        return Err("不是普通文件夹".into());
    }
    let mut hash = Sha256::new();
    let mut links: HashMap<u64, (u64, u64, u64)> = HashMap::new();
    let mut tree = Tree {
        digest: String::new(),
        logical: 0,
        occupied: 0,
        exclusive: 0,
        newest: 0,
    };
    let mut pending = vec![dir.to_owned()];
    let mut count = 0;
    while let Some(folder) = pending.pop() {
        check()?;
        let mut entries = fs::read_dir(&folder)
            .map_err(err)?
            .map(|e| e.map(|e| e.path()))
            .collect::<Result<Vec<_>, _>>()
            .map_err(err)?;
        entries.sort();
        for path in entries {
            count += 1;
            if count > MAX_ENTRIES {
                return Err("文件过多，未完成核验".into());
            }
            if count % 512 == 0 {
                check()?;
            }
            let m = path.symlink_metadata().map_err(err)?;
            if m.dev() != base.dev() || m.uid() != base.uid() {
                return Err("包含其他卷或其他用户的文件".into());
            }
            if path.file_name().is_some_and(|n| n == ".git")
                && own_marker != Some(path.as_path())
            {
                return Err("里面还有另一个 Git 仓库".into());
            }
            // Finder adds this when someone looks inside, also in the Trash.
            if path.file_name().is_some_and(|n| n == ".DS_Store") {
                continue;
            }
            hash.update(path.strip_prefix(dir).map_err(err)?.as_os_str().as_encoded_bytes());
            hash.update([0]);
            hash.update(m.ino().to_le_bytes());
            if m.is_dir() {
                pending.push(path);
                continue;
            }
            if !m.is_file() && !m.is_symlink() {
                return Err("包含特殊文件".into());
            }
            for n in [m.len() as i64, m.mtime(), m.mtime_nsec()] {
                hash.update(n.to_le_bytes());
            }
            tree.logical += m.len();
            tree.newest = tree.newest.max(m.mtime() * 1000 + m.mtime_nsec() / 1_000_000);
            let blocks = m.blocks() * 512;
            let exclusive = if m.is_file() {
                platform.exclusive_bytes(&path).unwrap_or(blocks).min(blocks)
            } else {
                blocks
            };
            if m.nlink() > 1 {
                let seen = links.entry(m.ino()).or_insert((0, m.nlink(), exclusive));
                seen.0 += 1;
                if seen.0 == 1 {
                    tree.occupied += blocks;
                }
            } else {
                tree.occupied += blocks;
                tree.exclusive += exclusive;
            }
        }
    }
    tree.exclusive += links
        .values()
        .filter(|(seen, total, _)| seen == total)
        .map(|(_, _, bytes)| bytes)
        .sum::<u64>();
    tree.digest = format!("{:x}", hash.finalize());
    Ok(tree)
}

fn git(git_dir: &Path, tree: &Path, args: &[&str]) -> PResult<(bool, Vec<u8>)> {
    let clt = Path::new("/Library/Developer/CommandLineTools/usr/bin/git");
    let output = Command::new(if clt.is_file() { clt } else { Path::new("/usr/bin/git") })
        .env_clear()
        // Never discover an ancestor when the marker is missing or incomplete.
        .env("GIT_DIR", git_dir)
        .env("GIT_WORK_TREE", tree)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("GIT_NO_LAZY_FETCH", "1")
        .args([
            "--no-optional-locks",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.hooksPath=/dev/null",
            "-C",
        ])
        .arg(tree)
        .args(args)
        .output()
        .map_err(err)?;
    if !output.stderr.is_empty() {
        return Err("Git 状态无法核实".into());
    }
    Ok((output.status.success(), output.stdout))
}

fn plain_file(path: &Path, owner: &fs::Metadata) -> bool {
    path.symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.dev() == owner.dev() && m.uid() == owner.uid())
}

fn json_file(path: &Path) -> Option<Value> {
    let m = path.symlink_metadata().ok()?;
    if !m.is_file() || m.len() > 1_048_576 {
        return None;
    }
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

/// The manifest proving which tool writes this folder, or None.
fn generator(dir: &Path, owner: &fs::Metadata) -> Option<(&'static str, PathBuf)> {
    let parent = dir.parent()?;
    match dir.file_name()?.to_str()? {
        "target" => {
            let manifest = parent.join("Cargo.toml");
            let tag = dir.join("CACHEDIR.TAG");
            let signed = plain_file(&tag, owner)
                && fs::read(&tag).ok()?.starts_with(b"Signature: 8a477f597d28d172789f06886806bc55");
            (signed && plain_file(&manifest, owner) && plain_file(&dir.join(".rustc_info.json"), owner))
                .then_some(("Cargo", manifest))
        }
        ".next" => {
            let manifest = parent.join("package.json");
            let config = json_file(&manifest)?;
            let declared = ["dependencies", "devDependencies"]
                .iter()
                .any(|k| config[*k]["next"].is_string());
            let marked = ["build-manifest.json", "dev/build-manifest.json", "BUILD_ID", "trace", "dev/trace"]
                .iter()
                .any(|name| plain_file(&dir.join(name), owner));
            (declared && marked && plain_file(&manifest, owner)).then_some(("Next.js", manifest))
        }
        _ => None,
    }
}

fn packaged(target: &Path) -> bool {
    let filled = |p: PathBuf| fs::read_dir(p).is_ok_and(|mut d| d.next().is_some());
    let profiles = |p: &Path| ["debug", "release"].iter().any(|n| filled(p.join(n).join("bundle")));
    profiles(target)
        || filled(target.join("package"))
        || fs::read_dir(target).is_ok_and(|d| d.flatten().any(|e| profiles(&e.path())))
}

/// Shallow search. Dependencies, hidden folders and nested repositories are skipped.
pub(super) fn builds(root: &Path, check: &dyn Fn() -> PResult<()>) -> PResult<Vec<PathBuf>> {
    let owner = root.symlink_metadata().map_err(err)?;
    let mut found = vec![];
    let mut pending = vec![(root.to_owned(), 0)];
    let mut visited = 0;
    while let Some((dir, depth)) = pending.pop() {
        check()?;
        visited += 1;
        if visited > 4000 {
            break;
        }
        let Ok(entries) = fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else { continue };
            if !path.symlink_metadata().is_ok_and(|m| {
                m.is_dir() && m.dev() == owner.dev() && m.uid() == owner.uid()
            }) {
                continue;
            }
            if generator(&path, &owner).is_some() {
                found.push(path);
            } else if depth < 3
                && !name.starts_with('.')
                && name != "node_modules"
                && path.join(".git").symlink_metadata().is_err()
            {
                pending.push((path, depth + 1));
            }
        }
    }
    found.sort();
    Ok(found)
}

pub(super) fn build(
    platform: &dyn Platform,
    root: &Path,
    relative: &str,
    registration: Option<&Path>,
    project: &Path,
    usage: &Usage,
    check: &dyn Fn() -> PResult<()>,
) -> PResult<Found> {
    inventory::root_check(root)?;
    let dir = root.join(relative);
    let owner = root.symlink_metadata().map_err(err)?;
    let parent = dir.parent().ok_or("缺少项目目录")?;
    if dir.canonicalize().map_err(err)? != dir || !dir.starts_with(root) || dir == root {
        return Err("文件夹路径存在链接".into());
    }
    let (tool, manifest_path) = generator(&dir, &owner).ok_or("无法确认由哪个工具生成")?;
    let git_dir = match registration {
        Some(r) => {
            linked(root, r)?;
            r.to_owned()
        }
        None => {
            check_directory(&root.join(".git"))?;
            root.join(".git")
        }
    };
    let (ignored, _) = git(&git_dir, root, &["check-ignore", "-q", "--", relative])?;
    let (listed, tracked) = git(&git_dir, root, &["ls-files", "-z", "--", relative])?;
    if !ignored || !listed || !tracked.is_empty() {
        return Err("没有被 Git 忽略，可能包含需要保留的文件".into());
    }
    if usage.inside(&dir) {
        return Err("有程序正在使用".into());
    }
    if tool == "Next.js" && usage.serving(parent) {
        return Err("项目里有服务正在运行，可能需要它".into());
    }
    let tree = measure(platform, &dir, None, check)?;
    let idle = now() - tree.newest;
    if idle < SETTLE {
        return Err("刚刚更新过，可能正在构建".into());
    }
    let shipped = tool == "Cargo" && packaged(&dir);
    let days = idle / DAY;
    let reason = format!(
        "由 {tool} 生成，{}更新。{}",
        ago(days),
        if shipped {
            "里面有打包好的应用，请确认不再需要。"
        } else {
            "下次构建会重新生成，首次会慢一些。"
        }
    );
    let target = Target {
        root: root.into(),
        root_key: platform.directory_key(root)?,
        parent_key: platform.directory_key(parent)?,
        relative: relative.into(),
        identity: FileIdentity {
            key: platform.directory_key(&dir)?,
            sha256: tree.digest,
            bytes: tree.logical,
        },
        manifest: identify(platform, &manifest_path)?,
        allocated: tree.exclusive,
        change_time: (0, 0),
        guard: None,
        cache_guard: None,
        folder: Some(Folder {
            worktree: false,
            project: project.into(),
            registration: registration.map(Into::into),
            head: None,
        }),
    };
    let row = json!({"id":id(),"root":root,"path":relative,"project":project,"kind":BUILD,
        "bytes":tree.exclusive,"occupied":tree.occupied,"idleDays":days,"selectable":true,
        "suggested":days >= IDLE_DAYS && !shipped,"reason":reason});
    Ok(Found { target, row })
}

fn ago(days: i64) -> String {
    if days < 1 {
        "今天".into()
    } else {
        format!("{days} 天前")
    }
}

/// Both halves of a linked worktree must name each other.
fn linked(location: &Path, registration: &Path) -> PResult<()> {
    let back = fs::read_to_string(registration.join("gitdir")).map_err(err)?;
    if checkouts::linked_target(location).as_deref() != Some(registration)
        || Path::new(back.trim_end()) != location.join(".git")
        || location.canonicalize().map_err(err)? != location
    {
        return Err("工作树登记与目录不一致".into());
    }
    Ok(())
}

/// File times alone mislead: `git status` rewrites the index and `git gc` rewrites
/// every reflog. Read when the last checkout or commit was actually recorded.
fn last_git_action(registration: &Path) -> i64 {
    let recorded = fs::read_to_string(registration.join("logs/HEAD"))
        .ok()
        .and_then(|log| {
            let who = log.lines().last()?.split('\t').next()?.to_owned();
            who.rsplit(' ').nth(1)?.parse::<i64>().ok()
        })
        .unwrap_or(0);
    let head = registration
        .join("HEAD")
        .symlink_metadata()
        .map_or(0, |m| m.mtime());
    recorded.max(head) * 1000
}

/// Only folders that Claude Code or Codex creates for themselves.
pub(super) fn agent_worktree(path: &Path) -> bool {
    path.ancestors().skip(1).take(2).any(|p| {
        p.file_name().is_some_and(|n| n == "worktrees")
            && p.parent()
                .and_then(Path::file_name)
                .is_some_and(|n| n == ".claude" || n == ".codex")
    })
}

/// Ignored files are invisible to `git status`, so they need their own proof.
fn disposable(location: &Path, main: &Path, relative: &str) -> bool {
    let path = location.join(relative);
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    if matches!(
        name,
        "node_modules" | ".next" | "target" | ".turbo" | "__pycache__" | ".pytest_cache"
            | ".mypy_cache" | ".ruff_cache" | "next-env.d.ts" | ".DS_Store"
    ) || name.ends_with(".tsbuildinfo")
    {
        return true;
    }
    if name == "dist" {
        return path
            .parent()
            .and_then(|p| json_file(&p.join("package.json")))
            .is_some_and(|c| c["scripts"]["build"].is_string());
    }
    duplicated(location, main, relative)
}

/// A copied setting such as .env loses nothing while the original is identical.
fn duplicated(location: &Path, main: &Path, relative: &str) -> bool {
    let path = location.join(relative);
    let same = || -> Option<bool> {
        let original = main.join(relative);
        for p in [&path, &original] {
            let m = p.symlink_metadata().ok()?;
            if !m.is_file() || m.len() > 1_048_576 {
                return None;
            }
        }
        Some(fs::read(&path).ok()? == fs::read(original).ok()?)
    };
    same() == Some(true)
}

pub(super) fn worktree(
    platform: &dyn Platform,
    main: &Path,
    location: &Path,
    registration: &Path,
    activity: i64,
    usage: &Usage,
    check: &dyn Fn() -> PResult<()>,
) -> PResult<Found> {
    inventory::root_check(main)?;
    inventory::root_check(location)?;
    if !agent_worktree(location) || registration.parent() != Some(&main.join(".git/worktrees")) {
        return Err("不是 Agent 创建的工作树".into());
    }
    let owner = main.symlink_metadata().map_err(err)?;
    let own = location.symlink_metadata().map_err(err)?;
    if own.dev() != owner.dev() || own.uid() != owner.uid() {
        return Err("工作树不在同一磁盘或属于其他用户".into());
    }
    linked(location, registration)?;
    let mut states = json!({});
    checkouts::annotate(main, &mut states);
    let current = states["checkouts"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|r| r["registration"].as_str().map(Path::new) == Some(registration))
        .ok_or("工作树登记无法核实")?;
    if current["states"].as_array().is_none_or(|s| !s.is_empty()) {
        return Err("工作树已锁定，或有未完成的 Git 操作".into());
    }
    if usage.inside(location) {
        return Err("有程序正在这个工作树里运行".into());
    }
    let recent = last_git_action(registration).max(activity);
    let fresh = |at: i64| (now() - at) / DAY < IDLE_DAYS;
    if fresh(recent) {
        return Err(format!("{}用过，未满 7 天", ago((now() - recent) / DAY)));
    }
    if location.join(".gitmodules").symlink_metadata().is_ok() {
        return Err("包含子模块，无法完整核实".into());
    }
    // Repository filters run programs. Never trigger them from a scan.
    let (_, filters) = git(registration, location, &["config", "--get-regexp", "^filter\\."])?;
    if !filters.is_empty() {
        return Err("仓库配置了内容过滤程序，未检查改动".into());
    }
    let (ok, status) = git(
        registration,
        location,
        &["status", "--porcelain=v1", "-z", "--untracked-files=all", "--ignored=matching"],
    )?;
    if !ok {
        return Err("Git 状态无法核实".into());
    }
    check()?;
    for entry in status.split(|b| *b == 0).filter(|e| !e.is_empty()) {
        let text = std::str::from_utf8(entry).map_err(err)?;
        let Some((mark, relative)) = text.split_at_checked(3) else {
            return Err("Git 状态无法核实".into());
        };
        let relative = relative.trim_end_matches('/');
        let harmless = match mark {
            "!! " => disposable(location, main, relative),
            "?? " => duplicated(location, main, relative),
            _ => return Err("有未提交的改动".into()),
        };
        if !harmless {
            return Err(format!("有未纳入 Git 的本地文件：{relative}"));
        }
    }
    let (ok, count) = git(registration, location, &["rev-list", "--count", "HEAD", "--not", "--remotes"])?;
    if !ok || count.trim_ascii() != b"0" {
        return Err("有尚未推送的提交".into());
    }
    let (ok, head) = git(registration, location, &["rev-parse", "HEAD"])?;
    if !ok {
        return Err("Git 状态无法核实".into());
    }
    let marker = location.join(".git");
    let tree = measure(platform, location, Some(&marker), check)?;
    if fresh(tree.newest) {
        return Err(format!("{}有文件更新，未满 7 天", ago((now() - tree.newest) / DAY)));
    }
    let days = (now() - recent.max(tree.newest)) / DAY;
    let parent = location.parent().ok_or("缺少工作树目录")?;
    let name = location.file_name().and_then(|n| n.to_str()).ok_or("工作树名称无法读取")?;
    let parent_key = platform.directory_key(parent)?;
    let target = Target {
        root: parent.into(),
        root_key: parent_key.clone(),
        parent_key,
        relative: name.into(),
        identity: FileIdentity {
            key: platform.directory_key(location)?,
            sha256: tree.digest,
            bytes: tree.logical,
        },
        manifest: identify(platform, &marker)?,
        allocated: tree.exclusive,
        change_time: (0, 0),
        guard: None,
        cache_guard: None,
        folder: Some(Folder {
            worktree: true,
            project: main.into(),
            registration: Some(registration.into()),
            head: Some(String::from_utf8_lossy(head.trim_ascii()).into_owned()),
        }),
    };
    let row = json!({"id":id(),"root":parent,"path":name,"project":main,"kind":WORKTREE,
        "branch":current["branch"],"bytes":tree.exclusive,"occupied":tree.occupied,
        "idleDays":days,"selectable":true,"suggested":false,
        "reason":format!("{}用过，没有改动，提交都已推送。分支会保留。", ago(days))});
    Ok(Found { target, row })
}

pub(super) fn verify(platform: &dyn Platform, target: &Target, folder: &Folder) -> PResult<()> {
    let usage = Usage::sample()?;
    let go = || Ok(());
    let actual = if folder.worktree {
        let registration = folder.registration.as_deref().ok_or("缺少工作树登记")?;
        worktree(platform, &folder.project, &target.path(), registration, 0, &usage, &go)?
    } else {
        build(
            platform,
            &target.root,
            &target.relative,
            folder.registration.as_deref(),
            &folder.project,
            &usage,
            &go,
        )?
    }
    .target;
    // Exclusive size may grow while clones disappear, so it is not evidence.
    if actual.identity != target.identity {
        return Err("文件夹内容已变化，请重新扫描".into());
    }
    if actual.root_key != target.root_key
        || actual.parent_key != target.parent_key
        || actual.manifest != target.manifest
        || actual.folder != target.folder
    {
        return Err("项目配置或目录身份已变化，请重新扫描".into());
    }
    Ok(())
}

/// Emptying the Trash can stop halfway and leave a shell with the same identity.
pub(super) fn intact(platform: &dyn Platform, target: &Target, folder: &Folder) -> PResult<bool> {
    let path = target.path();
    let marker = folder.worktree.then(|| path.join(".git"));
    let tree = measure(platform, &path, marker.as_deref(), &|| Ok(()))?;
    Ok(tree.digest == target.identity.sha256)
}

/// Adds folder candidates for one verified main repository.
#[allow(clippy::too_many_arguments)]
pub(super) fn collect(
    platform: &dyn Platform,
    main: &Path,
    activity: &BTreeMap<PathBuf, i64>,
    usage: &Usage,
    kept: &mut Vec<Value>,
    check: &dyn Fn() -> PResult<()>,
    found: &mut dyn FnMut(Found),
) -> PResult<()> {
    let mut checkouts = vec![(main.to_owned(), None)];
    let mut report = json!({});
    checkouts::annotate(main, &mut report);
    if report["checkoutIssue"].is_null() {
        for row in report["checkouts"].as_array().into_iter().flatten().skip(1) {
            check()?;
            let (Some(location), Some(registration)) = (
                row["path"].as_str().map(PathBuf::from),
                row["registration"].as_str().map(PathBuf::from),
            ) else {
                continue;
            };
            if !agent_worktree(&location) || linked(&location, &registration).is_err() {
                continue;
            }
            let last = activity
                .iter()
                .filter(|(cwd, _)| cwd.starts_with(&location))
                .map(|(_, at)| *at)
                .max()
                .unwrap_or(0);
            match worktree(platform, main, &location, &registration, last, usage, check) {
                Ok(item) => found(item),
                Err(reason) => {
                    check()?;
                    kept.push(json!({"root":main,"location":location,"kind":"项目副本",
                        "branch":row["branch"],"reason":format!("{reason}，保留")}));
                    checkouts.push((location, Some(registration)));
                }
            }
        }
    }
    for (root, registration) in checkouts {
        for dir in builds(&root, check)? {
            let Some(relative) = dir.strip_prefix(&root).ok().and_then(Path::to_str) else {
                continue;
            };
            match build(platform, &root, relative, registration.as_deref(), main, usage, check) {
                Ok(item) if item.target.allocated > 0 => found(item),
                Ok(_) => {}
                Err(reason) => {
                    check()?;
                    kept.push(json!({"root":root,"path":relative,"kind":BUILD,
                        "reason":format!("{reason}，保留")}));
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usage_separates_open_files_servers_and_agents() {
        let u = Usage::parse(
            "p1\ncnode\nfcwd\nn/work/app\nf12\nTST=LISTEN\nn127.0.0.1:3000\n\
             p2\ncclaude\nfcwd\nn/work/other\nf9\nTST=LISTEN\nn127.0.0.1:4000\n\
             p3\ncargo\nfcwd\nn/work\nf5\nn/work/lib/target/debug/.cargo-lock\n",
        );
        assert!(u.serving(Path::new("/work/app")));
        assert!(!u.serving(Path::new("/work/other")));
        assert!(u.inside(Path::new("/work/lib/target")));
        assert!(!u.inside(Path::new("/work/lib/tar")));
    }

    #[test]
    fn only_agent_owned_worktree_locations_qualify() {
        for (path, expected) in [
            ("/u/me/app/.claude/worktrees/fix", true),
            ("/u/me/.codex/worktrees/2d98/app", true),
            ("/u/me/worktrees/app", false),
            ("/u/me/.claude/worktrees", false),
            ("/u/me/.codex/worktrees/a/b/c", false),
        ] {
            assert_eq!(agent_worktree(Path::new(path)), expected, "{path}");
        }
    }
}
