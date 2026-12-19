//! Tool-wide caches are not project artifacts. The scope is a fixed source name, never a path.
use super::*;
pub(super) mod activity;
pub(crate) mod gpu;
pub(crate) mod obsolete;
mod packages;
pub(super) use activity::editor_notices;
use activity::ensure_tool_idle;
use std::{io, os::unix::fs::MetadataExt};

const CODEX: &str = "Codex 缓存";
const CLAUDE: &str = "Claude Code 日志";
const CURSOR: &str = "Cursor 缓存";
const MCP: &str = "MCP 缓存";
const CODEX_APP: &str = "Codex 桌面缓存";
const CLAUDE_APP: &str = "Claude 桌面缓存";
const CURSOR_EDITOR: &str = "Cursor 扩展与日志";
const VSCODE: &str = "VS Code 缓存";
const CLAUDE_LOGS: &str = "Claude 桌面日志";
const GEMINI: &str = "Gemini 浏览器缓存";
const CATALOG: &str = "Codex 插件目录缓存";
const COMPONENTS: &str = "Codex 组件缓存";
const CODE_GPU: &str = "VS Code 图形缓存";
const CURSOR_GPU: &str = "Cursor 图形缓存";
const CODEX_GPU: &str = "Codex 图形缓存";
const CLAUDE_GPU: &str = "Claude 图形缓存";
const CODEX_ROOT: &str = "Library/Application Support/Codex";
const CLAUDE_ROOT: &str = "Library/Application Support/Claude";
const GEMINI_ROOT: &str = ".gemini/antigravity-browser-profile";
const CATALOG_ROOT: &str = ".codex/cache/remote_plugin_catalog";
const SOURCES: &[&str] = &[
    CODEX,
    CODEX_APP,
    CATALOG,
    COMPONENTS,
    CODEX_GPU,
    CLAUDE,
    CLAUDE_APP,
    CLAUDE_LOGS,
    CLAUDE_GPU,
    CURSOR,
    CURSOR_EDITOR,
    CURSOR_GPU,
    obsolete::CURSOR_EXTENSIONS.source,
    VSCODE,
    obsolete::CODE_EXTENSIONS.source,
    CODE_GPU,
    GEMINI,
    MCP,
];
const DAY: u64 = 86_400;
const UNKNOWN: &str = "缓存格式、归属或文件身份无法核实";
const BUSY: &str = "工具正在使用此目录或无法核实占用";
const LEAVES: [&str; 4] = [
    "Cache",
    "Cache/Cache_Data",
    "Code Cache/js",
    "Code Cache/wasm",
];

#[derive(Clone, Copy, PartialEq)]
enum Format {
    Chromium,
    Dense,
    Vsix,
    Crx,
    PluginCatalog,
    Offline,
    ClaudeLog,
    CursorLog,
}
struct Rule {
    source: &'static str,
    base: &'static str,
    suffix: &'static str,
    format: Format,
}

use Format::*;
const CODE_ROOT: &str = "Library/Application Support/Code";
const CURSOR_ROOT: &str = "Library/Application Support/Cursor";
const fn rule(
    source: &'static str,
    base: &'static str,
    suffix: &'static str,
    format: Format,
) -> Rule {
    Rule {
        source,
        base,
        suffix,
        format,
    }
}

const RULES: &[Rule] = &[
    rule(GEMINI, GEMINI_ROOT, "Default", Chromium),
    rule(GEMINI, GEMINI_ROOT, "component_crx_cache", Crx),
    rule(GEMINI, GEMINI_ROOT, "extensions_crx_cache", Crx),
    rule(COMPONENTS, CODEX_ROOT, "component_crx_cache", Crx),
    rule(COMPONENTS, CODEX_ROOT, "extensions_crx_cache", Crx),
    rule(CATALOG, CATALOG_ROOT, "", PluginCatalog),
    rule(CODEX, "Library/Caches/Codex", "Default", Chromium),
    rule(CODEX, "Library/Caches/Codex", "codex-browser-app", Chromium),
    rule(
        CODEX,
        "Library/Caches/Codex",
        "Default/Partitions/:partition",
        Chromium,
    ),
    rule(CODEX_APP, CODEX_ROOT, "", Chromium),
    rule(
        CLAUDE,
        "Library/Caches/claude-cli-nodejs",
        ":project/:logs",
        ClaudeLog,
    ),
    rule(
        CLAUDE_APP,
        "Library/Application Support/Claude",
        "Cache.noindex/Cache_Data",
        Dense,
    ),
    rule(
        CLAUDE_APP,
        "Library/Application Support/Claude",
        "",
        Chromium,
    ),
    rule(CLAUDE_LOGS, "Library/Logs/Claude", "", CursorLog),
    rule(CURSOR, CURSOR_ROOT, "", Chromium),
    rule(CURSOR, ".local/share/cursor-agent/logs", "", CursorLog),
    rule(VSCODE, CODE_ROOT, "", Chromium),
    rule(
        MCP,
        ".cache/chrome-devtools-mcp/chrome-profile",
        "Default",
        Chromium,
    ),
    rule(
        MCP,
        "Library/Caches/ms-playwright-mcp",
        ":profile/Default",
        Chromium,
    ),
];

