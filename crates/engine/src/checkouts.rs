//! Read registrations only. Git's porcelain command can probe other worktrees
//! for prunability, so use it only as a reference on an isolated test fixture.
use super::*;
use std::os::unix::fs::MetadataExt;

const ISSUE: &str = "工作树登记不完整或身份无法核实。保留所有工作树，请在 Git 主目录核查。";

fn directory(path: &Path, root: &fs::Metadata) -> Option<fs::Metadata> {
    let meta = path.symlink_metadata().ok()?;
    (meta.is_dir() && meta.dev() == root.dev() && meta.uid() == root.uid()).then_some(meta)
}

fn line(path: &Path, root: &fs::Metadata) -> Option<String> {
    let m = path.symlink_metadata().ok()?;
    if !m.is_file()
        || m.nlink() != 1
        || m.dev() != root.dev()
        || m.uid() != root.uid()
        || m.len() > 4096
    {
        return None;
    }
    let mut text = String::new();
    let file = fs::File::open(path).ok()?;
    let current = file.metadata().ok()?;
    if current.dev() != m.dev() || current.ino() != m.ino() {
        return None;
    }
    file.take(4097).read_to_string(&mut text).ok()?;
    if text.len() as u64 != m.len() {
        return None;
    }
    if text.ends_with('\n') {
        text.pop();
    }
    if text.is_empty() || text.chars().any(char::is_control) {
        return None;
    }
    Some(text)
}

// A linked checkout may be the only path in an agent record. Inspect
// its local marker without following the pointer into another project.
#[cfg(target_os = "macos")]
pub(super) fn linked_target(root: &Path) -> Option<PathBuf> {
    root.symlink_metadata()
        .ok()
        .and_then(|m| line(&root.join(".git"), &m))
        .and_then(|s| {
            let path = s.strip_prefix("gitdir: ")?;
            (!path.trim().is_empty()).then(|| PathBuf::from(path))
        })
}

fn row(path: &Path, registration: &Path, root: &fs::Metadata, main: bool) -> Option<Value> {
    let head = line(&registration.join("HEAD"), root)?;
    let branch = head
        .strip_prefix("ref: refs/heads/")
        .filter(|s| !s.is_empty() && !s.contains("..") && !s.contains(' '));
    if branch.is_none()
        && !(matches!(head.len(), 40 | 64) && head.bytes().all(|c| c.is_ascii_hexdigit()))
    {
        return None;
    }
    let mut states = Vec::new();
    if !main {
        for (name, description) in [
            ("locked", "已锁定"),
            ("index.lock", "存在写入锁"),
            ("MERGE_HEAD", "存在合并记录"),
            ("rebase-apply", "存在变基或补丁记录"),
            ("rebase-merge", "存在变基记录"),
            ("CHERRY_PICK_HEAD", "存在拣选提交记录"),
            ("REVERT_HEAD", "存在回退记录"),
        ] {
            match registration.join(name).symlink_metadata() {
                Ok(m) => {
                    let expected_type = if name.starts_with("rebase-") {
                        m.is_dir()
                    } else {
                        m.is_file() && m.nlink() == 1
                    };
                    if !expected_type || m.uid() != root.uid() || m.dev() != root.dev() {
                        return None;
                    }
                    states.push(description);
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
                Err(_) => return None,
            }
        }
    }
    let reason = if main {
        "主工作树 · 未核实本地修改、推送与使用状态，保留"
    } else if !states.is_empty() {
        &format!("Git {} · 未检查工作目录，保留", states.join("、"))
    } else {
        "额外工作树登记 · 目录是否存在、本地修改和使用状态均未知，保留"
    };
    Some(json!({"path":path,"branch":branch,"reason":reason,
        "registration":registration,"states":states}))
}

fn registrations(path: &Path, rows: &mut Vec<Value>) -> Option<()> {
    let root = path.symlink_metadata().ok()?;
    let git = path.join(".git");
    let main = directory(&git, &root)?;
    directory(&git.join("objects"), &root)?;
    directory(&git.join("refs"), &root)?;
    if !matches!(git.join("commondir").symlink_metadata(),Err(e) if e.kind()==std::io::ErrorKind::NotFound)
    {
        return None;
    }
    rows.push(row(path, &git, &root, true)?);
    let tree = git.join("worktrees");
    match tree.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Some(()),
        _ => directory(&tree, &root)?,
    };
    let mut seen = HashSet::from([path.to_owned()]);
    for (i, entry) in fs::read_dir(tree).ok()?.enumerate() {
        if i >= 256 {
            return None;
        }
        let dir = entry.ok()?.path();
        directory(&dir, &root)?;
        if line(&dir.join("commondir"), &root)? != "../.." {
            return None;
        }
        let file = line(&dir.join("gitdir"), &root)?;
        let checkout = Path::new(file.strip_suffix("/.git")?);
        // This is a displayed string, never a new filesystem capability.
        if !checkout.is_absolute()
            || checkout
                .components()
                .any(|p| matches!(p, std::path::Component::ParentDir))
            || !seen.insert(checkout.to_owned())
        {
            return None;
        }
        // Drop redundant separators and "." without resolving any path on disk.
        let location: PathBuf = checkout.components().collect();
        rows.push(row(&location, &dir, &root, false)?);
    }
    rows[1..].sort_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
    (main.ino() == directory(&git, &root)?.ino()).then_some(())
}

