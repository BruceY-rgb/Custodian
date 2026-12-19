// These are cached bytes, never instructions to install a component or run a plugin.
use super::*;
use std::os::unix::fs::FileExt;

pub(super) fn hex_key(name: &str, len: usize) -> bool {
    name.len() == len
        && name
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Catalog {
    schema_version: u32,
    fetched_at: String,
    plugins: Vec<Plugin>,
}
#[derive(Deserialize)]
struct Plugin {
    id: String,
    name: String,
    scope: String,
}

pub(super) fn catalog(bytes: &[u8]) -> bool {
    let Ok(data) = serde_json::from_slice::<Catalog>(bytes) else {
        return false;
    };
    data.schema_version == 1
        && timestamp(&data.fetched_at)
        && !data.plugins.is_empty()
        && data
            .plugins
            .iter()
            .all(|p| !p.id.is_empty() && !p.name.is_empty() && !p.scope.is_empty())
}

// A CRX3 envelope followed by a single-disk ZIP. The digest of the entire file
// must also equal its cache key. No extraction, key lookup or signature claims.
pub(super) fn crx(file: &fs::File, size: u64) -> PResult<()> {
    let mut head = [0u8; 12];
    let mut end = [0u8; 22];
    if size < 64 {
        return Err(UNKNOWN.into());
    }
    file.read_exact_at(&mut head, 0).map_err(err)?;
    file.read_exact_at(&mut end, size - 22).map_err(err)?;
    let header = u32::from_le_bytes(head[8..].try_into().unwrap()) as u64;
    let central = u32::from_le_bytes(end[16..20].try_into().unwrap()) as u64;
    let len = u32::from_le_bytes(end[12..16].try_into().unwrap()) as u64;
    let zip = 12 + header;
    if &head[..8] != b"Cr24\x03\0\0\0"
        || !(1..=16 << 20).contains(&header)
        || &end[..8] != b"PK\x05\x06\0\0\0\0"
        || end[8..10] != end[10..12]
        || end[8..10] == [0, 0]
        || end[20..] != [0, 0]
        || central < 30
        || len < 46
        || zip + central + len != size - 22
    {
        return Err(UNKNOWN.into());
    }
    let mut sig = [0u8; 4];
    file.read_exact_at(&mut sig, zip).map_err(err)?;
    if &sig != b"PK\x03\x04" {
        return Err(UNKNOWN.into());
    }
    file.read_exact_at(&mut sig, zip + central).map_err(err)?;
    if &sig != b"PK\x01\x02" {
        return Err(UNKNOWN.into());
    }
    Ok(())
}