const fn editor(source: &'static str, base: &'static str) -> [Rule; 8] {
    [
        rule(source, base, "CachedData/:commit/chrome/js", Dense),
        rule(source, base, "CachedData/:commit/chrome/wasm", Dense),
        rule(source, base, "CachedExtensionVSIXs", Vsix),
        rule(
            source,
            base,
            "WebStorage/:shard/CacheStorage/:bucket",
            Offline,
        ),
        rule(source, base, "logs/:date", CursorLog),
        rule(source, base, "logs/:date/:window", CursorLog),
        rule(source, base, "logs/:date/:window/exthost", CursorLog),
        rule(
            source,
            base,
            "logs/:date/:window/exthost/:extension",
            CursorLog,
        ),
    ]
}
const CODE_RULES: [Rule; 8] = editor(VSCODE, CODE_ROOT);
const CURSOR_RULES: [Rule; 8] = editor(CURSOR_EDITOR, CURSOR_ROOT);

fn rules() -> impl Iterator<Item = &'static Rule> {
    RULES.iter().chain(&CODE_RULES).chain(&CURSOR_RULES)
}

fn extension_id(s: &str) -> bool {
    s.split_once('.').is_some_and(|(publisher, name)| {
        [publisher, name].iter().all(|p| {
            !p.is_empty()
                && p.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c))
        })
    })
}

fn vsix_name(name: &str) -> bool {
    if name.len() > 240 || !name.is_ascii() {
        return false;
    }
    let stem = name.strip_suffix(".vsix").unwrap_or(name);
    if stem.ends_with('-') {
        return false;
    }
    stem.match_indices('-').any(|(i, _)| {
        let (version, platform) = stem[i + 1..]
            .split_once('-')
            .unwrap_or((&stem[i + 1..], ""));
        let mut parts = version.split('.');
        extension_id(&stem[..i])
            && (0..3).all(|_| {
                parts
                    .next()
                    .is_some_and(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()))
            })
            && parts.next().is_none()
            && matches!(platform, "" | "darwin-arm64" | "darwin-x64" | "universal")
    })
}

fn stream(name: &str) -> bool {
    name.split_once('_').is_some_and(|(key, stream)| {
        key.len() == 16 && key.bytes().all(|c| c.is_ascii_hexdigit()) && matches!(stream, "0" | "1")
    })
}
fn component(pattern: &str, name: &str) -> bool {
    if !pattern.starts_with(':') {
        return pattern == name;
    }
    if name.is_empty()
        || name.len() > 240
        || name.starts_with('.')
        || !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_.%".contains(&c))
    {
        return false;
    }
    match pattern {
        ":shard" => name.len() <= 8 && name.bytes().all(|c| c.is_ascii_hexdigit()),
        ":bucket" => name.len() == 36 && Uuid::parse_str(name).is_ok(),
        ":commit" => name.len() == 40 && name.bytes().all(|c| c.is_ascii_hexdigit()),
        ":window" => name
            .strip_prefix("window")
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit())),
        ":extension" => extension_id(name),
        ":date" => {
            name.len() == 15
                && name.as_bytes()[8] == b'T'
                && timestamp(&format!(
                    "{}-{}-{}T{}:{}:{}",
                    &name[..4],
                    &name[4..6],
                    &name[6..8],
                    &name[9..11],
                    &name[11..13],
                    &name[13..]
                ))
        }
        ":project" => true,
        ":partition" => name.starts_with("codex-"),
        ":logs" => name == "errors" || name.starts_with("mcp-logs-"),
        ":profile" => name.starts_with("mcp-"),
        _ => false,
    }
}

impl Rule {
    fn accepts(&self, relative: &str) -> bool {
        let Some(mut tail) = relative
            .strip_prefix(self.base)
            .and_then(|p| p.strip_prefix('/'))
        else {
            return false;
        };
        for part in self.suffix.split('/').filter(|s| !s.is_empty()) {
            let Some((name, rest)) = tail.split_once('/') else {
                return false;
            };
            if !component(part, name) {
                return false;
            }
            tail = rest;
        }
        match self.format {
            Chromium => tail
                .rsplit_once('/')
                .is_some_and(|(leaf, name)| LEAVES.contains(&leaf) && stream(name)),
            Dense => stream(tail),
            Vsix => vsix_name(tail),
            Crx => packages::hex_key(tail, 64),
            PluginCatalog => tail
                .strip_suffix(".json")
                .is_some_and(|k| packages::hex_key(k, 16)),
            Offline => false, // Extension-managed offline content is never a move target.
            ClaudeLog => tail.strip_suffix(".jsonl").is_some_and(log_name),
            CursorLog if self.source == CLAUDE_LOGS => matches!(
                tail,
                "main.log"
                    | "main1.log"
                    | "main2.log"
                    | "main3.log"
                    | "main4.log"
                    | "claude.ai-web.log"
                    | "claude.ai-web1.log"
                    | "mcp.log"
                    | "chrome-native-host.log"
                    | "in-app-browser.log"
                    | "remote-control.log"
                    | "ssh.log"
                    | "swift.log"
                    | "cowork_vm_node.log"
            ),
            CursorLog => tail
                .strip_suffix(".log")
                .is_some_and(|s| component(":project", s)),
        }
    }
}

