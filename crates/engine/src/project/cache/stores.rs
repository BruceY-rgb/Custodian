//! Only inactive project-local copies. Cache locations are constants, never
//! taken from a lockfile, package script, environment variable or config.
use super::*;
use base64::{prelude::BASE64_STANDARD, Engine as _};
use sha2::Sha512;

const MIB: u64 = 1024 * 1024;
const MIN: u64 = MIB / 4;
const STORE: &str = "Library/pnpm/store/v10";

pub(super) struct Copy {
    path: PathBuf,
    backing: PathBuf,
    digest: String,
    manifest: FileIdentity,
    sources: Vec<FileIdentity>,
}
fn absent(path: PathBuf) -> bool {
    matches!(path.symlink_metadata(),Err(e) if e.kind()==std::io::ErrorKind::NotFound)
}
fn unique<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    let mut parts = text.split(key);
    parts.next()?;
    let value = parts.next()?;
    parts.next().is_none().then_some(value)
}
fn sri(s: &str) -> Option<String> {
    let b: [u8; 64] = BASE64_STANDARD
        .decode(s.strip_prefix("sha512-")?)
        .ok()?
        .try_into()
        .ok()?;
    Some(b.iter().map(|v| format!("{v:02x}")).collect())
}

struct Context<'a> {
    platform: &'a dyn Platform,
    root: &'a Path,
    base: &'a fs::Metadata,
    home: PathBuf,
    check: &'a dyn Fn() -> PResult<()>,
}
impl Context<'_> {
    fn data(&self, root: &Path, rel: &str) -> PResult<(FileIdentity, String)> {
        let p = large::confined(root, rel, self.base)?;
        let (id, data, _) = read(self.platform, &p, self.base, 4 * MIB, self.check)?;
        Ok((id, String::from_utf8(data).map_err(|_| UNKNOWN)?))
    }
    fn local(&self, rel: &str) -> PResult<(FileIdentity, String)> {
        self.data(self.root, rel)
    }
    fn item(
        &self,
        rel: &str,
        global: &str,
        hash: &str,
        manifest: &FileIdentity,
        sources: Vec<FileIdentity>,
    ) -> PResult<Copy> {
        if !automatic::store_copy(rel) {
            return Err(UNKNOWN.into());
        }
        let path = large::confined(self.root, rel, self.base)?;
        let backing = large::confined(&self.home, global, self.base)?;
        let m = path.symlink_metadata().map_err(err)?;
        let b = backing.symlink_metadata().map_err(err)?;
        if !m.is_file()
            || !b.is_file()
            || m.nlink() != 1
            || b.nlink() != 1
            || m.ino() == b.ino()
            || m.len() != b.len()
            || !(MIN..=large::LIMIT).contains(&m.len())
        {
            return Err(UNKNOWN.into());
        }
        Ok(Copy {
            path,
            backing,
            digest: hash.into(),
            manifest: manifest.clone(),
            sources,
        })
    }

    fn yarn(
        &self,
        manifest: &FileIdentity,
        pkg: &Value,
        deps: &[(String, String)],
    ) -> PResult<Vec<Copy>> {
        // A PnP loader may load packages directly from the project ZIP.
        for p in [
            ".pnp.cjs",
            ".pnp.data.json",
            ".pnp.loader.mjs",
            ".pnp.js",
            ".yarnrc",
        ] {
            if !absent(self.root.join(p)) {
                return Err(UNKNOWN.into());
            }
        }
        let (rc, config) = self.local(".yarnrc.yml")?;
        let (lock, text) = self.local("yarn.lock")?;
        let (state, modules) = self.local("node_modules/.yarn-state.yml")?;
        let name = pkg["name"].as_str().ok_or(UNKNOWN)?;
        if config.trim() != "nodeLinker: node-modules"
            || !text.contains("\n__metadata:\n  version: 8\n  cacheKey: 10c0\n")
            || !modules.contains("\n  nmMode: classic\n")
        {
            return Err(UNKNOWN.into());
        }
        let workspace = unique(&text, &format!("\n\"{name}@workspace:.\":\n"))
            .ok_or(UNKNOWN)?
            .split("\n\n")
            .next()
            .ok_or(UNKNOWN)?;
        let mut out = vec![];
        for (name, version) in deps {
            (self.check)()?;
            let locator = format!("{name}@npm:{version}");
            if !workspace
                .lines()
                .any(|line| line == format!("    {name}: \"npm:{version}\""))
                || !modules.contains(&format!(
                    "\n\"{locator}\":\n  locations:\n    - \"node_modules/{name}\"\n"
                ))
            {
                continue;
            }
            let key =
                format!("\n\"{locator}\":\n  version: {version}\n  resolution: \"{locator}\"\n");
            let Some(entry) = unique(&text, &key).and_then(|s| s.split("\n\n").next()) else {
                continue;
            };
            let Some(hash) = unique(entry, "  checksum: 10c0/").and_then(|s| s.lines().next())
            else {
                continue;
            };
            if !entry.lines().any(|l| l == "  linkType: hard")
                || hash.len() != 128
                || !hash.bytes().all(|b| b.is_ascii_hexdigit())
            {
                continue;
            }
            let ident = format!("{:x}", Sha512::digest(name.as_bytes()));
            let locator_id = format!("{:x}", Sha512::digest(format!("{ident}npm:{version}")));
            let stem = format!("{name}-npm-{version}-{}", &locator_id[..10]);
            if let Ok(item) = self.item(
                &format!(".yarn/cache/{stem}-{}.zip", &hash[..10]),
                &format!(".yarn/berry/cache/{stem}-10c0.zip"),
                hash,
                manifest,
                vec![lock.clone(), rc.clone(), state.clone()],
            ) {
                out.push(item);
            }
        }
        Ok(out)
    }

    fn pnpm(&self, manifest: &FileIdentity, deps: &[(String, String)]) -> PResult<Vec<Copy>> {
        if !absent(self.root.join("pnpm-workspace.yaml"))
            || !absent(self.root.join(".pnpmfile.cjs"))
        {
            return Err(UNKNOWN.into());
        }
        let (lock, text) = self.local("pnpm-lock.yaml")?;
        let (state, modules) = self.local("node_modules/.modules.yaml")?;
        let expected = format!("storeDir: {}", self.home.join(STORE).display());
        if !modules
            .lines()
            .filter(|l| l.starts_with("storeDir:"))
            .eq([expected.as_str()])
            || !modules.contains("\npackageManager: pnpm@10.")
            || !modules.contains("\nnodeLinker: isolated\n")
            || !text.starts_with("lockfileVersion: '9.0'\n")
        {
            return Err(UNKNOWN.into());
        }
        let importers = unique(&text, "\nimporters:\n\n  .:\n")
            .ok_or(UNKNOWN)?
            .split("\n\n")
            .next()
            .ok_or(UNKNOWN)?;
        let packages = unique(&text, "\npackages:\n")
            .ok_or(UNKNOWN)?
            .split("\nsnapshots:\n")
            .next()
            .ok_or(UNKNOWN)?;
        let mut out = vec![];
        let mut index_budget = 16 * MIB;
        for (name, version) in deps {
            (self.check)()?;
            let declaration = format!(
                "\n      {name}:\n        specifier: {version}\n        version: {version}\n"
            );
            if !format!("{importers}\n").contains(&declaration) {
                continue;
            }
            let prefix = format!("\n  {name}@{version}:\n    resolution: {{integrity: ");
            let Some(hash) = unique(packages, &prefix)
                .and_then(|s| s.lines().next())
                .and_then(|s| s.strip_suffix('}'))
                .and_then(sri)
            else {
                continue;
            };
            let index = format!(
                "index/{}/{}-{name}@{version}.json",
                &hash[..2],
                &hash[2..64]
            );
            let Ok((local, left)) = self.local(&format!(".pnpm-store/v10/{index}")) else {
                continue;
            };
            let Ok((global, right)) = self.data(&self.home, &format!("{STORE}/{index}")) else {
                continue;
            };
            index_budget = index_budget
                .checked_sub(local.bytes + global.bytes)
                .ok_or(UNKNOWN)?;
            let parse = |s: &str| -> PResult<Value> {
                let v: Value = serde_json::from_str(s).map_err(|_| UNKNOWN)?;
                if v["name"] != *name
                    || v["version"] != *version
                    || v["requiresBuild"] != false
                    || v.get("sideEffects").is_some()
                {
                    return Err(UNKNOWN.into());
                }
                Ok(v)
            };
            let a = parse(&left)?;
            let b = parse(&right)?;
            for (key, file) in a["files"].as_object().ok_or(UNKNOWN)? {
                (self.check)()?;
                if file["mode"] != 420
                    || file["size"].as_u64().unwrap_or(0) < MIN
                    || ["integrity", "size", "mode"]
                        .iter()
                        .any(|k| file[*k] != b["files"][key][*k])
                {
                    continue;
                }
                let Some(digest) = file["integrity"].as_str().and_then(sri) else {
                    continue;
                };
                let sub = format!("files/{}/{}", &digest[..2], &digest[2..]);
                if let Ok(item) = self.item(
                    &format!(".pnpm-store/v10/{sub}"),
                    &format!("{STORE}/{sub}"),
                    &digest,
                    manifest,
                    vec![lock.clone(), state.clone(), local.clone(), global.clone()],
                ) {
                    if item.path.symlink_metadata().map_err(err)?.len()
                        == file["size"].as_u64().ok_or(UNKNOWN)?
                    {
                        out.push(item)
                    }
                }
                if out.len() >= 128 {
                    return Ok(out);
                }
            }
        }
        Ok(out)
    }
}

