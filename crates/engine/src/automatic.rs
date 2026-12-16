//! Portable evidence checks. A match alone never grants filesystem access.
//! IPC and journal paths use "/" on every platform.
use serde_json::Value;

pub const NPM: &str = "node_modules/.package-lock.json";
pub const TS_DIRS: [&str; 6] = [
    "",
    "node_modules/.tmp",
    "node_modules/.cache",
    "dist",
    "build",
    ".cache",
];
pub const CARGO_DIRS: [&str; 2] = ["target/debug/deps", "target/release/deps"];

fn token(s: &str, n: usize) -> bool {
    s.len() == n
        && s.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
}
pub fn incremental(path: &str) -> Option<&str> {
    let rest = path.strip_prefix("target/debug/incremental/")?;
    let mut parts = rest.split('/');
    let (name, id) = parts.next()?.rsplit_once('-')?;
    let mut session = parts.next()?.strip_prefix("s-")?.split('-');
    let object = parts.next()?.strip_suffix(".o")?;
    if name.is_empty()
        || name.len() > 96
        || !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
        || !token(id, 13)
        || !token(session.next()?, 10)
        || !token(session.next()?, 7)
        || !token(session.next()?, 25)
        || session.next().is_some()
        || !token(object, 25)
        || parts.next().is_some()
    {
        return None;
    }
    Some(name)
}

pub fn store_copy(path: &str) -> bool {
    let hex = |s: &str, n| {
        s.len() == n
            && s.bytes()
                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
    };
    if let Some(content) = path.strip_prefix(".pnpm-store/v10/files/") {
        return content
            .split_once('/')
            .is_some_and(|(a, b)| hex(a, 2) && hex(b, 126));
    }
    let Some(zip) = path
        .strip_prefix(".yarn/cache/")
        .and_then(|v| v.strip_suffix(".zip"))
    else {
        return false;
    };
    let mut fields = zip.rsplitn(3, '-');
    if !hex(fields.next().unwrap_or(""), 10) || !hex(fields.next().unwrap_or(""), 10) {
        return false;
    }
    fields
        .next()
        .and_then(|s| s.rsplit_once("-npm-"))
        .is_some_and(|(name, version)| {
            !name.is_empty()
                && name.len() <= 150
                && name.as_bytes()[0].is_ascii_alphanumeric()
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
                && version.split('.').count() == 3
                && version
                    .split('.')
                    .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
        })
}

pub fn cache_path(path: &str) -> bool {
    if path == NPM || npm_blob(path) || store_copy(path) || incremental(path).is_some() {
        return true;
    }
    if path.starts_with('/') {
        return false;
    }
    let (dir, file) = path.rsplit_once('/').unwrap_or(("", path));
    if let Some(stem) = file.strip_suffix(".tsbuildinfo") {
        return TS_DIRS.contains(&dir)
            && (stem == "tsconfig"
                || stem.strip_prefix("tsconfig.").is_some_and(|s| {
                    (1..=48).contains(&s.len())
                        && s.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
                }));
    }
    CARGO_DIRS.contains(&dir)
        && file
            .strip_prefix("lib")
            .and_then(|s| s.strip_suffix(".rmeta"))
            .and_then(|s| s.rsplit_once('-'))
            .is_some_and(|(name, hash)| {
                !name.is_empty()
                    && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                    && hash.len() == 16
                    && hash
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            })
}