pub(crate) fn source(name: &str) -> bool {
    SOURCES.contains(&name)
}

// Also called by the macOS platform before descriptor-relative trash and restore.
pub fn tool_cache_path(root: &Path, relative: &str) -> bool {
    std::env::home_dir().as_deref() == Some(root) && rules().any(|r| r.accepts(relative))
}

fn home() -> PResult<PathBuf> {
    let root = std::env::home_dir().ok_or(UNKNOWN)?;
    let meta = root.symlink_metadata().map_err(err)?;
    if !root.is_absolute()
        || root.parent().is_none()
        || root.starts_with("/Volumes")
        || root.canonicalize().map_err(err)? != root
        || !meta.is_dir()
        || meta.uid() != unsafe { libc::geteuid() }
    {
        return Err(UNKNOWN.into());
    }
    Ok(root)
}

// No following a link even to discover a nested profile. Capture directory identities,
// excluding mtimes because an earlier move can change a sibling's parent mtime.
fn chain(root: &Path, path: &Path) -> PResult<Vec<(u64, u32)>> {
    let base = root.symlink_metadata().map_err(err)?;
    let mut dir = root.to_owned();
    let mut result = Vec::new();
    for part in path.strip_prefix(root).map_err(err)? {
        dir.push(part);
        let m = dir.symlink_metadata().map_err(err)?;
        if !m.is_dir()
            || m.dev() != base.dev()
            || m.uid() != base.uid()
            || m.mode() & 0o022 != 0
            || !matches!(dir.join(".git").symlink_metadata(), Err(e) if e.kind()==io::ErrorKind::NotFound)
        {
            return Err(UNKNOWN.into());
        }
        result.push((m.ino(), m.mode()));
    }
    Ok(result)
}

pub(crate) fn sources() -> Vec<Value> {
    let Ok(root) = home() else { return vec![] };
    SOURCES
        .iter()
        .copied()
        .filter_map(|name| {
            if let Some(editor) = obsolete::editor(name) {
                return obsolete::available(&root, editor).then(
                    || json!({"name":name,"path":"仅编辑器明确标记移除且配置未引用的版本目录"}),
                );
            }
            let found = rules().any(|r| {
                if r.source != name {
                    return false;
                }
                let path = root.join(r.base);
                if r.format == Crx {
                    chain(&root, &path.join(r.suffix)).is_ok()
                } else {
                    chain(&root, &path).is_ok()
                }
            });
            if !found && !gpu::available(&root, name) {
                return None;
            }
            let label = match name {
                GEMINI => "Antigravity 浏览器网页、代码、组件与图形缓存",
                CATALOG => "仅远程插件目录快照",
                COMPONENTS => "已下载的浏览器组件包",
                CODE_GPU | CURSOR_GPU | CODEX_GPU | CLAUDE_GPU => "浏览器图形缓存目录",
                CODEX => "网页缓存",
                CODEX_APP => "桌面应用缓存",
                CLAUDE_APP => "桌面应用缓存",
                CLAUDE_LOGS => "Claude 桌面旧日志",
                VSCODE => "网页和编译缓存、扩展安装包、旧日志",
                CURSOR_EDITOR => "编译缓存、扩展安装包、编辑器旧日志",
                CLAUDE => "Claude Code 的旧错误日志和 MCP 日志",
                CURSOR => "Cursor 编辑器缓存和 Agent 旧日志",
                _ => "Chrome DevTools 和 Playwright 的浏览器缓存",
            };
            Some(json!({"name":name,"path":label}))
        })
        .collect()
}

fn timestamp(s: &str) -> bool {
    s.parse::<toml::value::Datetime>()
        .is_ok_and(|v| v.date.is_some_and(|d| d.year >= 2000) && v.time.is_some())
}

fn log_name(s: &str) -> bool {
    if !(19..=32).contains(&s.len()) || !s.is_ascii() || s.as_bytes()[10] != b'T' {
        return false;
    }
    // The CLI replaces colons and the decimal point in its ISO filenames.
    let mut normalized = s.as_bytes().to_vec();
    for (index, separator) in [(13, b':'), (16, b':'), (19, b'.')] {
        if normalized.get(index) == Some(&b'-') {
            normalized[index] = separator;
        }
    }
    timestamp(std::str::from_utf8(&normalized).unwrap())
}

