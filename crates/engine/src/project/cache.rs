//! A cache is actionable only if its compiler config, format and input agree.
use super::*;
use std::os::unix::fs::MetadataExt;

pub(super) const REASON: &str =
    "已核对编译配置、缓存格式和源码指纹。可重新生成，下次编译可能稍慢。";
const UNKNOWN: &str = "无法核实编译缓存的格式、配置或来源，保留原文件";
pub(super) const TEMP: &str = "node_modules/.tmp";

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Guard {
    sources: Vec<FileIdentity>,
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
    nested: bool,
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
        let relative = name.strip_prefix(if nested { "../../" } else { "./" })?;
        if ![".tsx", ".ts", ".cts", ".mts"]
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

fn read(
    platform: &dyn Platform,
    path: &Path,
    owner: &fs::Metadata,
    limit: u64,
    check: &dyn Fn() -> PResult<()>,
) -> PResult<(FileIdentity, Vec<u8>, fs::Metadata)> {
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
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes).map_err(err)?;
    let after = path.symlink_metadata().map_err(err)?;
    if bytes.len() as u64 != m.len()
        || platform.file_key(path)? != key
        || (m.ctime(), m.ctime_nsec()) != (after.ctime(), after.ctime_nsec())
    {
        return Err(UNKNOWN.into());
    }
    let identity = FileIdentity {
        key,
        sha256: format!("{:x}", Sha256::digest(&bytes)),
        bytes: m.len(),
    };
    Ok((identity, bytes, m))
}

pub(super) fn candidate(
    platform: &dyn Platform,
    root: &Path,
    relative: &str,
    check: &dyn Fn() -> PResult<()>,
) -> PResult<Target> {
    let path = root.join(relative);
    let name = path.file_name().and_then(|s| s.to_str()).ok_or(UNKNOWN)?;
    let stem = name.strip_suffix(".tsbuildinfo").ok_or(UNKNOWN)?;
    if !matches!(
        stem,
        "tsconfig"
            | "tsconfig.app"
            | "tsconfig.node"
            | "tsconfig.build"
            | "tsconfig.web"
            | "tsconfig.test"
    ) {
        return Err(UNKNOWN.into());
    }
    let nested = relative == format!("{TEMP}/{name}");
    if !nested && name != relative {
        return Err(UNKNOWN.into());
    }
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
        if nested {
            paths.extend([root.join("node_modules"), parent.to_owned()]);
        }
        let mut keys = Vec::new();
        for p in paths {
            let m = p.symlink_metadata().map_err(err)?;
            if !m.is_dir() || m.dev() != base.dev() || m.uid() != base.uid() {
                return Err(UNKNOWN.into());
            }
            if nested
                && p.starts_with(root.join("node_modules"))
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
    let (manifest, config, _) = read(
        platform,
        &root.join(format!("{stem}.json")),
        &base,
        1024 * 1024,
        check,
    )?;
    let config: Value = serde_json::from_slice(&config).map_err(|_| UNKNOWN)?;
    if !matches_config(&config, relative, nested) {
        return Err(UNKNOWN.into());
    }
    inventory::require_ignored(root, relative)?;
    let (identity, data, m) = read(platform, &path, &base, 8 * 1024 * 1024, check)?;
    let build: Value = serde_json::from_slice(&data).map_err(|_| UNKNOWN)?;
    // tsc emits a compact JSON object. Reject duplicate fields that a
    // normal JSON parser would silently overwrite.
    if serde_json::to_vec(&build).map_err(err)?.len() != data.len() {
        return Err(UNKNOWN.into());
    }
    let inputs = source_proofs(&build, name, nested, &config).ok_or(UNKNOWN)?;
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
            &base,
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
    inventory::ensure_closed(&path)?;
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
        manifest,
        allocated: m.blocks() * 512,
        change_time: (m.ctime(), m.ctime_nsec()),
        guard: None,
        cache_guard: Some(Guard {
            sources,
            directories: before,
        }),
        folder: None,
    })
}