// npm v3 hidden index must be byte-for-byte recoverable from the visible
// lock, removing just the root package. Never interpret dependency paths.
pub fn npm_index(package: &[u8], lock: &[u8], index: &[u8]) -> Option<()> {
    let manifest: Value = serde_json::from_slice(package).ok()?;
    let mut original: Value = serde_json::from_slice(lock).ok()?;
    let hidden: Value = serde_json::from_slice(index).ok()?;
    let project = original["packages"].as_object_mut()?.remove("")?;
    if original != hidden
        || hidden.as_object()?.len() != 5
        || hidden["lockfileVersion"] != 3
        || hidden["requires"] != true
    {
        return None;
    }
    for field in ["name", "version"] {
        if manifest[field].as_str()?.is_empty()
            || manifest[field] != project[field]
            || project[field] != hidden[field]
        {
            return None;
        }
    }
    for field in [
        "dependencies",
        "devDependencies",
        "optionalDependencies",
        "peerDependencies",
    ] {
        if manifest.get(field) != project.get(field) {
            return None;
        }
    }
    let entries = hidden["packages"].as_object()?;
    if entries.is_empty()
        || entries.iter().any(|(name, v)| {
            !name.starts_with("node_modules/")
                || name
                    .split('/')
                    .any(|s| s.is_empty() || s.starts_with('.') || s.contains(['\\', ':']))
                || v.get("link").is_some()
                || !v["version"].is_string()
                || !v["integrity"]
                    .as_str()
                    .is_some_and(|s| s.starts_with("sha512-"))
        })
    {
        return None;
    }
    let lock = std::str::from_utf8(lock).ok()?;
    let start = lock.find("\n    \"\": {\n")?;
    let rest = lock.get(start..)?;
    let end = rest.find("\n    },\n    \"node_modules/")? + "\n    },".len();
    (index.strip_prefix(&lock.as_bytes()[..start])? == &rest.as_bytes()[end..]).then_some(())
}

pub const NPM_ROOTS: [&str; 2] = [".npm", ".npm-cache"];