fn log_line(format: Format, bytes: &[u8]) -> bool {
    let Ok(line) = std::str::from_utf8(bytes) else {
        return false;
    };
    match format {
        ClaudeLog => serde_json::from_str::<Value>(line).is_ok_and(|v| {
            v["timestamp"].as_str().is_some_and(timestamp)
                && (v["debug"].is_string() || v["error"].is_string())
        }),
        CursorLog => {
            let Some((time, rest)) = line.split_once(" [") else {
                return false;
            };
            let Some((level, _)) = rest.split_once("] ") else {
                return false;
            };
            timestamp(time)
                && matches!(
                    level.to_ascii_lowercase().as_str(),
                    "trace" | "debug" | "info" | "warn" | "warning" | "error" | "fatal"
                )
        }
        Chromium | Dense | Vsix | Crx | PluginCatalog | Offline => false,
    }
}

// Simple Cache v5 has a 24-byte header, a key and one or two complete stream records.
// Read by offset so the subsequent hash still covers the entire descriptor.
fn chromium(file: &fs::File, size: u64, two_streams: bool) -> PResult<()> {
    use std::os::unix::fs::FileExt;
    let read = |offset| {
        let mut buf = [0u8; 24];
        file.read_exact_at(&mut buf, offset).map_err(err)?;
        Ok::<_, String>(buf)
    };
    let word = |buf: &[u8; 24], offset: usize| {
        u32::from_le_bytes(buf[offset..offset + 4].try_into().unwrap())
    };
    let eof =
        |buf: &[u8; 24]| buf.starts_with(&0xf4fa6f45970d41d8u64.to_le_bytes()) && word(buf, 8) <= 3;
    if size < 49 {
        return Err(UNKNOWN.into());
    }
    let header = read(0)?;
    let key = u64::from(word(&header, 12));
    let last = read(size - 24)?;
    if !header.starts_with(&0xfcfb6d1ba7725c30u64.to_le_bytes())
        || word(&header, 8) != 5
        || key == 0
        || !eof(&last)
    {
        return Err(UNKNOWN.into());
    }
    let digest = if word(&last, 8) & 2 != 0 { 32 } else { 0 };
    let data = u64::from(word(&last, 16));
    if two_streams {
        if size < 72 + key + digest + data || !eof(&read(size - 48 - digest - data)?) {
            return Err(UNKNOWN.into());
        }
    } else if size < 48 + key || digest != 0 || data != 0 {
        return Err(UNKNOWN.into());
    }
    Ok(())
}

// Verify ZIP directory records and local names without extracting or executing extensions.
// Ignore ZIP64, multi-disk archives, comments and unusually large central directories.
fn vsix(file: &fs::File, size: u64) -> PResult<()> {
    use std::os::unix::fs::FileExt;
    let u16_at = |s: &[u8], i: usize| u16::from_le_bytes(s[i..i + 2].try_into().unwrap()) as usize;
    let u32_at = |s: &[u8], i: usize| u32::from_le_bytes(s[i..i + 4].try_into().unwrap()) as u64;
    let mut end = [0; 22];
    file.read_exact_at(&mut end, size.checked_sub(22).ok_or(UNKNOWN)?)
        .map_err(err)?;
    let count = u16_at(&end, 10);
    let offset = u32_at(&end, 16);
    let length = u32_at(&end, 12);
    if u32_at(&end, 0) != 0x06054b50
        || u32_at(&end, 4) != 0
        || count != u16_at(&end, 8)
        || count < 2
        || count >= 65535
        || length > 8 << 20
        || offset + length + 22 != size
        || u16_at(&end, 20) != 0
    {
        return Err(UNKNOWN.into());
    }
    let mut directory = vec![0; length as usize];
    file.read_exact_at(&mut directory, offset).map_err(err)?;
    let mut rest = directory.as_slice();
    let mut found = [false; 2];
    for _ in 0..count {
        if rest.len() < 46 || u32_at(rest, 0) != 0x02014b50 {
            return Err(UNKNOWN.into());
        }
        let len = u16_at(rest, 28);
        let name = rest.get(46..46 + len).ok_or(UNKNOWN)?;
        for (idx, required) in ["extension.vsixmanifest", "extension/package.json"]
            .iter()
            .enumerate()
        {
            if name != required.as_bytes() {
                continue;
            }
            let pos = u32_at(rest, 42);
            let mut local = vec![0; 30 + len];
            file.read_exact_at(&mut local, pos).map_err(err)?;
            if found[idx]
                || u32_at(&local, 0) != 0x04034b50
                || u16_at(&local, 26) != len
                || &local[30..] != name
                || u32_at(rest, 24) == 0
                || pos + local.len() as u64 + u16_at(&local, 28) as u64 + u32_at(rest, 20) > offset
            {
                return Err(UNKNOWN.into());
            }
            found[idx] = true;
        }
        rest = rest
            .get(46 + len + u16_at(rest, 30) + u16_at(rest, 32)..)
            .ok_or(UNKNOWN)?;
    }
    if !rest.is_empty() || found != [true, true] {
        return Err(UNKNOWN.into());
    }
    Ok(())
}

