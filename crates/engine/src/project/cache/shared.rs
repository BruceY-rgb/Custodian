//! A global blob is evidence only. No global path enters ProjectSelection.
use super::large::{confined, stream, Role};
use super::*;
use automatic::{Origin, Tarball};
use std::collections::{BTreeMap, HashMap};

pub(super) const MIN: u64 = 256 * 1024;

pub(super) fn record(
    platform: &dyn Platform,
    root: &Path,
    dir: &str,
    base: &fs::Metadata,
    entry: &Tarball,
    size: u64,
    usage: &folder::Usage,
    check: &dyn Fn() -> PResult<()>,
) -> PResult<FileIdentity> {
    let index = confined(root, &entry.index(dir), base)?;
    if usage.inside(&index) {
        return Err(UNKNOWN.into());
    }
    let (record, data, _) = read(platform, &index, base, 1024 * 1024, check)?;
    let line = std::str::from_utf8(&data)
        .map_err(|_| UNKNOWN)?
        .lines()
        .last()
        .ok_or(UNKNOWN)?;
    let (checksum, body) = line.split_once('\t').ok_or(UNKNOWN)?;
    // SHA-1 checks cacache's own record format. Authorization also
    // requires the independent SHA-512 lock digest and byte comparison.
    if checksum != format!("{:x}", sha1::Sha1::digest(body.as_bytes())) {
        return Err(UNKNOWN.into());
    }
    let v: Value = serde_json::from_str(body).map_err(|_| UNKNOWN)?;
    if v["key"] != entry.key() || v["size"] != size || v["integrity"] != entry.integrity {
        return Err(UNKNOWN.into());
    }
    if let Origin::Registry(url) = &entry.source {
        let m = &v["metadata"];
        if m["url"] != *url
            || !m["reqHeaders"].as_object().is_some_and(|h| h.is_empty())
            || !m["resHeaders"].is_object()
        {
            return Err(UNKNOWN.into());
        }
    }
    Ok(record)
}

// Do not parse config (which can contain tokens) or follow cache overrides.
pub(super) fn default_home(root: &Path, base: &fs::Metadata) -> PResult<PathBuf> {
    let home = std::env::home_dir().ok_or(UNKNOWN)?;
    let owner = home.symlink_metadata().map_err(err)?;
    if !owner.is_dir()
        || owner.dev() != base.dev()
        || owner.uid() != base.uid()
        || home.canonicalize().map_err(err)? != home
        || root.starts_with(home.join(".npm"))
        || [
            root.join(".npmrc"),
            home.join(".npmrc"),
            root.join("npm-shrinkwrap.json"),
        ]
        .iter()
        .any(|p| !matches!(p.symlink_metadata(),Err(e) if e.kind()==std::io::ErrorKind::NotFound))
        || std::env::vars_os().any(|(k, _)| {
            matches!(
                k.to_string_lossy().to_ascii_lowercase().as_str(),
                "npm_config_cache"
                    | "npm_config_userconfig"
                    | "npm_config_globalconfig"
                    | "npm_config_registry"
            )
        })
    {
        return Err("无法确认 npm 使用默认缓存，保留项目副本".into());
    }
    Ok(home)
}

#[derive(Clone)]
struct Verified {
    index: FileIdentity,
    blob: FileIdentity,
    meta: fs::Metadata,
    location: PathBuf,
    roots: HashSet<PathBuf>,
}

#[derive(Default)]
pub(in crate::project) struct Scan {
    pub(in crate::project) memo: large::Memo,
    pub(super) stores: HashMap<PathBuf, stores::Copy>,
    verified: BTreeMap<String, Verified>,
    // One manifest parse per project. Only retain entries for existing
    // local paths and discard them when moving to the next project.
    pub(super) local: HashMap<PathBuf, (FileIdentity, FileIdentity, Tarball)>,
    pub(in crate::project) limited: bool,
    lookups: usize,
    pub(in crate::project) read: u64,
    pub(in crate::project) ceiling: u64,
    pub(in crate::project) ignored: HashSet<String>,
}

impl Scan {
    pub(super) fn verify(
        &mut self,
        platform: &dyn Platform,
        root: &Path,
        base: &fs::Metadata,
        entry: &Tarball,
        usage: &folder::Usage,
        check: &dyn Fn() -> PResult<()>,
    ) -> PResult<(FileIdentity, FileIdentity)> {
        check()?;
        let home = default_home(root, base)?;
        let location = confined(&home, &entry.content(".npm"), base)?;
        let m = location.symlink_metadata().map_err(err)?;
        if !m.is_file()
            || m.nlink() != 1
            || !(MIN..=large::LIMIT).contains(&m.len())
            || usage.inside(&location)
            || usage.tooling_in(&home.join(".npm"))
        {
            return Err(UNKNOWN.into());
        }
        let index = record(platform, &home, ".npm", base, entry, m.len(), usage, check)?;
        if let Some(v) = self.verified.get_mut(&entry.digest) {
            if v.index != index || v.location != location {
                return Err(UNKNOWN.into());
            }
            still_same(platform, &location, &v.blob.key, &v.meta, v.blob.bytes)?;
            v.roots.insert(root.to_owned());
            return Ok((index, v.blob.clone()));
        }
        if self.read + m.len() > self.ceiling || self.verified.len() >= 128 {
            self.limited = true;
            return Err(UNKNOWN.into());
        }
        self.read += m.len();
        let proof = stream(
            &mut self.memo,
            platform,
            &location,
            base,
            Role::Original,
            check,
        )?;
        if proof.digest != entry.digest || proof.identity.bytes != m.len() {
            return Err(UNKNOWN.into());
        }
        let blob = proof.identity;
        self.verified.insert(
            entry.digest.clone(),
            Verified {
                index: index.clone(),
                blob: blob.clone(),
                meta: proof.meta,
                location,
                roots: HashSet::from([root.to_owned()]),
            },
        );
        Ok((index, blob))
    }

    pub(super) fn observe(
        &mut self,
        platform: &dyn Platform,
        root: &Path,
        base: &fs::Metadata,
        entry: &Tarball,
        usage: &folder::Usage,
        check: &dyn Fn() -> PResult<()>,
    ) -> PResult<bool> {
        if self.lookups >= 4096 {
            self.limited = true;
            return Ok(false);
        }
        self.lookups += 1;
        let verified = self
            .verify(platform, root, base, entry, usage, check)
            .is_ok();
        check()?;
        Ok(verified)
    }

    pub(in crate::project) fn report(&self, rows: &mut Vec<Value>) {
        for v in self.verified.values() {
            let n = v.roots.len();
            rows.push(json!({"root":v.location.parent(),"location":v.location,
                "kind":"npm 全局缓存","reason":format!("本次核实 {n} 个项目引用该内容，可能还有其他使用者。全局副本保留，不计入可回收空间。")}));
        }
    }
}
