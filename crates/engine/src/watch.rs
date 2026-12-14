//! Read-only project subscriptions. No preview ids, actions or ownership claims.
use super::*;
#[derive(Serialize, Deserialize, Clone, Default)]
struct WatchList {
    paused: bool,
    projects: Vec<Watch>,
}
#[derive(Serialize, Deserialize, Clone)]
struct Watch {
    id: String,
    root: PathBuf,
    key: String,
    baseline: String,
    checked: i64,
    changed: bool,
    issue: Option<String>,
}
impl WatchList {
    fn view(&self) -> Value {
        let projects: Vec<_> = self
            .projects
            .iter()
            .map(|w| {
                json!({"id":w.id,"root":w.root,"checked":w.checked,
            "changed":w.changed,"issue":w.issue})
            })
            .collect();
        json!({"paused":self.paused,"projects":projects})
    }
}
#[cfg(target_os = "macos")]
fn identity(root: &Path) -> PResult<String> {
    use std::os::unix::fs::MetadataExt;
    if !root.is_absolute()
        || root.components().count() < 3
        || root.canonicalize().map_err(err)? != root
        || std::env::home_dir().is_some_and(|h| h.starts_with(root))
        || [
            "/System",
            "/Library",
            "/usr",
            "/bin",
            "/sbin",
            "/private/etc",
        ]
        .iter()
        .any(|p| root.starts_with(p))
        || root.ancestors().any(|p| {
            matches!(
                p.file_name().and_then(|s| s.to_str()),
                Some(".Trash" | ".Trashes" | ".git")
            )
        })
    {
        return Err("请选择本地 Git 主工作区的绝对路径，避开链接及系统目录".into());
    }
    let m = root.symlink_metadata().map_err(err)?;
    let g = root
        .join(".git")
        .symlink_metadata()
        .map_err(|_| "无法确认 Git 主工作区")?;
    if !m.is_dir() || !g.is_dir() || g.dev() != m.dev() {
        return Err("工作区身份未知".into());
    }
    Ok(format!(
        "{}:{}:{}:{}:{}:{}",
        m.dev(),
        m.ino(),
        g.ino(),
        m.uid(),
        m.gid(),
        m.mode()
    ))
}
#[cfg(target_os = "macos")]
fn signature(root: &Path, key: &str) -> PResult<String> {
    use std::os::unix::fs::MetadataExt;
    if identity(root)? != key {
        return Err("原目录或权限已改变，请重新授权".into());
    }
    let dev = root.symlink_metadata().map_err(err)?.dev();
    let mut digest = Sha256::new();
    for dir in [root.to_owned(), root.join("release")] {
        let meta = match dir.symlink_metadata() {
            Err(e) if dir != root && e.kind() == std::io::ErrorKind::NotFound => continue,
            value => value.map_err(err)?,
        };
        if !meta.is_dir() || meta.dev() != dev {
            return Err("目录含链接或跨卷，已停止检查".into());
        }
        let mut entries = fs::read_dir(&dir)
            .map_err(err)?
            .take(2001)
            .collect::<Result<Vec<_>, _>>()
            .map_err(err)?;
        if entries.len() > 2000 {
            return Err("单层超过 2000 项，需手动核查".into());
        }
        entries.sort_by_key(|e| e.file_name());
        digest.update(meta.ino().to_be_bytes());
        for e in entries {
            if dir == root && e.file_name() == ".git" {
                continue;
            }
            let m = e.path().symlink_metadata().map_err(err)?;
            let name = e.file_name();
            let bytes = name.as_encoded_bytes();
            digest.update(bytes.len().to_be_bytes());
            digest.update(bytes);
            for n in [
                m.dev(),
                m.ino(),
                m.len(),
                m.ctime() as u64,
                m.ctime_nsec() as u64,
            ] {
                digest.update(n.to_be_bytes())
            }
        }
        if dir.symlink_metadata().map_err(err)?.ino() != meta.ino() {
            return Err("检查期间目录被替换".into());
        }
    }
    if identity(root)? != key {
        return Err("检查期间工作区发生变化".into());
    }
    Ok(format!("{:x}", digest.finalize()))
}
impl Engine {
    fn watches(&self) -> PResult<WatchList> {
        self.setting("project_watches")?
            .as_deref()
            .map(parse)
            .unwrap_or_else(|| Ok(WatchList::default()))
    }
    fn save_watches(&self, list: &WatchList) -> PResult<Value> {
        self.db.execute("INSERT INTO settings(key,value) VALUES('project_watches',?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",[serde_json::to_string(list).map_err(err)?]).map_err(err)?;
        Ok(list.view())
    }
    pub fn watch_status(&self) -> PResult<Value> {
        Ok(self.watches()?.view())
    }
    #[cfg(target_os = "macos")]
    pub fn watch_project(&mut self, root: String) -> PResult<Value> {
        let mut list = self.watches()?;
        let path = PathBuf::from(root);
        let key = identity(&path)?;
        if list.projects.iter().any(|w| w.key == key || w.root == path) {
            return Err("已登记该项目，重新授权前请先撤销旧登记".into());
        }
        if list.projects.len() >= 16 {
            return Err("最多可登记 16 个项目".into());
        }
        let baseline = signature(&path, &key)?;
        list.projects.push(Watch {
            id: id(),
            root: path,
            key,
            baseline,
            checked: now(),
            changed: false,
            issue: None,
        });
        self.save_watches(&list)
    }
    pub fn pause_watches(&mut self, paused: bool) -> PResult<Value> {
        let mut list = self.watches()?;
        list.paused = paused;
        self.save_watches(&list)
    }
    pub fn revoke_watch(&mut self, watch_id: &str) -> PResult<Value> {
        let mut list = self.watches()?;
        list.projects.retain(|w| w.id != watch_id);
        self.project = Default::default();
        self.save_watches(&list)
    }
    #[cfg(target_os = "macos")]
    pub fn check_watches(&mut self) -> PResult<Value> {
        let mut list = self.watches()?;
        if list.paused || list.projects.is_empty() {
            return Ok(list.view());
        }
        let mut checked = false;
        for w in &mut list.projects {
            if w.issue.is_some() {
                continue;
            }
            match signature(&w.root, &w.key) {
                Ok(hash) => w.changed = hash != w.baseline,
                Err(_) => {
                    w.issue =
                        Some("目录离线、权限或身份变化，已停止检查。请核实后重新登记。".into())
                }
            }
            checked = true;
            w.checked = now();
        }
        if checked {
            self.save_watches(&list)
        } else {
            Ok(list.view())
        }
    }
}