fn ensure_idle(root: &Path, parent: &Path, rule: &Rule, usage: &folder::Usage) -> PResult<()> {
    if !usage.reliable() || usage.inside(parent) {
        return Err(BUSY.into());
    }
    if matches!(rule.format, Chromium | Dense | Vsix | Crx | PluginCatalog)
        || matches!(rule.source, VSCODE | CURSOR_EDITOR)
    {
        ensure_tool_idle(root, rule.base, usage)?;
        if rule.format == PluginCatalog {
            ensure_tool_idle(root, CODEX_ROOT, usage)?;
        }
    }
    Ok(())
}

fn candidate(
    platform: &dyn Platform,
    root: &Path,
    relative: &str,
    rule: &Rule,
    usage: &folder::Usage,
    check: &dyn Fn() -> PResult<()>,
) -> PResult<Target> {
    if !rule.accepts(relative) || root != home()? {
        return Err(UNKNOWN.into());
    }
    let path = root.join(relative);
    let parent = path.parent().ok_or(UNKNOWN)?;
    let dirs = chain(root, parent)?;
    ensure_idle(root, parent, rule, usage)?;
    let owner = root.symlink_metadata().map_err(err)?;
    let (key, mut file, m) = cache::open_checked(platform, &path, &owner, u64::MAX, check)?;
    if m.mode() & 0o133 != 0 || !old(rule, &m) {
        return Err("最近修改或权限异常，保留".into());
    }
    require_plain_data(&path)?;
    let attributes = provenance::cache_attrs(&path, rule.source == GEMINI)?;
    let allocated = platform
        .exclusive_bytes(&path)
        .filter(|&n| n > 0 && n == m.blocks() * 512)
        .ok_or("无法核实独占空间")?;
    let mut hash = Sha256::new();
    let mut buf = vec![0; 64 * 1024];
    let mut remaining = m.len();
    let mut catalog = Vec::new();
    if rule.format == PluginCatalog && remaining > 128 << 20 {
        return Err(UNKNOWN.into());
    }
    if rule.format == Crx {
        packages::crx(&file, remaining)?;
    } else if rule.format == Vsix {
        vsix(&file, m.len())?;
    } else if matches!(rule.format, Chromium | Dense) {
        chromium(&file, m.len(), relative.ends_with("_0"))?;
    }
    let mut line = Vec::new();
    while remaining > 0 {
        check()?;
        let n = remaining.min(buf.len() as u64) as usize;
        file.read_exact(&mut buf[..n]).map_err(err)?;
        hash.update(&buf[..n]);
        if rule.format == PluginCatalog {
            catalog.extend_from_slice(&buf[..n])
        }
        if matches!(rule.format, ClaudeLog | CursorLog) {
            for part in buf[..n].split_inclusive(|b| *b == b'\n') {
                if line.len() + part.len() > 65536 {
                    return Err(UNKNOWN.into());
                }
                line.extend_from_slice(part);
                if part.ends_with(b"\n") {
                    if !log_line(rule.format, &line) {
                        return Err(UNKNOWN.into());
                    }
                    line.clear();
                }
            }
        }
        remaining -= n as u64;
    }
    if (!line.is_empty() && !log_line(rule.format, &line)) || dirs != chain(root, parent)? {
        return Err(UNKNOWN.into());
    }
    let sha256 = format!("{:x}", hash.finalize());
    if (rule.format == Crx && relative.rsplit('/').next() != Some(sha256.as_str()))
        || (rule.format == PluginCatalog && !packages::catalog(&catalog))
    {
        return Err(UNKNOWN.into());
    }
    check()?;
    cache::still_same(platform, &path, &key, &m, m.len())?;
    Ok(Target {
        root: root.into(),
        relative: relative.into(),
        root_key: platform.directory_key(root)?,
        parent_key: platform.directory_key(parent)?,
        identity: FileIdentity {
            key,
            sha256,
            bytes: m.len(),
        },
        manifest: Manifest::Tool {
            directories: dirs,
            attributes,
        },
        allocated,
        change_time: (m.ctime(), m.ctime_nsec()),
        guard: None,
        cache_guard: None,
        folder: None,
    })
}

fn old(rule: &Rule, m: &fs::Metadata) -> bool {
    let age = if matches!(rule.format, Chromium | Dense) {
        DAY
    } else {
        7 * DAY
    };
    m.modified()
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|d| d.as_secs() >= age)
}

