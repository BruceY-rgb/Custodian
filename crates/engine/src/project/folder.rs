//! Inventory build and dependency folders. Only reproduced builds and opted-in idle worktrees can move.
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
pub(super) const DEPENDENCIES: &str = "依赖目录";

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq)]
pub(super) struct Folder {
    pub(super) worktree: bool,
    /// The main repository for a worktree, otherwise the checkout itself.
    pub(super) project: PathBuf,
    /// Set when the folder belongs to a linked worktree.
    registration: Option<PathBuf>,
    head: Option<String>,
    /// A package-manager `node_modules` folder (older receipts lack the field).
    #[serde(default)]
    dependency: bool,
    /// Receipt and raw output hashes. Older restore receipts use the existing tree check.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    proof: Option<(String, String)>,
}

pub(super) struct Found {
    pub(super) target: Target,
    pub(super) row: Value,
}

/// One listing of this user's open files. Custodian never probes per folder.
pub(super) struct Usage {
    reliable: bool,
    #[cfg(target_os = "macos")]
    pub(super) applications: HashSet<&'static str>,
    open: Vec<PathBuf>,
    servers: Vec<PathBuf>,
    /// Build tools can be starting up before they open the output directory.
    tooling: Vec<PathBuf>,
    /// A tool started elsewhere can name this project in its arguments.
    commands: Vec<String>,
}

const TOOLING: [&str; 17] = [
    "node", "npm", "npx", "pnpm", "yarn", "bun", "deno", "tsx", "vite", "next", "esbuild",
    "nodemon", "jest", "vitest", "cargo", "rustc", "rust-analyzer",
];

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
        let mut usage = Self::parse(&text);
        let ps = Command::new("/bin/ps").args(["-axo", "command="]).output().map_err(err)?;
        usage.reliable = output.status.success() && output.stderr.is_empty()
            && ps.status.success() && ps.stderr.is_empty();
        usage.commands = String::from_utf8_lossy(&ps.stdout).lines().map(str::to_owned).collect();
        Ok(usage)
    }
    fn parse(text: &str) -> Self {
        let (mut open, mut servers, mut tooling) = (vec![], vec![], vec![]);
        let (mut command, mut cwd, mut listening) = (String::new(), None, false);
        let mut descriptor = "";
        let mut finish = |command: &str, cwd: &mut Option<PathBuf>, listening: &mut bool| {
            let cwd = cwd.take();
            if TOOLING.iter().any(|t| command == *t || command.starts_with(&format!("{t} "))) {
                tooling.extend(cwd.clone());
            }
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
        open.sort_unstable();
        open.dedup();
        Self { reliable:false, open, servers, tooling, commands: vec![],
            #[cfg(target_os = "macos")]
            applications: std::env::home_dir().map(|home| tools::activity::applications(text,&home)).unwrap_or_default(),
        }
    }
    #[cfg(test)]
    fn with_commands(mut self, text: &str) -> Self {
        self.commands = text.lines().map(str::to_owned).collect();
        self
    }
    #[cfg(target_os = "macos")]
    pub(super) fn reliable(&self) -> bool {
        self.reliable
    }
    pub(super) fn inside(&self, dir: &Path) -> bool {
        self.open.get(self.open.partition_point(|p| p.as_path() < dir)).is_some_and(|p| p.starts_with(dir))
    }
    pub(super) fn tooling_in(&self, dir: &Path) -> bool {
        let named = format!("{}/", dir.display());
        self.tooling.iter().any(|p| p.starts_with(dir))
            || self.commands.iter().any(|line| {
                let program = line.split_whitespace().next().and_then(|p| p.rsplit('/').next());
                program.is_some_and(|p| TOOLING.contains(&p) || p.starts_with("node")) && line.contains(&named)
            })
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
    /// Newest change time of any entry. Unlike mtime it cannot be set back from user space.
    changed: i64,
    /// Same, ignoring top-level dot entries (caches), to spot edits made after an install.
    pkg_changed: i64,
}

/// Extra conditions that let `measure` stop at the first entry that already rules a folder out.
struct Rules<'a> {
    /// Symlinks must resolve inside this folder.
    confine: &'a Path,
    /// A package file changed after this instant was edited after the install.
    edited_after: i64,
    /// Any entry changed after this instant means the folder was used too recently.
    idle_after: i64,
    at: i64,
}

