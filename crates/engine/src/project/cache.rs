//! A cache is actionable only if its compiler config, format and input agree.
use super::*;
use crate::automatic;
pub(super) mod incremental;
pub(super) mod large;
pub(super) mod shared;
pub(super) mod stores;
use std::os::unix::fs::MetadataExt;

pub(super) const REASON: &str =
    "已核对编译配置、缓存格式和源码指纹。可重新生成，下次编译可能稍慢。";
const UNKNOWN: &str = "无法核实编译缓存的格式、配置或来源，保留原文件";
pub(super) const TEMP: &str = "node_modules/.tmp";

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Guard {
    pub(super) sources: Vec<FileIdentity>,
    pub(super) registry: bool,
    directories: Vec<(String, DirectoryAccess)>,
}

fn digest(value: &Value) -> bool {
    value
        .as_str()
        .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn file_info(info: &Value) -> bool {
    digest(info)
        || (digest(&info["version"])
            && info.as_object().is_some_and(|obj| {
                obj.iter().all(|(key, v)| match key.as_str() {
                    "version" => digest(v),
                    "signature" => digest(v) || v == false,
                    "impliedFormat" => v.is_u64(),
                    "affectsGlobalScope" => v.is_boolean(),
                    _ => false,
                })
            }))
}

fn indexes(v: &Value, size: usize) -> bool {
    v.as_array().is_some_and(|items| {
        items.iter().all(|item| {
            let index = |n: &Value| n.as_u64().is_some_and(|n| n > 0 && n <= size as u64);
            index(item)
                || item
                    .as_array()
                    .is_some_and(|a| !a.is_empty() && a.iter().all(index))
        })
    })
}

const MAX_INPUTS: usize = 128;

// TypeScript stores sorted 1-based IDs, compressing runs of three or more
// consecutive roots into inclusive pairs. Reject overlaps before expanding.
fn root_indexes(roots: &Value, size: usize) -> Option<Vec<usize>> {
    let mut previous = 0;
    let mut indexes = Vec::new();
    for item in roots.as_array()? {
        let (first, last) = if let Some(id) = item.as_u64() {
            (id, id)
        } else {
            let [start, end] = item.as_array()?.as_slice() else {
                return None;
            };
            let (start, end) = (start.as_u64()?, end.as_u64()?);
            if end.checked_sub(start)? < 2 {
                return None;
            }
            (start, end)
        };
        if first <= previous
            || last > size as u64
            || last - first >= (MAX_INPUTS - indexes.len()) as u64
        {
            return None;
        }
        indexes.extend(first as usize - 1..last as usize);
        previous = last;
    }
    (!indexes.is_empty()).then_some(indexes)
}

// Only declared project roots are read. Non-root records may point to
// external libraries and must not expand the authorized file set.
fn source_proofs<'a>(
    build: &'a Value,
    filename: &str,
    prefix: &str,
    config: &Value,
) -> Option<Vec<(&'a str, &'a str)>> {
    let names = build["fileNames"].as_array()?;
    let info = build["fileInfos"].as_array()?;
    let [major, _, _] = inventory::version(build["version"].as_str()?)?;
    if !(5..=6).contains(&major)
        || names.len() != info.len()
        || !info.iter().all(file_info)
        || !names.iter().all(|v| {
            v.as_str().is_some_and(|s| {
                s.len() < 4096
                    && (s.starts_with("./") || s.starts_with("../"))
                    && !s.contains('\\')
                    && !s.chars().any(char::is_control)
                    && [
                        ".ts", ".tsx", ".mts", ".cts", ".js", ".jsx", ".mjs", ".cjs", ".json",
                    ]
                    .iter()
                    .any(|suffix| s.ends_with(suffix))
            })
        })
    {
        return None;
    }
    for (key, value) in build.as_object()? {
        match key.as_str() {
            "version" | "fileNames" | "fileInfos" | "root" => (),
            "affectedFilesPendingEmit" | "fileIdsList" | "referencedMap"
                if indexes(value, names.len()) =>
            {
                ()
            }
            "options"
                if value.as_object()?.iter().all(|(k, v)| match k.as_str() {
                    "outDir" => v == "./" && config["compilerOptions"]["outDir"].is_string(),
                    "tsBuildInfoFile" => v
                        .as_str()
                        .is_some_and(|v| v.strip_prefix("./").unwrap_or(v) == filename),
                    "target"
                    | "module"
                    | "jsx"
                    | "moduleResolution"
                    | "newLine"
                    | "importsNotUsedAsValues" => v.is_u64(),
                    "composite"
                    | "strict"
                    | "declaration"
                    | "declarationMap"
                    | "sourceMap"
                    | "inlineSources"
                    | "inlineSourceMap"
                    | "removeComments"
                    | "noEmitOnError"
                    | "noImplicitAny"
                    | "strictNullChecks"
                    | "skipLibCheck"
                    | "allowJs"
                    | "checkJs"
                    | "esModuleInterop"
                    | "importHelpers"
                    | "isolatedModules"
                    | "useDefineForClassFields"
                    | "alwaysStrict"
                    | "emitDeclarationOnly"
                    | "preserveConstEnums"
                    | "noUncheckedIndexedAccess"
                    | "noUnusedLocals"
                    | "noUnusedParameters" => v.is_boolean(),
                    _ => false,
                }) =>
            {
                ()
            }
            _ => return None,
        }
    }
    let indexes = root_indexes(&build["root"], names.len())?;
    let mut proofs = Vec::with_capacity(indexes.len());
    for idx in indexes {
        let name = names.get(idx)?.as_str()?;
        let relative = name.strip_prefix(prefix)?;
        let javascript = config["compilerOptions"]["allowJs"] == true
            && build["options"]["allowJs"] == true
            && [".js", ".jsx", ".mjs", ".cjs"]
                .iter()
                .any(|suffix| relative.ends_with(suffix));
        if !javascript
            && ![".tsx", ".ts", ".cts", ".mts"]
                .iter()
                .any(|suffix| relative.ends_with(suffix))
            || relative.split('/').any(|c| {
                c.is_empty()
                    || c.starts_with('.')
                    || c.contains('\\')
                    || ["node_modules", "bower_components", "jspm_packages"]
                        .iter()
                        .any(|d| c.eq_ignore_ascii_case(d))
            })
        {
            return None;
        }
        let file = info.get(idx)?;
        proofs.push((
            relative,
            file.as_str().or_else(|| file["version"].as_str())?,
        ));
    }
    matches_inputs(config, &proofs).then_some(proofs)
}