fn copies(
    platform: &dyn Platform,
    root: &Path,
    base: &fs::Metadata,
    check: &dyn Fn() -> PResult<()>,
) -> PResult<Vec<Copy>> {
    let home = shared::default_home(root, base)?;
    if root.ancestors().skip(1).any(|p| {
        [
            ".yarnrc.yml",
            ".yarnrc",
            ".npmrc",
            "pnpm-workspace.yaml",
            ".pnp.cjs",
            ".pnp.loader.mjs",
        ]
        .iter()
        .any(|name| !absent(p.join(name)))
    }) || !absent(home.join(".yarnrc.yml"))
        || std::env::vars_os().any(|(key, _)| {
            matches!(
                key.to_string_lossy().to_ascii_uppercase().as_str(),
                "YARN_CACHE_FOLDER"
                    | "YARN_RC_FILENAME"
                    | "YARN_NODE_LINKER"
                    | "YARN_GLOBAL_FOLDER"
                    | "YARN_ENABLE_GLOBAL_CACHE"
                    | "PNPM_HOME"
                    | "NPM_CONFIG_STORE_DIR"
            )
        })
    {
        return Err(UNKNOWN.into());
    }
    let c = Context {
        platform,
        root,
        base,
        home,
        check,
    };
    let (manifest, json) = c.local("package.json")?;
    let pkg: Value = serde_json::from_str(&json).map_err(|_| UNKNOWN)?;
    let mut deps = vec![];
    for group in ["dependencies", "devDependencies"] {
        for (name, spec) in pkg[group].as_object().into_iter().flatten() {
            let Some(version) = spec.as_str() else {
                continue;
            };
            if name.len() <= 150
                && name
                    .as_bytes()
                    .first()
                    .is_some_and(u8::is_ascii_alphanumeric)
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
                && inventory::version(version).is_some()
            {
                deps.push((name.clone(), version.to_owned()));
                if deps.len() > 128 {
                    return Err(UNKNOWN.into());
                }
            }
        }
    }
    match (
        absent(root.join("yarn.lock")),
        absent(root.join("pnpm-lock.yaml")),
    ) {
        (false, true) => c.yarn(&manifest, &pkg, &deps),
        (true, false) => c.pnpm(&manifest, &deps),
        _ => Err(UNKNOWN.into()),
    }
}