pub(super) fn annotate(root: &Path, report: &mut Value) {
    let mut rows = Vec::new();
    if registrations(root, &mut rows).is_none() {
        report["checkoutIssue"] = json!(ISSUE);
    }
    report["checkouts"] = json!(rows);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;
    use std::process::Command;

    #[test]
    fn dangling_common_directory_and_linked_head_are_never_followed() {
        let tmp = std::env::temp_dir().canonicalize().unwrap().join(id());
        let git = tmp.join(".git");
        for sub in ["objects", "refs"] {
            fs::create_dir_all(git.join(sub)).unwrap()
        }
        fs::write(git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        symlink(tmp.join("not-found"), git.join("commondir")).unwrap();
        let mut v = json!({});
        annotate(&tmp, &mut v);
        assert_eq!(v["checkouts"], json!([]));
        assert!(v["checkoutIssue"].is_string());
        fs::remove_file(git.join("commondir")).unwrap();
        fs::rename(git.join("HEAD"), tmp.join("elsewhere")).unwrap();
        symlink(tmp.join("elsewhere"), git.join("HEAD")).unwrap();
        annotate(&tmp, &mut v);
        assert_eq!(v["checkouts"], json!([]));
        fs::remove_dir_all(tmp).unwrap();
    }

    #[test]
    fn simulated_registration_matches_git_and_never_reads_linked_checkout() {
        let tmp = std::env::temp_dir().canonicalize().unwrap().join(id());
        let root = tmp.join("repo");
        let git = root.join(".git");
        let other = tmp.join("other folder");
        let child = git.join("worktrees/extra");
        for path in [&child, &git.join("objects"), &git.join("refs/heads")] {
            fs::create_dir_all(path).unwrap()
        }
        fs::write(git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        fs::write(child.join("HEAD"), "ref: refs/heads/feature\n").unwrap();
        fs::write(child.join("commondir"), "../..\n").unwrap();
        fs::write(child.join("gitdir"), format!("{}/.git\n", other.display())).unwrap();
        fs::write(child.join("locked"), "retained").unwrap();
        fs::write(root.join("new.txt"), "untracked").unwrap();
        let mut report = json!({});
        annotate(&root, &mut report);
        assert!(report["checkoutIssue"].is_null());
        assert_eq!(report["checkouts"][1]["branch"], "feature");
        assert!(report["checkouts"][1]["reason"]
            .as_str()
            .unwrap()
            .contains("锁定"));
        assert!(!other.exists());
        let clt = Path::new("/Library/Developer/CommandLineTools/usr/bin/git");
        let result = Command::new(if clt.exists() {
            clt
        } else {
            Path::new("/usr/bin/git")
        })
        .current_dir(&root)
        .env_clear()
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .args([
            "--no-optional-locks",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
            "worktree",
            "list",
            "--porcelain",
            "-z",
        ])
        .output()
        .unwrap();
        assert!(result.status.success());
        let text = String::from_utf8(result.stdout).unwrap();
        let paths: Vec<_> = text
            .split('\0')
            .filter_map(|s| s.strip_prefix("worktree "))
            .collect();
        assert_eq!(
            json!(paths),
            json!([
                report["checkouts"][0]["path"],
                report["checkouts"][1]["path"]
            ])
        );
        fs::rename(&child, git.join("retained")).unwrap();
        symlink(git.join("retained"), &child).unwrap();
        let mut second = json!({});
        annotate(&root, &mut second);
        assert!(second["checkoutIssue"].is_string());
        assert_eq!(second["checkouts"].as_array().unwrap().len(), 1);
        assert_eq!(fs::read(root.join("new.txt")).unwrap(), b"untracked");
        fs::remove_dir_all(tmp).unwrap();
    }
}