// Scope is a predicate on declared roots. Never enumerate glob matches or
// follow a config path into another directory to find more sources.
fn matches_inputs(config: &Value, proofs: &[(&str, &str)]) -> bool {
    if let Some(files) = config.get("files") {
        let Some(files) = files.as_array() else {
            return false;
        };
        let mut names: HashSet<_> = proofs.iter().map(|(name, _)| *name).collect();
        return config.get("include").is_none()
            && names.len() == proofs.len()
            && files.len() == names.len()
            && files.iter().all(|value| {
                value
                    .as_str()
                    .is_some_and(|s| names.remove(s.strip_prefix("./").unwrap_or(s)))
            });
    }
    // TypeScript implicitly excludes these output directories during discovery.
    if ["outDir", "declarationDir"]
        .iter()
        .any(|key| config["compilerOptions"].get(*key).is_some())
    {
        return false;
    }
    let Some(include) = config.get("include") else {
        return true;
    };
    let Some(globs) = include.as_array() else {
        return false;
    };
    if !(1..=MAX_INPUTS).contains(&globs.len()) {
        return false;
    }
    let mut dirs = Vec::new();
    for pattern in globs {
        let Some(s) = pattern.as_str() else {
            return false;
        };
        let s = s.strip_prefix("./").unwrap_or(s);
        if s == "**/*" {
            dirs.push("");
            continue;
        }
        let dir = s.strip_suffix("/**/*").unwrap_or(s);
        if dir.split('/').any(|c| {
            c.is_empty()
                || !c
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        }) {
            return false;
        }
        dirs.push(dir);
    }
    proofs.iter().all(|(name, _)| {
        dirs.iter()
            .any(|dir| dir.is_empty() || name.strip_prefix(dir).is_some_and(|s| s.starts_with('/')))
    })
}