pub fn npm_blob(path: &str) -> bool {
    let mut parts = path.split('/');
    let hex = |part: Option<&str>, len| {
        part.is_some_and(|s| {
            s.len() == len
                && s.bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
    };
    parts.next().is_some_and(|p| NPM_ROOTS.contains(&p))
        && parts.next() == Some("_cacache")
        && parts.next() == Some("content-v2")
        && parts.next() == Some("sha512")
        && hex(parts.next(), 2)
        && hex(parts.next(), 2)
        && hex(parts.next(), 124)
        && parts.next().is_none()
}

#[derive(Clone)]
pub struct Tarball {
    pub(crate) source: Origin,
    pub integrity: String,
    pub(crate) digest: String,
}

#[derive(Clone)]
pub(crate) enum Origin {
    File(String),
    Registry(String),
}

impl Tarball {
    fn new(source: Origin, integrity: &str) -> Option<Self> {
        use base64::prelude::*;
        let encoded = integrity.strip_prefix("sha512-")?;
        if encoded.len() != 88 {
            return None;
        }
        let raw: [u8; 64] = BASE64_STANDARD.decode(encoded).ok()?.try_into().ok()?;
        let digest = raw.iter().map(|b| format!("{b:02x}")).collect();
        Some(Self {
            source,
            integrity: integrity.into(),
            digest,
        })
    }

    pub fn content(&self, dir: &str) -> String {
        let h = &self.digest;
        format!(
            "{dir}/_cacache/content-v2/sha512/{}/{}/{}",
            &h[..2],
            &h[2..4],
            &h[4..]
        )
    }
    pub fn key(&self) -> String {
        match &self.source {
            Origin::File(file) => format!("pacote:tarball:file:{file}"),
            Origin::Registry(url) => format!("make-fetch-happen:request-cache:{url}"),
        }
    }
    pub fn index(&self, dir: &str) -> String {
        use sha2::{Digest, Sha256};
        let h = format!("{:x}", Sha256::digest(self.key()));
        format!(
            "{dir}/_cacache/index-v5/{}/{}/{}",
            &h[..2],
            &h[2..4],
            &h[4..]
        )
    }
}

// A lockfile is untrusted. Only a literal, single-component tarball name
// can refer to a source. No resolution of registry URLs, aliases or paths.
pub fn locked_tarballs(package: &[u8], lock: &[u8]) -> Option<Vec<Tarball>> {
    let manifest: Value = serde_json::from_slice(package).ok()?;
    let lock: Value = serde_json::from_slice(lock).ok()?;
    let packages = lock["packages"].as_object()?;
    let project = packages.get("")?;
    if lock["lockfileVersion"] != 3 || lock["requires"] != true {
        return None;
    }
    for field in ["name", "version"] {
        if manifest[field].as_str()?.is_empty()
            || manifest[field] != project[field]
            || lock[field] != project[field]
        {
            return None;
        }
    }
    let mut results = Vec::new();
    for group in ["dependencies", "devDependencies"] {
        if project.get(group) != manifest.get(group) {
            return None;
        }
        let Some(deps) = manifest.get(group) else {
            continue;
        };
        for (name, spec) in deps.as_object()? {
            let Some(file) = spec.as_str()?.strip_prefix("file:") else {
                continue;
            };
            if file.len() > 180
                || !file.ends_with(".tgz")
                || !file
                    .as_bytes()
                    .first()
                    .is_some_and(u8::is_ascii_alphanumeric)
                || !file
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
            {
                continue;
            }
            let Some(entry) = packages.get(&format!("node_modules/{name}")) else {
                continue;
            };
            if entry["resolved"] != *spec || entry.get("link").is_some() {
                continue;
            }
            let integrity = entry["integrity"].as_str()?;
            results.push(Tarball::new(Origin::File(file.into()), integrity)?);
            if results.len() > 128 {
                return None;
            }
        }
    }
    if packages.len() > 4096
        || ["optionalDependencies", "peerDependencies"]
            .iter()
            .any(|group| project.get(*group) != manifest.get(*group))
    {
        return None;
    }
    // URLs identify an index key only. Neither package paths nor URLs
    // from the lockfile are ever opened as a filesystem path or fetched.
    // Unreachable leftovers in packages are not evidence of a live reference.
    // A bad or overly complex graph must not disqualify independent file: proofs.
    if let Some(reachable) = registry_dependencies(packages) {
        results.extend(reachable);
    }
    Some(results)
}

fn registry_dependencies(packages: &serde_json::Map<String, Value>) -> Option<Vec<Tarball>> {
    use std::collections::{HashSet, VecDeque};
    let mut queue = VecDeque::from([""]);
    let mut seen = HashSet::new();
    let mut entries = Vec::new();
    let mut edges = 0;
    while let Some(parent) = queue.pop_front() {
        let record = packages.get(parent)?;
        for group in [
            "dependencies",
            "optionalDependencies",
            "peerDependencies",
            "devDependencies",
        ] {
            if !parent.is_empty() && group == "devDependencies" {
                continue;
            }
            let Some(deps) = record.get(group) else {
                continue;
            };
            for (name, spec) in deps.as_object()? {
                edges += 1;
                if edges > 16384 {
                    return None;
                }
                if name.len() > 214
                    || name.contains("/node_modules/")
                    || spec.as_str()?.contains([':', '/', '\\'])
                {
                    continue;
                }
                // Resolve lock keys, never filesystem paths. Do not bypass
                // an unsupported nearer installation by using an ancestor.
                let mut cursor = parent;
                loop {
                    let key = if cursor.is_empty() {
                        format!("node_modules/{name}")
                    } else {
                        format!("{cursor}/node_modules/{name}")
                    };
                    if key.len() > 2048 {
                        return None;
                    }
                    if let Some((path, dependency)) = packages.get_key_value(&key) {
                        if !seen.insert(path.as_str()) {
                            break;
                        }
                        let Some(url) = registry_url(path, dependency) else {
                            break;
                        };
                        let Some(item) = dependency["integrity"]
                            .as_str()
                            .and_then(|i| Tarball::new(Origin::Registry(url), i))
                        else {
                            break;
                        };
                        entries.push(item);
                        queue.push_back(path.as_str());
                        break;
                    }
                    if cursor.is_empty() {
                        break;
                    }
                    cursor = cursor
                        .rsplit_once("/node_modules/")
                        .map_or("", |(outer, _)| outer);
                }
            }
        }
    }
    Some(entries)
}

fn registry_url(path: &str, record: &Value) -> Option<String> {
    if record.get("link").is_some() || record.get("inBundle").is_some() {
        return None;
    }
    let safe = |s: &str| {
        !s.is_empty()
            && s.len() <= 214
            && s.as_bytes()[0].is_ascii_alphanumeric()
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    };
    let mut last = None;
    for label in path.strip_prefix("node_modules/")?.split("/node_modules/") {
        let name = if let Some(scoped) = label.strip_prefix('@') {
            let (scope, name) = scoped.split_once('/')?;
            if !safe(scope) {
                return None;
            }
            name
        } else {
            label
        };
        if !safe(name) {
            return None;
        }
        last = Some((label, name));
    }
    let (label, name) = last?;
    let version = record["version"].as_str()?;
    if !safe(version) || !version.as_bytes()[0].is_ascii_digit() {
        return None;
    }
    let url = format!("https://registry.npmjs.org/{label}/-/{name}-{version}.tgz");
    (record["resolved"] == url).then_some(url)
}

// Darwin BSD ar, followed by a 64-bit Mach-O object. Accept only rustc's
// single-section first segment. Do not search arbitrary bytes for a match.
// Only the bounded leading bytes are loaded. The caller hashes the returned
// range as it streams the full archive, including the rest of the section.
pub fn rust_metadata_range(archive: &[u8], total: usize) -> Option<std::ops::Range<usize>> {
    fn decimal(bytes: &[u8]) -> Option<usize> {
        std::str::from_utf8(bytes).ok()?.trim_end().parse().ok()
    }
    fn word(bytes: &[u8], i: usize) -> Option<usize> {
        Some(u32::from_le_bytes(bytes.get(i..i + 4)?.try_into().ok()?) as usize)
    }
    let mut ar = archive.strip_prefix(b"!<arch>\n")?;
    // The symbol table may precede lib.rmeta.
    for _ in 0..2 {
        let header = ar.get(..60)?;
        if header.get(58..)? != b"\x60\n" {
            return None;
        }
        let n = decimal(header.get(..16)?.strip_prefix(b"#1/")?)?;
        let size = decimal(&header[48..58])?;
        let body = ar.get(60..)?;
        let start = archive.len() - body.len();
        let end = start.checked_add(size)?;
        if end > total {
            return None;
        }
        let member = &body[..body.len().min(size)];
        let name = std::str::from_utf8(member.get(..n)?)
            .ok()?
            .trim_end_matches('\0');
        if name == "lib.rmeta" {
            let obj = member.get(n..)?;
            if word(obj, 0)? != 0xfeedfacf
                || word(obj, 12)? != 1
                || word(obj, 16)? == 0
                || word(obj, 32)? != 0x19
                || word(obj, 36)? != 152
                || word(obj, 96)? != 1
            {
                return None;
            }
            let section = obj.get(104..184)?;
            if &section[..16] != b".rmeta\0\0\0\0\0\0\0\0\0\0"
                || &section[16..32] != b"__DWARF\0\0\0\0\0\0\0\0\0"
            {
                return None;
            }
            let offset = word(section, 48)?;
            let len = usize::try_from(u64::from_le_bytes(section[40..48].try_into().ok()?)).ok()?;
            if offset != 32usize.checked_add(word(obj, 20)?)? || offset < 184 || len < 128 {
                return None;
            }
            let data = start.checked_add(n)?.checked_add(offset)?;
            let stop = data.checked_add(len)?;
            return (stop <= end && archive.get(data..)?.starts_with(b"rust\0\0\0"))
                .then_some(data..stop);
        }
        if !name.starts_with("__.SYMDEF") {
            return None;
        }
        ar = body.get(size + size % 2..)?;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_portable_paths() {
        for path in [
            NPM,
            "dist/tsconfig.lib.tsbuildinfo",
            "node_modules/.cache/tsconfig.web-2.tsbuildinfo",
            "target/debug/deps/libfoo_2-0123456789abcdef.rmeta",
        ] {
            assert!(cache_path(path), "{path}");
        }
        for path in [
            "../tsconfig.tsbuildinfo",
            "/tsconfig.tsbuildinfo",
            "C:/tsconfig.tsbuildinfo",
            "node_modules\\.package-lock.json",
            "dist//tsconfig.tsbuildinfo",
            "tsconfig..tsbuildinfo",
            "tsconfig.tsbuildinfo:stream",
            "target/debug/deps/libfoo-123.rmeta",
            "target/debug/deps/libfoo-0123456789abcdef.rlib",
        ] {
            assert!(!cache_path(path), "{path}");
        }
    }
    #[test]
    fn npm_paths_have_exact_digest_shape() {
        let valid = format!(".npm/_cacache/content-v2/sha512/a0/fe/{}", "f".repeat(124));
        assert!(cache_path(&valid));
        assert!(cache_path(&valid.replace(".npm/", ".npm-cache/")));
        for bad in [
            valid.replace("a0", ".."),
            valid.replace("a0", "AB"),
            valid.replace("a0", "a"),
            format!("{valid}:data"),
            format!("{valid}/x"),
            format!("C:/{valid}"),
            valid.replace('/', "\\"),
        ] {
            assert!(!cache_path(&bad));
        }
    }

    #[test]
    fn reachable_dependency_graph_skips_orphans_and_breaks_cycles() {
        let mut packages = serde_json::Map::new();
        packages.insert("".into(), serde_json::json!({"dependencies":{"a":"1.0.0"}}));
        for (path, name, next) in [
            ("node_modules/a", "a", "b"),
            ("node_modules/a/node_modules/b", "b", "c"),
            ("node_modules/b", "b", "unused"),
            ("node_modules/c", "c", "a"),
            ("node_modules/unused", "unused", "a"),
        ] {
            packages.insert(
                path.into(),
                serde_json::json!({
                    "version":"1.0.0","dependencies":{(next):"1.0.0"},
                    "resolved":format!("https://registry.npmjs.org/{name}/-/{name}-1.0.0.tgz"),
                    "integrity":format!("sha512-{}==","A".repeat(86))
                }),
            );
        }
        let list = registry_dependencies(&packages).unwrap();
        assert_eq!(list.len(), 3);
        assert!(list[2].key().ends_with("/c-1.0.0.tgz"));
        packages.insert("".into(), serde_json::json!({}));
        assert!(registry_dependencies(&packages).unwrap().is_empty());
    }

    #[test]
    fn scoped_transitive_registry_keys_are_not_paths() {
        let url = "https://registry.npmjs.org/@scope/pkg/-/pkg-1.2.3.tgz";
        let mut item = serde_json::json!({"version":"1.2.3","resolved":url});
        let path = "node_modules/parent/node_modules/@scope/pkg";
        assert_eq!(registry_url(path, &item).as_deref(), Some(url));
        for bad in [
            "node_modules/../node_modules/@scope/pkg",
            "C:/node_modules/@scope/pkg",
            "node_modules/x:stream",
            "node_modules/@scope/pkg/..",
        ] {
            assert!(registry_url(bad, &item).is_none());
        }
        for bad in [
            format!("{url}?a"),
            url.replace("org/", "org.evil/"),
            url.replace("https", "http"),
            url.replace("pkg-", "alias-"),
        ] {
            item["resolved"] = Value::String(bad);
            assert!(registry_url(path, &item).is_none());
        }
    }
    #[test]
    fn corrupt_archive_lengths_do_not_panic() {
        for n in ["-1", "9999999999", "0", "1"] {
            let input = format!("!<arch>\n{:<48}{:<10}\x60\nx", "#1/9999999", n);
            assert_eq!(rust_metadata_range(input.as_bytes(), input.len()), None);
        }
    }

    #[test]
    fn copies_cannot_address_global_files_or_alternate_streams() {
        for path in [
            format!(".pnpm-store/v10/files/aa/{}", "a".repeat(126)),
            ".yarn/cache/kit-npm-1.0.0-0123456789-abcdef0123.zip".into(),
            format!(
                "target/debug/incremental/kit-0123456789abc/s-0123456789-abcdefg-{0}/{0}.o",
                "x".repeat(25)
            ),
        ] {
            assert!(cache_path(&path));
            for bad in [
                format!("../{path}"),
                format!("C:/{path}"),
                format!("{path}:data"),
                path.replace('/', "\\"),
                path[1..].into(),
            ] {
                assert!(!cache_path(&bad));
            }
        }
        assert!(!store_copy(&format!(
            "Library/pnpm/store/v10/files/aa/{}",
            "a".repeat(126)
        )));
        assert!(!store_copy(
            ".yarn/berry/cache/kit-npm-1.0.0-0123456789-10c0.zip"
        ));
    }
}