pub(super) fn verify_restore(target: &Target) -> PResult<()> {
    if let Manifest::Tool { directories, .. } = &target.manifest {
        if target.root != home()?
            || !tool_cache_path(&target.root, &target.relative)
            || chain(&target.root, target.path().parent().ok_or(UNKNOWN)?)? != *directories
        {
            return Err("恢复目录身份已变化，请检查废纸篓".into());
        }
    }
    Ok(())
}

pub(super) fn verify(
    platform: &dyn Platform,
    target: &Target,
    usage: &folder::Usage,
) -> PResult<()> {
    let rule = rules()
        .find(|r| r.accepts(&target.relative))
        .ok_or(UNKNOWN)?;
    let current = candidate(
        platform,
        &target.root,
        &target.relative,
        rule,
        usage,
        &|| Ok(()),
    )?;
    if current != *target {
        return Err("工具缓存或日志已变化，请重新扫描".into());
    }
    Ok(())
}

pub(super) struct Occupancy {
    sampled: std::time::Instant,
    left: usize,
    usage: folder::Usage,
    closed: bool,
}

pub(super) fn verify_move(
    platform: &dyn Platform,
    batch: &[(String, Target)],
    state: &mut Option<Occupancy>,
) -> PResult<()> {
    let t = &batch[0].1;
    if state
        .as_ref()
        .is_none_or(|s| s.left == 0 || s.sampled.elapsed().as_millis() > 750)
    {
        let paths: Vec<_> = batch
            .iter()
            .take(64)
            .take_while(|(_, t)| matches!(t.manifest, Manifest::Tool { .. }))
            .map(|(_, t)| t.path())
            .collect();
        let usage = folder::Usage::sample()?;
        let closed = inventory::closed_group(&paths).is_ok();
        *state = Some(Occupancy {
            sampled: std::time::Instant::now(),
            left: paths.len(),
            usage,
            closed,
        });
    }
    let current = state.as_mut().ok_or(BUSY)?;
    current.left -= 1;
    verify(platform, t, &current.usage)?;
    // Hashing a large catalog can outlast the occupancy snapshot. An
    // application may have opened its preferences without opening this file.
    let stale = current.sampled.elapsed().as_millis() > 750;
    if stale {
        let rule = rules().find(|r| r.accepts(&t.relative)).ok_or(UNKNOWN)?;
        ensure_idle(
            &t.root,
            t.path().parent().ok_or(UNKNOWN)?,
            rule,
            &folder::Usage::sample()?,
        )?;
    }
    if !current.closed || stale {
        inventory::ensure_closed(&t.path())?;
    }
    Ok(())
}

// Enumerate the entire authorized inventory. A retained file contributes allocated
// bytes to its type but never gets an ID that could authorize a move.
struct Search<'a> {
    root: &'a Path,
    check: &'a dyn Fn() -> PResult<()>,
    partial: bool,
    seen: HashSet<(u64, u64)>,
    files: Vec<(String, &'static Rule, u64, Option<&'static str>)>,
}