fn matches_config(config: &Value, relative: &str, nested: bool) -> bool {
    let Some(opts) = config["compilerOptions"].as_object() else {
        return false;
    };
    if ["extends", "exclude", "references"]
        .iter()
        .any(|key| config.get(*key).is_some())
        || !(opts.get("incremental") == Some(&Value::Bool(true))
            || (opts.get("composite") == Some(&Value::Bool(true))
                && !opts.contains_key("incremental")))
    {
        return false;
    }
    // tsc without rootDir/outFile places the incremental index in outDir.
    // Require explicitly listed inputs, and check the emitted relative path too.
    if let Some(dir) = opts.get("outDir") {
        return nested
            && config["files"].is_array()
            && ![
                "rootDir",
                "out",
                "outFile",
                "tsBuildInfoFile",
                "declarationDir",
            ]
            .iter()
            .any(|k| opts.contains_key(*k))
            && dir.as_str().is_some_and(|s| {
                relative.rsplit_once('/').is_some_and(|(parent, _)| {
                    s.strip_prefix("./").unwrap_or(s).trim_end_matches('/') == parent
                })
            });
    }
    match opts.get("tsBuildInfoFile") {
        Some(file) => file
            .as_str()
            .is_some_and(|s| s.strip_prefix("./").unwrap_or(s) == relative),
        None => {
            !nested
                && !["outDir", "outFile", "out"]
                    .iter()
                    .any(|k| opts.contains_key(*k))
        }
    }
}

pub(super) fn open_checked(
    platform: &dyn Platform,
    path: &Path,
    owner: &fs::Metadata,
    limit: u64,
    check: &dyn Fn() -> PResult<()>,
) -> PResult<(String, fs::File, fs::Metadata)> {
    check()?;
    let m = path.symlink_metadata().map_err(|_| UNKNOWN)?;
    if !m.is_file()
        || m.nlink() != 1
        || m.dev() != owner.dev()
        || m.uid() != owner.uid()
        || m.len() == 0
        || m.len() > limit
        || path.canonicalize().map_err(err)? != path
    {
        return Err(UNKNOWN.into());
    }
    #[cfg(target_os = "macos")]
    {
        use std::os::macos::fs::MetadataExt as _;
        if m.st_flags() & 0x4000_0000 != 0 {
            return Err("尚未下载的 iCloud 文件，已跳过".into());
        }
    }
    let key = platform.file_key(path)?;
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // Darwin sys/fcntl.h. Refuse links anywhere along the path even
        // if a directory is swapped between validation and open.
        const O_NOFOLLOW_ANY: i32 = 0x20000000;
        const O_NONBLOCK: i32 = 0x4;
        options.custom_flags(O_NOFOLLOW_ANY | O_NONBLOCK);
    }
    let file = options.open(path).map_err(err)?;
    let opened = file.metadata().map_err(err)?;
    if (opened.dev(), opened.ino()) != (m.dev(), m.ino()) {
        return Err(UNKNOWN.into());
    }
    Ok((key, file, m))
}

pub(super) fn still_same(
    platform: &dyn Platform,
    path: &Path,
    key: &str,
    m: &fs::Metadata,
    bytes: u64,
) -> PResult<()> {
    let after = path.symlink_metadata().map_err(err)?;
    if bytes != m.len()
        || !after.is_file()
        || after.nlink() != 1
        || after.len() != m.len()
        || platform.file_key(path)? != key
        || (m.ctime(), m.ctime_nsec()) != (after.ctime(), after.ctime_nsec())
    {
        return Err(UNKNOWN.into());
    }
    Ok(())
}

