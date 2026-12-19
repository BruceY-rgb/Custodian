// Bind an application to this home via its own open files. A shell command
// mentioning an app path, or an unrelated process called "code", is not evidence.
use super::*;

pub(in crate::project) fn applications(listing: &str, home: &Path) -> HashSet<&'static str> {
    let mut owners = HashSet::new();
    let prefix = format!("n{}/", home.display());
    for process in listing.split("\np") {
        if !process.contains(&prefix) {
            continue;
        }
        for record in process.split("\nftxt\nn/").skip(1) {
            let path = record.lines().next().unwrap_or_default();
            let Some((bundle, exe)) = path.rsplit_once(".app/Contents/MacOS/") else {
                continue;
            };
            let name = bundle.rsplit('/').next().unwrap_or_default();
            let base = match (name, exe) {
                ("Visual Studio Code" | "Code", "Electron" | "Code") => CODE_ROOT,
                ("Cursor", "Cursor" | "Electron") => CURSOR_ROOT,
                ("Codex", "Codex" | "Electron") | ("ChatGPT", "ChatGPT") => CODEX_ROOT,
                ("Claude", "Claude" | "Electron") => CLAUDE_ROOT,
                ("Antigravity", "Antigravity" | "Electron") | ("Gemini", "Gemini") => GEMINI_ROOT,
                _ => continue,
            };
            owners.insert(base);
            break;
        }
    }
    owners
}

fn state(root: &Path, base: &str, usage: Option<&folder::Usage>) -> Option<&'static str> {
    let Some(u) = usage else {
        return Some("unknown");
    };
    if u.applications.contains(base) {
        return Some("running");
    }
    if !u.reliable() {
        return Some("unknown");
    }
    let extensions = match base {
        CODE_ROOT => Some(obsolete::CODE_EXTENSIONS.base),
        CURSOR_ROOT => Some(obsolete::CURSOR_EXTENSIONS.base),
        _ => None,
    };
    (u.inside(&root.join(base)) || extensions.is_some_and(|p| u.inside(&root.join(p))))
        .then_some("busy")
}

pub(super) fn ensure_tool_idle(root: &Path, base: &str, usage: &folder::Usage) -> PResult<()> {
    match (state(root, base, Some(usage)), base) {
        (None, _) => Ok(()),
        (Some("running" | "busy"), CODE_ROOT) => {
            Err("VS Code 目录正在使用，请完全退出 VS Code 后重新扫描".into())
        }
        (Some("running" | "busy"), CURSOR_ROOT) => {
            Err("Cursor 目录正在使用，请完全退出 Cursor 后重新扫描".into())
        }
        _ => Err(BUSY.into()),
    }
}

pub(in crate::project) fn editor_notices(scan: &Value, usage: Option<&folder::Usage>) -> Value {
    let mut notices = vec![];
    let Ok(root) = home() else { return json!([]) };
    for (editor, base, scopes) in [
        (
            "VS Code",
            CODE_ROOT,
            &[VSCODE, obsolete::CODE_EXTENSIONS.source, CODE_GPU][..],
        ),
        (
            "Cursor",
            CURSOR_ROOT,
            &[
                CURSOR,
                CURSOR_EDITOR,
                obsolete::CURSOR_EXTENSIONS.source,
                CURSOR_GPU,
            ][..],
        ),
    ] {
        if !scan["scope"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|v| v.as_str().is_some_and(|s| scopes.contains(&s)))
        {
            continue;
        }
        if let Some(status) = state(&root, base, usage) {
            notices.push(json!({"editor":editor,"state":status}));
        }
    }
    json!(notices)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn owner_requires_loaded_executable_and_same_profile() {
        let listing = "p7\ncCode\nftxt\nn/Applications/Visual Studio Code.app/Contents/MacOS/Electron\nf3\nn/home/a/Library/Application Support/Code/state\np8\ncCursor\nftxt\nn/usr/bin/echo\nf4\nn/Applications/Cursor.app/Contents/MacOS/Cursor\nf5\nn/home/a/file\np9\ncCursor\nftxt\nn/Applications/Cursor.app/Contents/MacOS/Cursor\nf3\nn/home/b/test\n";
        assert_eq!(
            applications(listing, Path::new("/home/a")),
            HashSet::from([CODE_ROOT])
        );
        assert_eq!(
            applications(listing, Path::new("/home/b")),
            HashSet::from([CURSOR_ROOT])
        );
        assert!(applications(listing, Path::new("/home/c")).is_empty());
        assert_eq!(
            editor_notices(&json!({"scope":[VSCODE,CODE_GPU,CLAUDE]}), None),
            json!([{"editor":"VS Code","state":"unknown"}])
        );
    }
}