impl Search<'_> {
    fn visit(&mut self, rule: &'static Rule, dir: &Path, pattern: &str) -> PResult<()> {
        (self.check)()?;
        if chain(self.root, dir).is_err() {
            if !matches!(dir.symlink_metadata(),Err(e) if e.kind()==io::ErrorKind::NotFound) {
                self.partial = true;
            }
            return Ok(());
        }
        let (part, rest) = pattern.split_once('/').unwrap_or((pattern, ""));
        if !part.is_empty() && !part.starts_with(':') {
            return self.visit(rule, &dir.join(part), rest);
        }
        let Ok(entries) = fs::read_dir(dir) else {
            self.partial = true;
            return Ok(());
        };
        for entry in entries {
            (self.check)()?;
            let Ok(entry) = entry else {
                self.partial = true;
                continue;
            };
            let path = entry.path();
            if !part.is_empty() {
                if entry.file_type().is_ok_and(|t| t.is_dir())
                    && entry
                        .file_name()
                        .to_str()
                        .is_some_and(|n| component(part, n))
                {
                    self.visit(rule, &path, rest)?
                }
                continue;
            }
            let Ok(m) = path.symlink_metadata() else {
                self.partial = true;
                continue;
            };
            if m.is_dir()
                && (matches!(rule.format, Chromium | Dense | Offline | Vsix)
                    || matches!(rule.source, VSCODE | CURSOR_EDITOR))
            {
                // Include non-actionable indexes and VSIX metadata in occupied space.
                if path.components().count() - self.root.components().count() < 48 {
                    self.visit(rule, &path, "")?;
                } else {
                    self.partial = true
                }
                continue;
            }
            if !m.is_file() || !self.seen.insert((m.dev(), m.ino())) {
                continue;
            }
            let Some(relative) = path.strip_prefix(self.root).ok().and_then(Path::to_str) else {
                self.partial = true;
                continue;
            };
            // A single metadata walk also includes unsupported editor formats.
            // Only the exact leaf rules below can authorize a move.
            let rule = if matches!(rule.source, VSCODE | CURSOR_EDITOR)
                && matches!(rule.format, Dense | CursorLog)
            {
                rules()
                    .find(|r| {
                        r.source == rule.source && r.format == rule.format && r.accepts(relative)
                    })
                    .unwrap_or(rule)
            } else {
                rule
            };
            let reason = if rule.format == Offline {
                Some("离线缓存可能包含扩展保存的唯一副本")
            } else if m.nlink() != 1 {
                Some("存在硬链接")
            } else if !rule.accepts(relative) {
                Some("保留索引或未识别的文件")
            } else if m.len() == 0 {
                Some("空文件")
            } else if !old(rule, &m) {
                Some("最近使用或更新过")
            } else {
                None
            };
            self.files
                .push((relative.to_owned(), rule, m.blocks() * 512, reason));
        }
        Ok(())
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn collect(
    platform: &dyn Platform,
    scan: &Value,
    usage: Option<&folder::Usage>,
    selection: &mut ProjectSelection,
    retained: &mut Vec<Value>,
    warnings: &mut Vec<&'static str>,
    check: &dyn Fn() -> PResult<()>,
    progress: &dyn Fn(&str, usize, u64),
) -> PResult<u64> {
    let mut bytes = 0;
    let mut ids: HashSet<_> = selection
        .candidates
        .iter()
        .map(|(_, t)| t.identity.key.clone())
        .collect();
    let folders: Vec<_> = selection
        .candidates
        .iter()
        .filter(|(_, t)| t.is_folder())
        .map(|(_, t)| t.path())
        .collect();
    for &name in SOURCES {
        if !scan["scope"]
            .as_array()
            .is_some_and(|s| s.iter().any(|v| v == name))
        {
            continue;
        }
        let Ok(root) = home() else {
            warnings.push("无法核实工具目录，已保留工具缓存和日志。");
            break;
        };
        progress(name, selection.candidates.len(), bytes);
        if let Some(editor) = obsolete::editor(name) {
            bytes += obsolete::collect(platform, &root, editor, usage, selection, retained, check)?;
            continue;
        }
        bytes += gpu::collect(platform, &root, name, usage, selection, retained, check)?;
        let mut search = Search {
            root: &root,
            check,
            partial: false,
            seen: HashSet::new(),
            files: vec![],
        };
        for rule in rules().filter(|r| r.source == name) {
            let base = root.join(rule.base);
            if rule.format == Chromium {
                for leaf in ["Cache", "Code Cache/js", "Code Cache/wasm"] {
                    search.visit(
                        rule,
                        &base,
                        format!("{}/{}", rule.suffix, leaf).trim_start_matches('/'),
                    )?;
                }
            } else if matches!(name, VSCODE | CURSOR_EDITOR)
                && matches!(rule.format, CursorLog | Dense)
            {
                match rule.suffix {
                    "logs/:date" => search.visit(rule, &base, "logs")?,
                    "CachedData/:commit/chrome/js" => search.visit(rule, &base, "CachedData")?,
                    _ => (),
                }
            } else {
                search.visit(rule, &base, rule.suffix)?;
            }
        }
        for (idx, (relative, rule, allocated, keep)) in search.files.into_iter().enumerate() {
            check()?;
            if idx % 512 == 511 {
                progress(name, selection.candidates.len(), bytes);
            }
            let result = match (keep, usage) {
                (Some(reason), _) => Err(reason.into()),
                (None, None) => Err(BUSY.into()),
                (None, Some(u)) => candidate(platform, &root, &relative, rule, u, check),
            };
            let t = match result {
                Ok(t) => t,
                Err(reason) => {
                    check()?;
                    retained.push(json!({"root":root,"path":relative,"kind":name,"bytes":allocated,"reason":reason}));
                    continue;
                }
            };
            if !ids.insert(t.identity.key.clone())
                || folders.iter().any(|f| t.path().starts_with(f))
            {
                search.partial = true;
                continue;
            }
            let reason = match rule.format {
                Crx => "组件下载包已至少 7 天未修改，核对过格式与内容摘要。可能需要重新下载。",
                PluginCatalog => {
                    "远程插件目录快照已至少 7 天未修改。下次查看插件时可能需要联网刷新。"
                }
                Vsix => "至少 7 天未修改的扩展安装包，不影响已安装扩展。离线重装可能需要此文件。",
                Chromium | Dense => "至少 24 小时未修改。下次使用可能重新下载或编译。",
                _ => "至少 7 天未修改的诊断日志，可能是唯一副本。仍需排查问题时请保留。",
            };
            let row = json!({"id":id(),"root":root,"path":relative,"kind":"工具缓存与日志","tool":name,
                "provenance":"tool-cache-v1","suggested":false,"selectable":true,"bytes":t.allocated,"reason":reason});
            bytes += t.allocated;
            selection.candidates.push((row, t));
        }
        if search.partial {
            warnings.push("部分工具目录无法完整读取，仅统计已核实的占用。");
        }
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editor_targets_are_bounded_by_product_and_artifact_type() {
        for (base, source) in [(CODE_ROOT, VSCODE), (CURSOR_ROOT, CURSOR_EDITOR)] {
            let eligible = |path: &str| {
                rules().any(|r| r.source == source && r.accepts(&format!("{base}/{path}")))
            };
            assert!(eligible(
                "CachedExtensionVSIXs/sample.publisher-1.2.3-darwin-arm64"
            ));
            assert!(eligible(
                "logs/20260105T235959/window1/exthost/example.plugin/debug.log"
            ));
            assert!(eligible(&format!(
                "CachedData/{}/chrome/js/1234567890abcdef_0",
                "a".repeat(40)
            )));
            for path in [
                "User/settings.json",
                "User/workspaceStorage/state.vscdb",
                "logs/20261399T150000/main.log",
                "CachedExtensionVSIXs/notes.zip",
                "CachedExtensionVSIXs/../example.ext-1.2.3",
                "WebStorage/2/CacheStorage/12345678-1234-1234-1234-123456789012/1234567890abcdef_0",
            ] {
                assert!(!eligible(path));
            }
        }
    }

    #[test]
    fn path_rules_cannot_cross_profiles_or_reach_persistent_storage() {
        let root = std::env::home_dir().unwrap();
        let file = "0123456789abcdef_1";
        for parent in [
            "Library/Caches/Codex/Default/Partitions/codex-browser-app/Code Cache/js",
            "Library/Caches/Codex/codex-browser-app/Cache",
            "Library/Caches/ms-playwright-mcp/mcp-chromium-abc/Default/Cache/Cache_Data",
            ".cache/chrome-devtools-mcp/chrome-profile/Default/Code Cache/wasm",
        ] {
            let rel = format!("{parent}/{file}");
            assert!(tool_cache_path(&root, &rel));
            assert!(!tool_cache_path(&root.join("other"), &rel));
        }
        for parent in [
            "Library/Caches/Codex/Default/Partitions/not-codex/Cache",
            "Library/Caches/Codex/Default/Local Storage",
            "Library/Caches/Codex/Default/Cache/..",
            "Library/Application Support/Cursor/User/Cache",
            "Library/Caches/ms-playwright-mcp/mcp-browser/Default/IndexedDB",
            ".claude/cache",
            ".codex/sessions",
        ] {
            assert!(!tool_cache_path(&root, &format!("{parent}/{file}")));
        }
        let logs = "Library/Caches/claude-cli-nodejs/-Users-example/mcp-logs-test";
        assert!(tool_cache_path(
            &root,
            &format!("{logs}/2026-01-20T12-34-56-000Z.jsonl")
        ));
        assert!(!tool_cache_path(
            &root,
            &format!("{logs}/2026-02-31T12-34-56-000Z.jsonl")
        ));
        assert!(!tool_cache_path(&root, &format!("{logs}/notes.jsonl")));
    }

    #[test]
    fn diagnostic_logs_need_valid_times_and_fields() {
        assert!(log_line(
            CursorLog,
            b"2026-10-20T12:34:56.123Z [INFO] message"
        ));
        assert!(!log_line(CursorLog, b"2026-xx-yyTaa:bb:cc [INFO] notes"));
        assert!(!log_line(CursorLog, b"2026-10-20T12:34:56Z personal notes"));
        assert!(log_line(
            ClaudeLog,
            br#"{"timestamp":"2026-10-20T12:34:56Z","debug":"message"}"#
        ));
        assert!(!log_line(
            ClaudeLog,
            br#"{"timestamp":"invalid","debug":"message"}"#
        ));
        assert!(!log_line(
            ClaudeLog,
            br#"{"timestamp":"2026-10-20T12:34:56Z","text":"message"}"#
        ));
    }

    #[test]
    fn receipts_distinguish_graphics_from_extensions_and_accept_old_tools() {
        for (value, expected) in [
            (json!({"directories":[[42,448]]}), "tool"),
            (json!({"parents":[[42,448]]}), "extension"),
            (
                json!({"graphicsParents":[[42,448]],"attributes":"abc"}),
                "graphics",
            ),
        ] {
            let m: Manifest = serde_json::from_value(value).unwrap();
            let kind = match m {
                Manifest::Tool { .. } => "tool",
                Manifest::Extension { .. } => "extension",
                Manifest::Graphics { .. } => "graphics",
                _ => panic!("unexpected receipt"),
            };
            assert_eq!(kind, expected);
        }
    }

    #[test]
    fn existing_project_manifest_round_trips_without_a_new_tag() {
        let old = json!({"key":"dev:ino", "sha256":"digest", "bytes":32});
        let manifest: Manifest = serde_json::from_value(old.clone()).unwrap();
        assert!(matches!(manifest, Manifest::Project(_)));
        assert_eq!(serde_json::to_value(manifest).unwrap(), old);
    }
}