fn read(
    platform: &dyn Platform,
    path: &Path,
    owner: &fs::Metadata,
    limit: u64,
    check: &dyn Fn() -> PResult<()>,
) -> PResult<(FileIdentity, Vec<u8>, fs::Metadata)> {
    let (key, file, m) = open_checked(platform, path, owner, limit, check)?;
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes).map_err(err)?;
    still_same(platform, path, &key, &m, bytes.len() as u64)?;
    let identity = FileIdentity {
        key,
        sha256: format!("{:x}", Sha256::digest(&bytes)),
        bytes: m.len(),
    };
    Ok((identity, bytes, m))
}

type Evidence = (FileIdentity, Vec<FileIdentity>);

fn typescript(
    platform: &dyn Platform,
    root: &Path,
    relative: &str,
    base: &fs::Metadata,
    data: &[u8],
    check: &dyn Fn() -> PResult<()>,
) -> PResult<Evidence> {
    let name = relative.rsplit('/').next().ok_or(UNKNOWN)?;
    let stem = name.strip_suffix(".tsbuildinfo").ok_or(UNKNOWN)?;
    let prefix = match relative.matches('/').count() {
        0 => "./",
        1 => "../",
        2 => "../../",
        _ => return Err(UNKNOWN.into()),
    };
    let (manifest, config, _) = read(
        platform,
        &root.join(format!("{stem}.json")),
        base,
        1024 * 1024,
        check,
    )?;
    let config: Value = serde_json::from_slice(&config).map_err(|_| UNKNOWN)?;
    if !matches_config(&config, relative, prefix != "./") {
        return Err(UNKNOWN.into());
    }
    let build: Value = serde_json::from_slice(data).map_err(|_| UNKNOWN)?;
    if config["compilerOptions"].get("outDir").is_some()
        && (build["options"]["outDir"] != "./" || build["options"].get("tsBuildInfoFile").is_some())
    {
        return Err(UNKNOWN.into());
    }
    // tsc emits a compact JSON object. Reject duplicate fields that a
    // normal JSON parser would silently overwrite.
    if serde_json::to_vec(&build).map_err(err)?.len() != data.len() {
        return Err(UNKNOWN.into());
    }
    let inputs = source_proofs(&build, name, prefix, &config).ok_or(UNKNOWN)?;
    let mut sources = Vec::with_capacity(inputs.len());
    let mut budget = 8 * 1024 * 1024;
    for (input, hash) in inputs {
        check()?;
        let mut parent_input = root.to_owned();
        for (index, component) in Path::new(input).parent().ok_or(UNKNOWN)?.iter().enumerate() {
            parent_input.push(component);
            if index >= 16
                || !parent_input
                    .symlink_metadata()
                    .is_ok_and(|m| m.is_dir() && m.dev() == base.dev() && m.uid() == base.uid())
                || !matches!(parent_input.join(".git").symlink_metadata(),Err(e) if e.kind()==std::io::ErrorKind::NotFound)
            {
                return Err(UNKNOWN.into());
            }
        }
        let (source, _, _) = read(
            platform,
            &root.join(input),
            base,
            std::cmp::min(4 * 1024 * 1024, budget),
            check,
        )?;
        if source.sha256 != hash
            || sources
                .iter()
                .any(|prior: &FileIdentity| prior.key == source.key)
        {
            return Err(UNKNOWN.into());
        }
        budget -= source.bytes;
        sources.push(source);
    }
    Ok((manifest, sources))
}

