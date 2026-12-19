//! VS Code and Cursor keep removed version keys separately from the installed profiles.
//! The marker and all profile indexes stay in place, including on undo.
use super::*;

#[derive(Clone, Copy)]
pub(super) struct Editor {
    pub(super) source: &'static str,
    pub(super) base: &'static str,
    pub(super) data: &'static str,
    provenance: &'static str,
}

pub(super) const CODE_EXTENSIONS: Editor = Editor {
    source: "VS Code 过期扩展",
    base: ".vscode/extensions",
    data: CODE_ROOT,
    provenance: "vscode-obsolete-v1",
};
pub(super) const CURSOR_EXTENSIONS: Editor = Editor {
    source: "Cursor 过期扩展",
    base: ".cursor/extensions",
    data: CURSOR_ROOT,
    provenance: "cursor-obsolete-v1",
};
const EDITORS: [Editor; 2] = [CODE_EXTENSIONS, CURSOR_EXTENSIONS];

pub(super) fn editor(source: &str) -> Option<Editor> {
    EDITORS.into_iter().find(|e| e.source == source)
}

const CONFLICT: &str = "扩展仍被配置引用或无法核实过期标记";
const BAD: &str = "扩展目录与安装信息不符或包含不安全的文件";

pub(super) fn available(root: &Path, editor: Editor) -> bool {
    chain(root, &root.join(editor.base)).is_ok()
        && root
            .join(editor.base)
            .join(".obsolete")
            .symlink_metadata()
            .is_ok_and(|m| m.is_file() && m.nlink() == 1)
}

fn version_key(name: &str) -> bool {
    !name.ends_with(".vsix") && vsix_name(name) && name == name.to_ascii_lowercase()
}

// Re-derive the editor from the exact stored path during move and undo.
fn target_editor<'a>(root: &Path, relative: &'a str) -> Option<(Editor, &'a str)> {
    let (base, name) = relative.rsplit_once('/')?;
    if std::env::home_dir().as_deref() != Some(root) || !version_key(name) {
        return None;
    }
    let editor = EDITORS.into_iter().find(|e| e.base == base)?;
    Some((editor, name))
}

pub fn obsolete_extension_path(root: &Path, relative: &str) -> bool {
    target_editor(root, relative).is_some()
}

fn read_json(platform: &dyn Platform, root: &Path, path: &Path) -> PResult<Value> {
    chain(root, path.parent().ok_or(BAD)?)?;
    let limit = 16 << 20;
    let (key, file, m) = cache::open_checked(
        platform,
        path,
        &root.symlink_metadata().map_err(err)?,
        limit,
        &|| Ok(()),
    )?;
    let mut data = Vec::new();
    file.take(limit + 1).read_to_end(&mut data).map_err(err)?;
    cache::still_same(platform, path, &key, &m, data.len() as u64)?;
    serde_json::from_slice(&data).map_err(|_| CONFLICT.into())
}

fn removed(platform: &dyn Platform, root: &Path, editor: Editor) -> PResult<Vec<String>> {
    let marker = read_json(platform, root, &root.join(editor.base).join(".obsolete"))?;
    Ok(marker
        .as_object()
        .ok_or(CONFLICT)?
        .iter()
        .filter(|(k, v)| v.as_bool() == Some(true) && version_key(k))
        .map(|(k, _)| k.clone())
        .collect())
}

fn active(platform: &dyn Platform, root: &Path, editor: Editor) -> PResult<HashSet<String>> {
    let mut indexes = vec![root.join(editor.base).join("extensions.json")];
    let profiles = root.join(editor.data).join("User/profiles");
    match profiles.symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        _ => {
            chain(root, &profiles)?;
            for entry in fs::read_dir(profiles).map_err(err)? {
                let path = entry.map_err(err)?.path();
                let m = path.symlink_metadata().map_err(err)?;
                if m.is_file() {
                    continue;
                }
                chain(root, &path)?;
                let index = path.join("extensions.json");
                if !matches!(index.symlink_metadata(),Err(e) if e.kind()==io::ErrorKind::NotFound) {
                    indexes.push(index);
                }
            }
        }
    }
    let mut names = HashSet::new();
    for index in indexes {
        let profile = read_json(platform, root, &index)?;
        for row in profile.as_array().ok_or(CONFLICT)? {
            let mut known = false;
            for field in [
                &row["relativeLocation"],
                &row["location"]["path"],
                &row["location"]["fsPath"],
                &row["location"],
            ] {
                if let Some(s) = field.as_str() {
                    let n = Path::new(s)
                        .file_name()
                        .and_then(|s| s.to_str())
                        .ok_or(CONFLICT)?;
                    names.insert(n.to_ascii_lowercase());
                    known = true;
                }
            }
            if !known {
                return Err(CONFLICT.into());
            }
        }
    }
    Ok(names)
}

