//! Portable, read-only evidence. Parsing a record never grants permission to move anything.
use super::*;
use std::collections::BTreeMap;

pub(crate) const METHOD: &str = "cargo-check-frozen-twice-v1";
pub(crate) const LIMIT: usize = 4096;
pub(crate) type Entries = BTreeMap<String, Entry>;

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Entry {
    pub key: String,
    pub mode: u32,
    pub sha256: Option<String>, // None denotes a directory, including an empty one.
    pub bytes: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Record {
    pub method: String,
    pub platform: String,
    pub project: String,
    pub root_key: String,
    pub target_key: String,
    pub cargo: String,
    pub rustc: String,
    pub inputs: Entries,
    pub outputs: Entries,
    pub checksum: String,
}

// V1 deliberately uses a narrow, portable subset. No ADS, traversal, DOS devices,
// case aliases, trailing spaces/dots, drive prefixes or Unicode normalization aliases.
pub(crate) fn portable(path: &str) -> bool {
    path.split('/').all(|part| {
        let upper = part.split('.').next().unwrap().to_ascii_uppercase();
        !part.is_empty()
            && !part.ends_with('.')
            && part.len() <= 255
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            && !matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            && !(upper.len() == 4
                && (upper.starts_with("COM") || upper.starts_with("LPT"))
                && upper.as_bytes()[3].is_ascii_digit())
    })
}

fn valid(entries: &Entries) -> bool {
    let mut names = HashSet::new();
    !entries.is_empty()
        && entries.len() <= LIMIT
        && entries.iter().all(|(path, e)| {
            portable(path)
                && names.insert(path.to_ascii_lowercase())
                && !e.key.is_empty()
                && e.sha256.as_ref().map_or(e.bytes == 0, |s| {
                    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
                })
        })
}

// Detect even parseable corruption. Authenticity depends on the private, out-of-project
// profile and the writer, never on a self-reported checksum supplied by a project.
impl Record {
    pub(crate) fn checksum(&self) -> PResult<String> {
        let bytes = serde_json::to_vec(&(
            &self.method,
            &self.platform,
            &self.project,
            &self.root_key,
            &self.target_key,
            &self.cargo,
            &self.rustc,
            &self.inputs,
            &self.outputs,
        ))
        .map_err(err)?;
        Ok(format!("{:x}", Sha256::digest(bytes)))
    }
}

pub(crate) fn parse_record(raw: &[u8]) -> PResult<Record> {
    let invalid = "构建记录损坏或格式不受支持";
    if raw.len() > 2 * 1024 * 1024 {
        return Err(invalid.into());
    }
    let r: Record = serde_json::from_slice(raw).map_err(|_| invalid)?;
    if r.method != METHOD
        || r.platform != "macos"
        || !valid(&r.inputs)
        || !valid(&r.outputs)
        || !r.outputs.contains_key("CACHEDIR.TAG")
        || !r.inputs.contains_key("Cargo.toml")
        || !r.inputs.contains_key("Cargo.lock")
        || r.cargo.is_empty()
        || r.rustc.is_empty()
        || r.root_key.is_empty()
        || r.target_key.is_empty()
        || r.project.len() != 64
        || !r.project.bytes().all(|b| b.is_ascii_hexdigit())
        || r.checksum != r.checksum()?
        || serde_json::to_vec(&r).map_err(err)? != raw
    {
        return Err(invalid.into());
    }
    Ok(r)
}

/// Cross-platform metadata inspection only. Never resolves paths from a record.
pub fn inspect_build_record(raw: &[u8]) -> PResult<Value> {
    let r = parse_record(raw)?;
    Ok(
        json!({"platform":r.platform,"method":r.method,"inputs":r.inputs.len(),
        "outputs":r.outputs.len(),"cargo":r.cargo,"rustc":r.rustc}),
    )
}

#[test]
fn rejects_nonportable_names() {
    for bad in [
        "../a", "a//x", "a:b", "c:/x", "a\\b", "Nul.txt", "COM3.rs", "x.", "/abs", "x ", "a/..",
    ] {
        assert!(!portable(bad), "{bad}");
    }
    assert!(portable("debug/.fingerprint/lab-abc/lib-lab.json"));
}

#[test]
fn portable_reader_rejects_unknown_platform_aliases_and_corruption() {
    let file = || Entry {
        key: "1:2".into(),
        mode: 0,
        bytes: 10,
        sha256: Some("a".repeat(64)),
    };
    let mut record = Record {
        method: METHOD.into(),
        platform: "macos".into(),
        project: "a".repeat(64),
        root_key: "1:1".into(),
        target_key: "1:3".into(),
        cargo: "cargo 1.92".into(),
        rustc: "rustc 1.92".into(),
        inputs: Entries::from([("Cargo.toml".into(), file()), ("Cargo.lock".into(), file())]),
        outputs: Entries::from([("CACHEDIR.TAG".into(), file())]),
        checksum: String::new(),
    };
    let encode = |r: &Record| serde_json::to_vec(r).unwrap();
    record.checksum = record.checksum().unwrap();
    assert_eq!(
        inspect_build_record(&encode(&record)).unwrap()["platform"],
        "macos"
    );
    record.cargo = "modified".into();
    assert!(inspect_build_record(&encode(&record)).is_err());
    record.platform = "windows".into();
    record.checksum = record.checksum().unwrap();
    assert!(inspect_build_record(&encode(&record)).is_err());
    record.platform = "macos".into();
    record.outputs.insert("cachedir.tag".into(), file());
    record.checksum = record.checksum().unwrap();
    assert!(inspect_build_record(&encode(&record)).is_err());
}