fn cargo_evidence(
    platform: &dyn Platform,
    root: &Path,
    path: &Path,
    base: &fs::Metadata,
    identity: &FileIdentity,
    check: &dyn Fn() -> PResult<()>,
    memo: &mut large::Memo,
    role: large::Role,
) -> PResult<Evidence> {
    let (manifest, config, _) = read(platform, &root.join("Cargo.toml"), base, 1024 * 1024, check)?;
    #[cfg(target_os = "macos")]
    {
        let parsed: toml::Value =
            toml::from_str(std::str::from_utf8(&config).map_err(err)?).map_err(|_| UNKNOWN)?;
        if !["package", "workspace"]
            .iter()
            .any(|k| parsed.get(*k).is_some_and(toml::Value::is_table))
        {
            return Err(UNKNOWN.into());
        }
    }
    let (tag, marker, _) = read(
        platform,
        &root.join("target/CACHEDIR.TAG"),
        base,
        4096,
        check,
    )?;
    if !marker.starts_with(b"Signature: 8a477f597d28d172789f06886806bc55\n# This file is a cache directory tag created by cargo.") {
        return Err(UNKNOWN.into());
    }
    let lib = path.with_extension("rlib");
    let dep = path
        .file_stem()
        .and_then(|s| s.to_str())
        .and_then(|s| s.strip_prefix("lib"))
        .ok_or(UNKNOWN)?;
    let (deps, rules, _) = read(
        platform,
        &path.with_file_name(format!("{dep}.d")),
        base,
        1024 * 1024,
        check,
    )?;
    let rules = std::str::from_utf8(&rules).map_err(|_| UNKNOWN)?;
    for output in [path, &lib] {
        let prefix = format!("{}: ", output.to_str().ok_or(UNKNOWN)?);
        if !rules
            .lines()
            .any(|line| line.starts_with(&prefix) && line.len() > prefix.len())
        {
            return Err(UNKNOWN.into());
        }
    }
    let library = large::stream(memo, platform, &lib, base, role, check)?;
    if library.digest != identity.sha256 {
        return Err(UNKNOWN.into());
    }
    Ok((manifest, vec![tag, deps, library.identity]))
}