pub(in crate::project) fn discover(
    platform: &dyn Platform,
    root: &Path,
    base: &fs::Metadata,
    check: &dyn Fn() -> PResult<()>,
    scan: &mut shared::Scan,
) -> PResult<Vec<PathBuf>> {
    scan.stores.clear();
    if absent(root.join(".yarn")) && absent(root.join(".pnpm-store")) {
        return Ok(vec![]);
    }
    for item in copies(platform, root, base, check)? {
        scan.stores.insert(item.path.clone(), item);
    }
    Ok(scan.stores.keys().cloned().collect())
}

pub(super) fn evidence(
    platform: &dyn Platform,
    root: &Path,
    relative: &str,
    base: &fs::Metadata,
    proof: &large::Proof,
    usage: &folder::Usage,
    check: &dyn Fn() -> PResult<()>,
    memo: &mut large::Memo,
    discovered: Option<Copy>,
) -> PResult<Evidence> {
    let path = root.join(relative);
    // Only the discovery pass consumes its own per-project index. A
    // preview or move cannot use this map, even when the engine is warm.
    let mut item = match discovered {
        Some(v) => v,
        None => copies(platform, root, base, check)?
            .into_iter()
            .find(|i| i.path == path)
            .ok_or(UNKNOWN)?,
    };
    if item.digest != proof.digest || item.path != path {
        return Err(UNKNOWN.into());
    }
    if usage.inside(&item.backing)
        || usage.inside(&root.join(if relative.starts_with(".yarn/") {
            ".yarn/cache"
        } else {
            ".pnpm-store"
        }))
    {
        return Err(UNKNOWN.into());
    }
    let original = large::stream(
        memo,
        platform,
        &item.backing,
        base,
        large::Role::Backing,
        check,
    )?;
    if original.digest != item.digest
        || original.identity.key == proof.identity.key
        || original.identity.bytes != proof.identity.bytes
        || original.identity.sha256 != proof.identity.sha256
    {
        return Err(UNKNOWN.into());
    }
    item.sources.push(original.identity);
    Ok((item.manifest, item.sources))
}