fn allowed(platform: &dyn Platform, root: &Path, editor: Editor, name: &str) -> PResult<()> {
    if !removed(platform, root, editor)?.iter().any(|s| s == name)
        || active(platform, root, editor)?.contains(name)
    {
        return Err(CONFLICT.into());
    }
    Ok(())
}

pub fn verify_obsolete_marker(platform: &dyn Platform, root: &Path, relative: &str) -> PResult<()> {
    let (editor, name) = target_editor(root, relative).ok_or(BAD)?;
    allowed(platform, root, editor, name)
}

fn ensure_idle(root: &Path, editor: Editor, usage: &folder::Usage) -> PResult<()> {
    super::ensure_tool_idle(root, editor.data, usage)
}

// Measure allocated blocks for display even if the editor is open. An actionable
// directory must additionally pass a sorted, content-based tree verification.
pub(super) fn tree(
    platform: &dyn Platform,
    path: &Path,
    seal: bool,
    check: &dyn Fn() -> PResult<()>,
) -> PResult<(FileIdentity, u64)> {
    let owner = path.symlink_metadata().map_err(err)?;
    if !owner.is_dir() || owner.uid() != unsafe { libc::geteuid() } {
        return Err(BAD.into());
    }
    let key = platform.directory_key(path)?;
    let mut hash = Sha256::new();
    let mut stack = vec![path.to_owned()];
    let mut allocated = 0;
    let mut logical = 0;
    let mut buf = [0u8; 65536];
    while let Some(dir) = stack.pop() {
        check()?;
        let before = dir.symlink_metadata().map_err(err)?;
        if !before.is_dir()
            || before.dev() != owner.dev()
            || before.uid() != owner.uid()
            || dir.canonicalize().map_err(err)? != dir
        {
            return Err(BAD.into());
        }
        let mut entries = fs::read_dir(&dir)
            .map_err(err)?
            .map(|entry| entry.map(|e| e.path()))
            .collect::<Result<Vec<_>, _>>()
            .map_err(err)?;
        entries.sort();
        for p in entries {
            check()?;
            let m = p.symlink_metadata().map_err(err)?;
            if m.dev() != owner.dev()
                || m.uid() != owner.uid()
                || !(m.is_dir() || m.is_file())
                || (m.is_file() && m.nlink() != 1)
                || p.file_name().is_some_and(|n| n == ".git")
            {
                return Err(BAD.into());
            }
            if seal {
                if m.mode() & 0o022 != 0 {
                    return Err(BAD.into());
                }
                hash.update(
                    p.strip_prefix(path)
                        .map_err(err)?
                        .as_os_str()
                        .as_encoded_bytes(),
                );
                hash.update([0]);
                hash.update(m.ino().to_le_bytes());
                hash.update(m.mode().to_le_bytes());
            }
            if m.is_dir() {
                stack.push(p);
                continue;
            }
            allocated += m.blocks() * 512;
            logical += m.len();
            if !seal {
                continue;
            }
            require_plain_data(&p)?;
            hash.update(m.len().to_le_bytes());
            if m.len() == 0 {
                continue;
            }
            let (id, mut file, opened) =
                cache::open_checked(platform, &p, &owner, u64::MAX, check)?;
            if opened.ino() != m.ino() || opened.len() != m.len() {
                return Err(BAD.into());
            }
            let mut remaining = m.len();
            while remaining > 0 {
                check()?;
                let n = remaining.min(buf.len() as u64) as usize;
                file.read_exact(&mut buf[..n]).map_err(err)?;
                hash.update(&buf[..n]);
                remaining -= n as u64;
            }
            cache::still_same(platform, &p, &id, &opened, m.len())?;
        }
        let after = dir.symlink_metadata().map_err(err)?;
        if (before.ino(), before.ctime(), before.ctime_nsec())
            != (after.ino(), after.ctime(), after.ctime_nsec())
        {
            return Err(BAD.into());
        }
    }
    Ok((
        FileIdentity {
            key,
            sha256: format!("{:x}", hash.finalize()),
            bytes: logical,
        },
        allocated,
    ))
}