pub(super) fn candidate(
    platform: &dyn Platform,
    root: &Path,
    relative: &str,
    check: &dyn Fn() -> PResult<()>,
    scan: Option<(&folder::Usage, &mut shared::Scan)>,
) -> PResult<Target> {
    if !automatic::cache_path(relative) {
        return Err(UNKNOWN.into());
    }
    let path = root.join(relative);
    let cargo = relative.ends_with(".rmeta");
    let npm = relative == automatic::NPM;
    let blob = automatic::npm_blob(relative);
    let store = automatic::store_copy(relative);
    let object = automatic::incremental(relative).is_some();
    let base = root.symlink_metadata().map_err(err)?;
    if root.starts_with("/Volumes")
        || !std::env::home_dir()
            .and_then(|p| p.metadata().ok())
            .is_some_and(|m| m.uid() == base.uid() && m.dev() == base.dev())
    {
        return Err(UNKNOWN.into());
    }
    let parent = path.parent().ok_or(UNKNOWN)?;
    let directories = || -> PResult<Vec<_>> {
        let mut paths = vec![root.to_owned(), root.join(".git")];
        let mut cursor = root.to_owned();
        for name in parent.strip_prefix(root).map_err(err)? {
            cursor.push(name);
            paths.push(cursor.clone());
        }
        let mut keys = Vec::new();
        for p in paths {
            let m = p.symlink_metadata().map_err(err)?;
            if !m.is_dir() || m.dev() != base.dev() || m.uid() != base.uid() {
                return Err(UNKNOWN.into());
            }
            if p != root
                && p != root.join(".git")
                && !matches!(p.join(".git").symlink_metadata(),Err(e) if e.kind()==std::io::ErrorKind::NotFound)
            {
                return Err(UNKNOWN.into());
            }
            keys.push((
                platform.directory_key(&p)?,
                DirectoryAccess {
                    uid: m.uid(),
                    gid: m.gid(),
                    mode: m.mode(),
                },
            ));
        }
        Ok(keys)
    };
    let before = directories()?;
    let fresh;
    let (usage, mut catalog) = match scan {
        Some((sample, catalog)) => (sample, Some(catalog)),
        None => {
            fresh = folder::Usage::sample()?;
            (&fresh, None)
        }
    };
    if catalog
        .as_ref()
        .is_some_and(|c| !c.ignored.contains(relative))
    {
        return Err("只处理明确被 Git 忽略且未跟踪的文件".into());
    }
    if usage.inside(&path)
        || usage.tooling_in(root)
        || (cargo && usage.inside(&path.with_extension("rlib")))
    {
        return Err("项目工具正在运行，保留缓存".into());
    }
    let discovery = catalog.is_some();
    let discovered = if store {
        catalog
            .as_deref_mut()
            .map(|c| c.stores.remove(&path).ok_or(UNKNOWN))
            .transpose()?
    } else {
        None
    };
    let mut fresh_memo = large::Memo::default();
    let memo = catalog
        .as_deref_mut()
        .map(|c| &mut c.memo)
        .unwrap_or(&mut fresh_memo);
    let mut extra = None;
    let (identity, data, m, allocated, integrity) = if cargo || blob || store || object {
        if !discovery {
            inventory::require_ignored(root, relative)?;
        }
        let role = if store {
            large::Role::Store
        } else if object {
            large::Role::Object
        } else if blob {
            large::Role::Blob
        } else {
            large::Role::Metadata
        };
        let file = large::stream(memo, platform, &path, &base, role, check)?;
        if store {
            extra = Some(stores::evidence(
                platform, root, relative, &base, &file, usage, check, memo, discovered,
            )?)
        }
        if object {
            extra = Some(incremental::evidence(
                platform,
                root,
                relative,
                &base,
                &file.identity,
                usage,
                check,
                memo,
            )?)
        }
        (
            file.identity,
            Vec::new(),
            file.meta,
            file.private,
            file.digest,
        )
    } else {
        let (identity, data, m) = read(platform, &path, &base, 8 * 1024 * 1024, check)?;
        let allocated = m.blocks() * 512;
        (identity, data, m, allocated, String::new())
    };
    require_plain_data(&path)?;
    #[cfg(target_os = "macos")]
    provenance::attrs(&path)?;
    let mut registry = false;
    let (manifest, sources) = if let Some(evidence) = extra {
        evidence
    } else if cargo {
        cargo_evidence(
            platform,
            root,
            &path,
            &base,
            &identity,
            check,
            memo,
            large::Role::Library,
        )?
    } else if blob {
        let (evidence, global) = large::npm_evidence(
            platform, root, relative, &base, &identity, &integrity, usage, check, catalog,
        )?;
        registry = global;
        evidence
    } else if npm {
        let (manifest, package, _) = read(
            platform,
            &root.join("package.json"),
            &base,
            1024 * 1024,
            check,
        )?;
        let (lock_id, lock, _) = read(
            platform,
            &root.join("package-lock.json"),
            &base,
            8 * 1024 * 1024,
            check,
        )?;
        automatic::npm_index(&package, &lock, &data).ok_or(UNKNOWN)?;
        (manifest, vec![lock_id])
    } else {
        typescript(platform, root, relative, &base, &data, check)?
    };
    // Initial discovery defers the final close check to the end of this scan only.
    if !discovery {
        inventory::require_ignored(root, relative)?;
        inventory::ensure_closed(&path)?;
    }
    let current = path.symlink_metadata().map_err(err)?;
    if directories()? != before
        || (m.ino(), m.ctime(), m.ctime_nsec())
            != (current.ino(), current.ctime(), current.ctime_nsec())
    {
        return Err(UNKNOWN.into());
    }
    Ok(Target {
        root: root.into(),
        root_key: before[0].0.clone(),
        parent_key: platform.directory_key(parent)?,
        relative: relative.into(),
        identity,
        manifest: Manifest::Project(manifest),
        allocated,
        change_time: (m.ctime(), m.ctime_nsec()),
        guard: None,
        cache_guard: Some(Guard {
            sources,
            registry,
            directories: before,
        }),
        folder: None,
    })
}