/// Fingerprints names, identities, sizes and write times without reading contents.
/// `exclusive` excludes blocks shared with clones or with links outside the folder.
fn measure(
    platform: &dyn Platform,
    dir: &Path,
    own_marker: Option<&Path>,
    rules: Option<&Rules>,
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
        changed: 0,
        pkg_changed: 0,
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
            if own_marker.is_some() && m.is_file() {
                require_plain_data(&path)?;
            }
            // Finder adds this when someone looks inside, also in the Trash.
            if path.file_name().is_some_and(|n| n == ".DS_Store") {
                continue;
            }
            #[cfg(target_os = "macos")]
            {
                // SF_DATALESS: an iCloud placeholder whose content is not on this Mac.
                use std::os::macos::fs::MetadataExt as _;
                if m.st_flags() & 0x4000_0000 != 0 {
                    return Err("含尚未下载的 iCloud 文件".into());
                }
            }
            let changed = m.ctime() * 1000 + m.ctime_nsec() / 1_000_000;
            tree.changed = tree.changed.max(changed);
            let relative = path.strip_prefix(dir).map_err(err)?;
            let package_file = !relative.to_str().is_some_and(|r| r.starts_with('.'));
            if package_file {
                tree.pkg_changed = tree.pkg_changed.max(changed);
            }
            if let Some(rules) = rules {
                if changed > rules.idle_after {
                    return Err(format!("{}用过或更新，未满 7 天", ago((rules.at - changed) / DAY)));
                }
                if package_file && changed > rules.edited_after {
                    return Err("安装之后有文件被改动，可能手改过".into());
                }
            }
            hash.update(relative.as_os_str().as_encoded_bytes());
            hash.update([0]);
            hash.update(m.ino().to_le_bytes());
            if m.is_dir() {
                pending.push(path);
                continue;
            }
            if !m.is_file() && !m.is_symlink() {
                return Err("包含特殊文件".into());
            }
            if let (Some(Rules { confine: root, .. }), true) = (rules, m.is_symlink()) {
                // A link that leaves the project (npm link) cannot be recreated by a reinstall.
                if !fs::read_link(&path).ok().is_some_and(|t| lexical(&path, &t).starts_with(*root)) {
                    return Err("含指向项目外的链接（如 npm link）".into());
                }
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

/// Where a link points, resolved against its own folder without touching the disk.
fn lexical(link: &Path, target: &Path) -> PathBuf {
    let joined = if target.is_absolute() {
        target.to_owned()
    } else {
        link.parent().unwrap_or(Path::new("/")).join(target)
    };
    let mut out = PathBuf::new();
    for part in joined.components() {
        match part {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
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
            (signed && plain_file(&manifest, owner) && (plain_file(&dir.join(".rustc_info.json"), owner)
                || dir.join("debug/.fingerprint").symlink_metadata().is_ok_and(|m| m.is_dir())))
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
    data: &Path,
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
    let tree = measure(platform, &dir, None, None, check)?;
    let idle = now() - tree.newest;
    if idle < SETTLE {
        return Err("刚刚更新过，可能正在构建".into());
    }
    let shipped = tool == "Cargo" && packaged(&dir);
    #[cfg(target_os = "macos")]
    let proof = if tool == "Cargo" && !shipped && relative == "target" && root == project
        && registration.is_none() && !usage.tooling_in(root) && tree.logical <= 128 * 1024 * 1024 {
        let result = provenance::verify(platform, data, root, check);
        check()?;
        result.ok()
    } else { None };
    #[cfg(not(target_os = "macos"))]
    let proof: Option<(String,String)> = None;
    let eligible = proof.is_some();
    let days = idle / DAY;
    let reason = if eligible {
        "已核对两次离线 Cargo 检查的输入和全部产物。清理后需重新编译。".to_string()
    } else { format!(
        "识别到 {tool} 构建目录，{}更新。{}",
        ago(days),
        if shipped {
            "里面有打包好的应用，保留。"
        } else {
            "无法证明全部内容都能重建，保留整个目录。"
        }
    ) };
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
        manifest: Manifest::Project(identify(platform, &manifest_path)?),
        allocated: tree.exclusive,
        change_time: (0, 0),
        guard: None,
        cache_guard: None,
        folder: Some(Folder {
            worktree: false,
            project: project.into(),
            registration: registration.map(Into::into),
            head: None,
            dependency: false,
            proof,
        }),
    };
    let mut row = json!({"id":id(),"root":root,"path":relative,"project":project,"kind":BUILD,
        "bytes":tree.exclusive,"occupied":tree.occupied,"idleDays":days,"selectable":eligible,
        "suggested":eligible,"reason":reason});
    if eligible {
        row["provenance"] = json!(crate::build_record::METHOD);
    }
    Ok(Found { target, row })
}

/// Lockfiles whose installs Custodian can recreate, with the command to say so.
const LOCKFILES: [(&str, &str, &str); 3] = [
    ("package-lock.json", "npm", "npm ci"),
    ("npm-shrinkwrap.json", "npm", "npm ci"),
    ("pnpm-lock.yaml", "pnpm", "pnpm install --frozen-lockfile"),
];
const PUBLIC_REGISTRIES: [&str; 3] = [
    "https://registry.npmjs.org/",
    "https://registry.npmmirror.com/",
    "https://registry.yarnpkg.com/",
];
/// Cache and tool folders a package manager or bundler legitimately keeps inside node_modules.
const MODULE_DOT_ENTRIES: [&str; 10] = [
    ".bin", ".cache", ".package-lock.json", ".prisma", ".vite", ".vite-temp", ".vitest", ".astro", ".tmp", ".DS_Store",
];

fn mtime_ms(path: &Path) -> i64 {
    path.symlink_metadata()
        .map_or(0, |m| m.mtime() * 1000 + m.mtime_nsec() / 1_000_000)
}

/// `node_modules` folders of a checkout: shallow, skipping hidden folders, dependencies
/// and nested repositories.
pub(super) fn dependency_dirs(root: &Path, check: &dyn Fn() -> PResult<()>) -> PResult<Vec<PathBuf>> {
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
            if name == "node_modules" {
                found.push(path);
            } else if depth < 3 && !name.starts_with('.') && path.join(".git").symlink_metadata().is_err() {
                pending.push((path, depth + 1));
            }
        }
    }
    found.sort();
    Ok(found)
}

/// Every top-level entry must be something npm put there. Hand-placed files (notes, data,
/// a patched copy) cannot be recreated by a reinstall. Returns npm's record of the install.
fn installed_by(dir: &Path, owner: &fs::Metadata) -> PResult<Value> {
    const FOREIGN: &str = "含非包管理器安装的文件";
    let record = dir.join(".package-lock.json");
    let listed: Value = read_json(&record, owner, 16).ok_or("没有包管理器的安装记录")?;
    let top: std::collections::HashSet<&str> = listed["packages"]
        .as_object()
        .ok_or("没有包管理器的安装记录")?
        .keys()
        .filter_map(|k| k.strip_prefix("node_modules/"))
        .filter(|rest| !rest.contains("node_modules/"))
        .collect();
    for entry in fs::read_dir(dir).map_err(err)? {
        let path = entry.map_err(err)?.path();
        let name = path.file_name().and_then(|n| n.to_str()).ok_or(FOREIGN)?;
        if name.starts_with('.') {
            if !MODULE_DOT_ENTRIES.contains(&name) {
                return Err(FOREIGN.into());
            }
        } else if name.starts_with('@') {
            for child in fs::read_dir(&path).map_err(err)? {
                let full = format!("{name}/{}", child.map_err(err)?.file_name().to_string_lossy());
                if !top.contains(full.as_str()) {
                    return Err(FOREIGN.into());
                }
            }
        } else if !top.contains(name) {
            return Err(FOREIGN.into());
        }
    }
    Ok(listed)
}

fn read_json(path: &Path, owner: &fs::Metadata, max_mib: u64) -> Option<Value> {
    let m = path.symlink_metadata().ok()?;
    if !m.is_file() || m.len() > max_mib * 1_048_576 || m.uid() != owner.uid() {
        return None;
    }
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

/// What is installed must be what `npm ci` would install: same versions and integrity as the
/// committed lockfile, from the public registry, for the dependencies package.json declares.
fn matches_lockfile(installed: &Value, lock: &Value, manifest: &Value) -> PResult<()> {
    let wanted = lock["packages"].as_object().ok_or("无法读取锁文件")?;
    for (key, entry) in installed["packages"].as_object().into_iter().flatten() {
        if entry["link"] == true {
            continue;
        }
        let locked = wanted.get(key).ok_or("安装内容与锁文件不一致（有未写入锁文件的包）")?;
        if locked["version"] != entry["version"] || locked["integrity"] != entry["integrity"] {
            return Err("安装内容与锁文件不一致（版本不同）".into());
        }
        if let Some(from) = entry["resolved"].as_str() {
            // Public registries and mirrors serve the same tarballs, and `npm ci` checks their
            // integrity. Git, file: and private hosts may not be reachable again.
            if !PUBLIC_REGISTRIES.iter().any(|host| from.starts_with(host)) {
                return Err("含非公共 npm 源的依赖（git、本地或私有源），重装可能失败".into());
            }
        }
    }
    for field in ["dependencies", "devDependencies", "optionalDependencies", "peerDependencies"] {
        let empty = json!({});
        let (a, b) = (&wanted[""][field], &manifest[field]);
        if a.as_object().or(empty.as_object()) != b.as_object().or(empty.as_object()) {
            return Err("package.json 与锁文件不同步".into());
        }
    }
    if manifest["packageManager"].as_str().is_some_and(|m| !m.starts_with("npm")) {
        return Err("项目声明了其他包管理器".into());
    }
    Ok(())
}

/// A package-manager install that a lockfile committed to Git can recreate.
#[allow(clippy::too_many_arguments)]
pub(super) fn dependency(
    platform: &dyn Platform,
    root: &Path,
    relative: &str,
    registration: Option<&Path>,
    project: &Path,
    usage: &Usage,
    activity: i64,
    at: i64,
    check: &dyn Fn() -> PResult<()>,
) -> PResult<Found> {
    inventory::root_check(root)?;
    let dir = root.join(relative);
    let owner = root.symlink_metadata().map_err(err)?;
    let parent = dir.parent().ok_or("缺少项目目录")?;
    if dir.canonicalize().map_err(err)? != dir
        || !dir.starts_with(root)
        || dir.file_name().is_none_or(|n| n != "node_modules")
    {
        return Err("文件夹路径存在链接".into());
    }
    let own = dir.symlink_metadata().map_err(err)?;
    if !own.is_dir() || own.dev() != owner.dev() || own.uid() != owner.uid() {
        return Err("不是同一磁盘上的普通文件夹".into());
    }
    let manifest_path = parent.join("package.json");
    if !plain_file(&manifest_path, &owner) {
        return Err("缺少 package.json".into());
    }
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
    // The nearest lockfile, in this folder or an ancestor inside the checkout (workspaces).
    let (lock, manager, command) = parent
        .ancestors()
        .take_while(|p| p.starts_with(root))
        .find_map(|p| {
            LOCKFILES
                .iter()
                .find(|(name, _, _)| plain_file(&p.join(name), &owner))
                .map(|(name, manager, command)| (p.join(name), *manager, *command))
        })
        .ok_or("缺少已提交的锁文件，重装可能得到不同版本（仅支持 npm、pnpm）")?;
    let lock_relative = lock.strip_prefix(root).map_err(err)?.to_str().ok_or("路径无法读取")?;
    let (ok, tracked_lock) = git(&git_dir, root, &["ls-files", "-z", "--", lock_relative])?;
    if !ok || tracked_lock.is_empty() {
        return Err("锁文件未提交到 Git，重装可能得到不同版本".into());
    }
    let (ignored, _) = git(&git_dir, root, &["check-ignore", "-q", "--", relative])?;
    let (listed, tracked) = git(&git_dir, root, &["ls-files", "-z", "--", relative])?;
    if !ignored || !listed || !tracked.is_empty() {
        return Err("没有被 Git 忽略，可能包含需要保留的文件".into());
    }
    if manager != "npm" || lock.parent() != Some(parent) {
        return Err("锁文件一致性尚未核验，暂只推荐与锁文件同目录的 npm 安装".into());
    }
    let installed = installed_by(&dir, &owner)?;
    let wanted = read_json(&lock, &owner, 32).ok_or("无法读取锁文件")?;
    let manifest = read_json(&manifest_path, &owner, 1).ok_or("无法读取 package.json")?;
    matches_lockfile(&installed, &wanted, &manifest)?;
    if usage.inside(&dir) {
        return Err("有程序正在使用".into());
    }
    if usage.serving(root) || usage.tooling_in(root) {
        return Err("项目里有开发服务或 Node 工具正在运行，可能需要它".into());
    }
    let record = dir.join(".package-lock.json");
    let recorded = record.symlink_metadata().map_or(0, |m| m.ctime() * 1000 + m.ctime_nsec() / 1_000_000);
    let rules = Rules {
        confine: root,
        // npm writes its record last. A package file changed after that was edited by hand.
        edited_after: recorded + 1000,
        idle_after: at - IDLE_DAYS * DAY,
        at,
    };
    let tree = measure(platform, &dir, None, Some(&rules), check)?;
    // Extracted package files keep old dates, so change times and the lockfile count too.
    let touched = [tree.newest, tree.changed, mtime_ms(&dir), mtime_ms(&lock), activity]
        .into_iter()
        .max()
        .unwrap_or(0);
    let days = (at - touched) / DAY;
    if days < IDLE_DAYS {
        return Err(format!("{}用过或更新，未满 7 天", ago(days)));
    }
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
        manifest: Manifest::Project(identify(platform, &manifest_path)?),
        allocated: tree.exclusive,
        change_time: (0, 0),
        guard: None,
        cache_guard: None,
        folder: Some(Folder {
            worktree: false,
            project: project.into(),
            registration: registration.map(Into::into),
            head: None,
            dependency: true,
            proof: None,
        }),
    };
    let row = json!({"id":id(),"root":root,"path":relative,"project":project,"kind":DEPENDENCIES,
        "bytes":tree.exclusive,"occupied":tree.occupied,"idleDays":days,"selectable":false,"suggested":false,
        "reason":format!("由 {manager} 安装，锁文件已提交，{}更新。需要联网重新安装：{command}。锁文件无法证明没有本地改动，保留。", ago(days))});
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

/// A copied setting such as .env loses nothing while the original is identical.
fn duplicated(location: &Path, main: &Path, relative: &str) -> bool {
    let path = location.join(relative);
    let same = || -> Option<bool> {
        let original = main.join(relative);
        for p in [&path, &original] {
            let m = p.symlink_metadata().ok()?;
            if !m.is_file() || m.nlink() != 1 || m.len() > 1_048_576
                || p.canonicalize().ok()?.as_path() != p.as_path()
            {
                return None;
            }
        }
        let a = path.metadata().ok()?;
        let b = original.metadata().ok()?;
        if a.dev() != b.dev() || a.ino() == b.ino() {
            return None;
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
    // Status hides assume-unchanged and skip-worktree entries, even when edited.
    let (ok, index) = git(registration, location, &["ls-files", "-v", "-z"])?;
    if !ok || index.split(|b| *b == 0).any(|p| !p.is_empty() && !p.starts_with(b"H ")) {
        return Err("Git 索引可能隐藏本地改动".into());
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
            // An ignored directory may contain the only copy of a user file.
            "!! " | "?? " => duplicated(location, main, relative),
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
    let tree = measure(platform, location, Some(&marker), None, check)?;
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
        manifest: Manifest::Project(identify(platform, &marker)?),
        allocated: tree.exclusive,
        change_time: (0, 0),
        guard: None,
        cache_guard: None,
        folder: Some(Folder {
            worktree: true,
            project: main.into(),
            registration: Some(registration.into()),
            head: Some(String::from_utf8_lossy(head.trim_ascii()).into_owned()),
            dependency: false,
            proof: None,
        }),
    };
    let row = json!({"id":id(),"root":parent,"path":name,"project":main,"kind":WORKTREE,
        "branch":current["branch"],"bytes":tree.exclusive,"occupied":tree.occupied,
        "idleDays":days,"selectable":true,"suggested":false,
        "reason":format!("{}用过，没有改动，提交都已推送。分支会保留。", ago(days))});
    Ok(Found { target, row })
}

pub(super) fn verify(platform: &dyn Platform, data: &Path, target: &Target, folder: &Folder) -> PResult<()> {
    let usage = Usage::sample()?;
    let go = || Ok(());
    let actual = if folder.worktree {
        let registration = folder.registration.as_deref().ok_or("缺少工作树登记")?;
        worktree(platform, &folder.project, &target.path(), registration, 0, &usage, &go)?
    } else if folder.dependency {
        dependency(
            platform,
            &target.root,
            &target.relative,
            folder.registration.as_deref(),
            &folder.project,
            &usage,
            0,
            now(),
            &go,
        )?
    } else {
        if folder.proof.is_none() { return Err("缺少构建凭证".into()); }
        build(
            platform,
            data,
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
    #[cfg(target_os = "macos")]
    if let Some((_, expected)) = &folder.proof {
        return provenance::intact(platform, &path, expected);
    }
    let marker = folder.worktree.then(|| path.join(".git"));
    let tree = measure(platform, &path, marker.as_deref(), None, &|| Ok(()))?;
    Ok(tree.digest == target.identity.sha256)
}

/// Adds folder candidates for one verified main repository.
#[allow(clippy::too_many_arguments)]
pub(super) fn collect(
    platform: &dyn Platform,
    data: &Path,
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
    let checkouts_for_dependencies = checkouts.clone();
    for (root, registration) in checkouts {
        for dir in builds(&root, check)? {
            let Some(relative) = dir.strip_prefix(&root).ok().and_then(Path::to_str) else {
                continue;
            };
            match build(platform, data, &root, relative, registration.as_deref(), main, usage, check) {
                Ok(item) if item.target.folder.as_ref().is_some_and(|f| f.proof.is_some()) => found(item),
                Ok(item) => kept.push(item.row),
                Err(reason) => {
                    check()?;
                    kept.push(json!({"root":root,"path":relative,"kind":BUILD,
                        "reason":format!("{reason}，保留")}));
                }
            }
        }
    }
    for (root, registration) in checkouts_for_dependencies {
        let last = activity
            .iter()
            .filter(|(cwd, _)| cwd.starts_with(&root))
            .map(|(_, at)| *at)
            .max()
            .unwrap_or(0);
        for dir in dependency_dirs(&root, check)? {
            let Some(relative) = dir.strip_prefix(&root).ok().and_then(Path::to_str) else {
                continue;
            };
            match dependency(platform, &root, relative, registration.as_deref(), main, usage, last, now(), check) {
                Ok(item) => kept.push(item.row),
                Err(reason) => {
                    check()?;
                    kept.push(json!({"root":root,"path":relative,"kind":DEPENDENCIES,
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
    fn compilation_blocks_a_build_before_it_opens_target() {
        for tool in ["cargo", "rustc", "rust-analyzer"] {
            let u = Usage::parse(&format!("p42\nc{tool}\nfcwd\nn/work/app\n"));
            assert!(!u.inside(Path::new("/work/app/target")));
            assert!(u.tooling_in(Path::new("/work/app")));
            assert!(!u.tooling_in(Path::new("/work/another")));
        }
    }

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

    // ---- node_modules rule -------------------------------------------------------------
    struct Plain;
    impl Platform for Plain {
        fn directory_key(&self, path: &Path) -> PResult<String> {
            let m = fs::symlink_metadata(path).map_err(err)?;
            Ok(format!("{}:{}", m.dev(), m.ino()))
        }
        fn file_key(&self, path: &Path) -> PResult<String> {
            let m = fs::symlink_metadata(path).map_err(err)?;
            Ok(format!("{}:{}", m.dev(), m.ino()))
        }
        fn recycle(&self, _: &Path, _: &Path, _: &FileIdentity) -> PResult<RecycleResult> {
            unimplemented!()
        }
        fn restore(&self, _: &Path, _: &Path, _: &FileIdentity, _: &str) -> PResult<()> {
            unimplemented!()
        }
        fn start_services(&self, _: &Path) -> PResult<Vec<ServiceRef>> {
            unimplemented!()
        }
        fn inspect_service(&self, _: &Path, _: &ServiceRef) -> PResult<Value> {
            unimplemented!()
        }
        fn stop_service(&self, _: &Path, _: &ServiceRef) -> PResult<Value> {
            unimplemented!()
        }
    }
    struct Repo(PathBuf);
    impl Drop for Repo {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn sh(dir: &Path, program: &str, args: &[&str]) {
        let ok = Command::new(program)
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok, "{program} {args:?}");
    }
    const REGISTRY: &str = "https://registry.npmjs.org/";
    fn entry(version: &str) -> String {
        format!(r#"{{"version":"{version}","resolved":"{REGISTRY}x.tgz","integrity":"sha512-{version}"}}"#)
    }
    fn lock(extra: &str) -> String {
        format!(
            r#"{{"packages":{{"":{{"name":"app","version":"1.0.0"}},"node_modules/left-pad":{},"node_modules/@scope/tool":{}{extra}}}}}"#,
            entry("1.0.0"),
            entry("2.0.0")
        )
    }
    /// An npm project with a committed lockfile and an installed node_modules.
    fn npm_repo() -> Repo {
        let root = std::env::temp_dir().canonicalize().unwrap().join(id());
        fs::create_dir_all(root.join("node_modules/left-pad")).unwrap();
        fs::create_dir_all(root.join("node_modules/@scope/tool")).unwrap();
        fs::create_dir_all(root.join("node_modules/.bin")).unwrap();
        fs::write(root.join("package.json"), r#"{"name":"app","version":"1.0.0"}"#).unwrap();
        fs::write(root.join("package-lock.json"), lock("")).unwrap();
        fs::write(root.join(".gitignore"), "node_modules/\n").unwrap();
        fs::write(root.join("node_modules/left-pad/index.js"), "x".repeat(5000)).unwrap();
        fs::write(root.join("node_modules/@scope/tool/index.js"), "y").unwrap();
        fs::write(root.join("node_modules/.package-lock.json"), lock("")).unwrap();
        sh(&root, "git", &["init", "-q", "-b", "main"]);
        sh(&root, "git", &["add", "-A"]);
        sh(&root, "git", &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "-m", "x"]);
        Repo(root)
    }
    /// Rewrites npm's install record, as an install would, after the package files.
    fn reinstall(repo: &Repo, hidden: &str) {
        std::thread::sleep(std::time::Duration::from_millis(1100));
        fs::write(repo.0.join("node_modules/.package-lock.json"), hidden).unwrap();
    }
    const MONTH: i64 = 30 * 86_400_000;
    fn offer_at(repo: &Repo, usage: &Usage, activity: i64, at: i64) -> PResult<Found> {
        dependency(&Plain, &repo.0, "node_modules", None, &repo.0, usage, activity, at, &|| Ok(()))
    }
    /// A month later, so an install made seconds ago counts as idle.
    fn offer(repo: &Repo, usage: &Usage, activity: i64) -> PResult<Found> {
        offer_at(repo, usage, activity, now() + MONTH)
    }
    fn idle() -> Usage {
        Usage::parse("")
    }
    fn refused(result: PResult<Found>) -> String {
        match result {
            Ok(_) => panic!("must be kept"),
            Err(reason) => reason,
        }
    }

    #[test]
    fn an_idle_ignored_npm_install_matching_its_committed_lockfile_is_offered() {
        let repo = npm_repo();
        let found = offer(&repo, &idle(), 0).unwrap();
        assert_eq!(found.row["kind"], DEPENDENCIES);
        assert_eq!(found.row["suggested"], false);
        assert_eq!(found.row["selectable"], false);
        assert!(found.target.allocated > 0);
        assert!(found.row["reason"].as_str().unwrap().contains("npm ci"));
    }

    #[test]
    fn what_a_reinstall_would_not_recreate_is_kept() {
        // Hand-placed file, hand-placed folder inside a scope.
        let repo = npm_repo();
        fs::write(repo.0.join("node_modules/notes.txt"), "mine").unwrap();
        assert!(refused(offer(&repo, &idle(), 0)).contains("包管理器"));
        let repo = npm_repo();
        fs::create_dir(repo.0.join("node_modules/@scope/mine")).unwrap();
        assert!(refused(offer(&repo, &idle(), 0)).contains("包管理器"));
        // `npm i --no-save`: installed and recorded, but absent from the committed lockfile.
        let repo = npm_repo();
        fs::create_dir(repo.0.join("node_modules/extra")).unwrap();
        reinstall(&repo, &lock(&format!(r#","node_modules/extra":{}"#, entry("9.9.9"))));
        assert!(refused(offer(&repo, &idle(), 0)).contains("锁文件不一致"));
        // Installed version differs from the lockfile.
        let repo = npm_repo();
        reinstall(&repo, &lock("").replace("sha512-1.0.0", "sha512-1.0.1"));
        assert!(refused(offer(&repo, &idle(), 0)).contains("版本不同"));
        // Not from the public registry (git, private mirror, file:).
        let repo = npm_repo();
        let mirror = lock("").replace(REGISTRY, "https://npm.corp.example/");
        fs::write(repo.0.join("package-lock.json"), &mirror).unwrap();
        sh(&repo.0, "git", &["add", "-A"]);
        reinstall(&repo, &mirror);
        assert!(refused(offer(&repo, &idle(), 0)).contains("私有源"));
        // A public mirror is accepted: integrity is still checked on reinstall.
        let repo = npm_repo();
        let mirror = lock("").replace(REGISTRY, "https://registry.npmmirror.com/");
        fs::write(repo.0.join("package-lock.json"), &mirror).unwrap();
        sh(&repo.0, "git", &["add", "-A"]);
        reinstall(&repo, &mirror);
        offer(&repo, &idle(), 0).unwrap();
        // package.json moved on without the lockfile.
        let repo = npm_repo();
        fs::write(repo.0.join("package.json"), r#"{"name":"app","version":"1.0.0","dependencies":{"new":"^1"}}"#).unwrap();
        assert!(refused(offer(&repo, &idle(), 0)).contains("不同步"));
        // The project says it uses something else.
        let repo = npm_repo();
        fs::write(repo.0.join("package.json"), r#"{"name":"app","version":"1.0.0","packageManager":"yarn@4.0.0"}"#).unwrap();
        assert!(refused(offer(&repo, &idle(), 0)).contains("其他包管理器"));
    }

    #[test]
    fn edits_after_the_install_are_kept_even_when_the_date_is_set_back() {
        let repo = npm_repo();
        std::thread::sleep(std::time::Duration::from_millis(1100));
        fs::write(repo.0.join("node_modules/left-pad/index.js"), "patched").unwrap();
        // `touch -r` hides the edit from mtime but not from ctime.
        sh(&repo.0, "touch", &["-t", "198510260000", "node_modules/left-pad/index.js"]);
        assert!(refused(offer(&repo, &idle(), 0)).contains("手改"));
    }

    #[test]
    fn links_are_followed_by_name_only_and_may_not_leave_the_project() {
        let repo = npm_repo();
        std::os::unix::fs::symlink("/usr/bin", repo.0.join("node_modules/linked")).unwrap();
        reinstall(&repo, &lock(r#","node_modules/linked":{"link":true}"#));
        assert!(refused(offer(&repo, &idle(), 0)).contains("npm link"));
        fs::remove_file(repo.0.join("node_modules/linked")).unwrap();
        fs::create_dir(repo.0.join("packages")).unwrap();
        std::os::unix::fs::symlink("../packages", repo.0.join("node_modules/linked")).unwrap();
        reinstall(&repo, &lock(r#","node_modules/linked":{"link":true}"#));
        offer(&repo, &idle(), 0).unwrap();
        // `..` cannot be used to climb out of the project.
        fs::remove_file(repo.0.join("node_modules/linked")).unwrap();
        std::os::unix::fs::symlink("../../outside", repo.0.join("node_modules/linked")).unwrap();
        reinstall(&repo, &lock(r#","node_modules/linked":{"link":true}"#));
        assert!(refused(offer(&repo, &idle(), 0)).contains("npm link"));
        // Another repository inside.
        let repo = npm_repo();
        fs::create_dir(repo.0.join("node_modules/left-pad/.git")).unwrap();
        // Keep this fixture about nested repositories even if Git setup took over one second.
        reinstall(&repo, &lock(""));
        assert!(refused(offer(&repo, &idle(), 0)).contains("Git 仓库"));
    }

    #[test]
    fn git_and_lockfile_evidence_is_required() {
        let repo = npm_repo();
        fs::write(repo.0.join(".gitignore"), "").unwrap();
        assert!(refused(offer(&repo, &idle(), 0)).contains("Git"));
        let repo = npm_repo();
        sh(&repo.0, "git", &["rm", "-q", "--cached", "package-lock.json"]);
        assert!(refused(offer(&repo, &idle(), 0)).contains("锁文件"));
        let repo = npm_repo();
        sh(&repo.0, "git", &["mv", "package-lock.json", "yarn.lock"]);
        assert!(refused(offer(&repo, &idle(), 0)).contains("锁文件"));
        let repo = npm_repo();
        fs::remove_file(repo.0.join("node_modules/.package-lock.json")).unwrap();
        assert!(refused(offer(&repo, &idle(), 0)).contains("包管理器"));
        // pnpm is recognised but not yet verified, so it is kept rather than guessed.
        let repo = npm_repo();
        sh(&repo.0, "git", &["mv", "package-lock.json", "pnpm-lock.yaml"]);
        assert!(refused(offer(&repo, &idle(), 0)).contains("尚未核验"));
    }

    #[test]
    fn recent_use_or_running_tools_keep_it() {
        let repo = npm_repo();
        let day = 86_400_000;
        // Just installed: ctime says so whatever the file dates claim.
        assert!(refused(offer_at(&repo, &idle(), 0, now())).contains("未满 7 天"));
        // Recent agent session in the project.
        assert!(refused(offer(&repo, &idle(), now() + MONTH - day)).contains("未满 7 天"));
        let root = repo.0.display();
        for (usage, why) in [
            (Usage::parse(&format!("p1\ncnode\nfcwd\nn{root}/sub\n")), "node tooling in the project"),
            (Usage::parse(&format!("p1\ncnode\nfcwd\nn{root}\nf3\nTST=LISTEN\nn*:3000\n")), "server in the project"),
            (Usage::parse(&format!("p1\ncvim\nfcwd\nn/\nf9\nn{root}/node_modules/left-pad/index.js\n")), "file open inside"),
            (Usage::parse("").with_commands(&format!("/usr/local/bin/node {root}/server.js --port 3000")), "started elsewhere, argv in project"),
        ] {
            assert!(offer(&repo, &usage, 0).is_err(), "{why}");
        }
        // Unrelated processes do not block it.
        offer(&repo, &Usage::parse("p1\ncnode\nfcwd\nn/elsewhere\n").with_commands("/usr/bin/node /elsewhere/app.js"), 0).unwrap();
    }

    #[test]
    fn the_search_finds_nested_installs_and_skips_hidden_dependency_and_foreign_repo_folders() {
        let repo = npm_repo();
        let root = &repo.0;
        for dir in [
            "packages/ui/node_modules",
            ".hidden/node_modules",
            "node_modules/dep/node_modules",
            "vendor/other/node_modules",
        ] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        fs::create_dir(root.join("vendor/other/.git")).unwrap();
        let found: Vec<_> = dependency_dirs(root, &|| Ok(()))
            .unwrap()
            .iter()
            .map(|p| p.strip_prefix(root).unwrap().display().to_string())
            .collect();
        assert_eq!(found, ["node_modules", "packages/ui/node_modules"]);
        // A nested install has no npm record of its own, so it is kept rather than guessed.
        fs::write(root.join("packages/ui/package.json"), "{}").unwrap();
        let nested = dependency(&Plain, root, "packages/ui/node_modules", None, root, &idle(), 0, now() + MONTH, &|| Ok(()));
        assert!(nested.is_err());
    }

    #[test]
    fn the_move_time_recheck_uses_the_dependency_rule_not_the_build_rule() {
        let repo = npm_repo();
        let found = offer(&repo, &idle(), 0).unwrap();
        let folder = found.target.folder.clone().unwrap();
        assert!(folder.dependency);
        // Right now the install is minutes old, so the recheck must refuse for that reason.
        let reason = verify(&Plain, &repo.0, &found.target, &folder).unwrap_err();
        assert!(reason.contains("未满 7 天"), "{reason}");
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