fn candidate(
    platform: &dyn Platform,
    root: &Path,
    editor: Editor,
    name: &str,
    usage: &folder::Usage,
    check: &dyn Fn() -> PResult<()>,
) -> PResult<Target> {
    let parent = root.join(editor.base);
    let path = parent.join(name);
    let relative = format!("{}/{name}", editor.base);
    if !obsolete_extension_path(root, &relative) || root != home()? {
        return Err(BAD.into());
    }
    let parents = chain(root, &parent)?;
    chain(root, &path)?;
    ensure_idle(root, editor, usage)?;
    verify_obsolete_marker(platform, root, &relative)?;
    let manifest = read_json(platform, root, &path.join("package.json"))?;
    let attr = |key: &str| manifest[key].as_str().ok_or(BAD);
    if !extension_id(&format!("{}.{}", attr("publisher")?, attr("name")?))
        || !attr("version")?
            .bytes()
            .all(|c| c.is_ascii_digit() || c == b'.')
    {
        return Err(BAD.into());
    }
    let expected = format!(
        "{}.{}-{}",
        attr("publisher")?,
        attr("name")?,
        attr("version")?
    )
    .to_ascii_lowercase();
    if !version_key(&expected)
        || !matches!(
            name.strip_prefix(&expected),
            Some("" | "-darwin-arm64" | "-darwin-x64" | "-universal")
        )
    {
        return Err(BAD.into());
    }
    let (identity, allocated) = tree(platform, &path, true, check)?;
    verify_obsolete_marker(platform, root, &relative)?;
    let m = path.symlink_metadata().map_err(err)?;
    if platform.directory_key(&path)? != identity.key || parents != chain(root, &parent)? {
        return Err(BAD.into());
    }
    Ok(Target {
        root: root.into(),
        root_key: platform.directory_key(root)?,
        parent_key: platform.directory_key(&parent)?,
        relative,
        identity,
        allocated,
        manifest: Manifest::Extension { parents },
        change_time: (m.ctime(), m.ctime_nsec()),
        guard: None,
        cache_guard: None,
        folder: None,
    })
}

pub(in crate::project) fn verify(
    platform: &dyn Platform,
    t: &Target,
    usage: &folder::Usage,
) -> PResult<()> {
    let (editor, name) = target_editor(&t.root, &t.relative).ok_or(BAD)?;
    if candidate(platform, &t.root, editor, name, usage, &|| Ok(()))? != *t {
        return Err("过期扩展已变化，请重新扫描".into());
    }
    Ok(())
}

pub(in crate::project) fn verify_move(platform: &dyn Platform, t: &Target) -> PResult<()> {
    verify(platform, t, &folder::Usage::sample()?)?;
    // Recheck occupation after hashing the entire installation.
    let (editor, _) = target_editor(&t.root, &t.relative).ok_or(BAD)?;
    ensure_idle(&t.root, editor, &folder::Usage::sample()?)
}

pub(in crate::project) fn intact(
    platform: &dyn Platform,
    t: &Target,
    path: &Path,
) -> PResult<bool> {
    Ok(tree(platform, path, true, &|| Ok(()))?.0 == t.identity)
}

pub(in crate::project) fn restore_check(
    platform: &dyn Platform,
    t: &Target,
    token: &str,
) -> PResult<()> {
    let parents = match &t.manifest {
        Manifest::Extension { parents } if obsolete_extension_path(&t.root, &t.relative) => parents,
        Manifest::Graphics { parents, .. } if gpu::graphics_cache_path(&t.root, &t.relative) => {
            parents
        }
        _ => return Err(BAD.into()),
    };
    if t.root != home()? || chain(&t.root, t.path().parent().ok_or(BAD)?)? != *parents {
        return Err(BAD.into());
    }
    let value: Value = serde_json::from_str(token).map_err(err)?;
    let path = Path::new(value["location"].as_str().ok_or(BAD)?);
    if platform.directory_key(path)? != t.identity.key || !intact(platform, t, path)? {
        return Err("废纸篓内的目录已变化，保留原件".into());
    }
    Ok(())
}

pub(super) fn collect(
    platform: &dyn Platform,
    root: &Path,
    editor: Editor,
    usage: Option<&folder::Usage>,
    selection: &mut ProjectSelection,
    retained: &mut Vec<Value>,
    check: &dyn Fn() -> PResult<()>,
) -> PResult<u64> {
    let Ok(keys) = removed(platform, root, editor) else {
        retained.push(json!({"kind":editor.source,"root":root,"path":format!("{}/.obsolete", editor.base),"reason":CONFLICT}));
        return Ok(0);
    };
    let mut bytes = 0;
    for name in keys {
        check()?;
        let relative = format!("{}/{name}", editor.base);
        let path = root.join(&relative);
        if matches!(path.symlink_metadata(),Err(e) if e.kind()==io::ErrorKind::NotFound) {
            continue;
        }
        let outcome = usage
            .ok_or_else(|| BUSY.to_owned())
            .and_then(|u| candidate(platform, root, editor, &name, u, check));
        match outcome {
            Ok(t) => {
                bytes += t.allocated;
                let row = json!({"id":id(),"root":root,"path":relative,"kind":"工具缓存与日志","tool":editor.source,
                    "provenance":editor.provenance,"suggested":false,"selectable":true,"bytes":t.allocated,
                    "reason":"编辑器已标记移除且配置未引用该版本。将移动整个扩展目录，撤销仅恢复目录，不会重新启用扩展。"});
                selection.candidates.push((row, t));
            }
            Err(reason) => {
                check()?;
                let size = tree(platform, &path, false, check)
                    .ok()
                    .map(|(_, bytes)| bytes);
                check()?;
                retained.push(
                    json!({"root":root,"path":relative,"kind":editor.source,"bytes":size,"reason":reason}),
                );
            }
        }
    }
    Ok(bytes)
}
