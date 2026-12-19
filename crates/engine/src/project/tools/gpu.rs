//! Chromium blockfile caches must move together. Individual blocks are not
//! independent files. Keep the entire cache when any member is unrecognised.
use super::*;
use std::collections::BTreeMap;

const BAD: &str = "图形缓存结构不完整、含其他文件或无法核实，已保留整个目录";
const DESKTOP: &[&str] = &[
    "GPUCache",
    "DawnGraphiteCache",
    "DawnWebGPUCache",
    "GraphiteDawnCache",
    "GPUPersistentCache",
];
const BROWSER: &[&str] = &[
    "Default/GPUCache",
    "Default/DawnGraphiteCache",
    "Default/DawnWebGPUCache",
    "GraphiteDawnCache",
];

struct Profile {
    source: &'static str,
    base: &'static str,
    leaves: &'static [&'static str],
}

const PROFILES: &[Profile] = &[
    Profile {
        source: CODEX_GPU,
        base: CODEX_ROOT,
        leaves: DESKTOP,
    },
    Profile {
        source: CLAUDE_GPU,
        base: CLAUDE_ROOT,
        leaves: DESKTOP,
    },
    Profile {
        source: CODE_GPU,
        base: CODE_ROOT,
        leaves: DESKTOP,
    },
    Profile {
        source: CURSOR_GPU,
        base: CURSOR_ROOT,
        leaves: DESKTOP,
    },
    Profile {
        source: GEMINI,
        base: GEMINI_ROOT,
        leaves: BROWSER,
    },
];

fn profile(relative: &str) -> Option<&'static Profile> {
    PROFILES.iter().find(|p| {
        relative
            .strip_prefix(p.base)
            .and_then(|s| s.strip_prefix('/'))
            .is_some_and(|s| p.leaves.contains(&s))
    })
}

pub fn graphics_cache_path(root: &Path, relative: &str) -> bool {
    std::env::home_dir().as_deref() == Some(root) && profile(relative).is_some()
}

pub(super) fn available(root: &Path, source: &str) -> bool {
    PROFILES.iter().any(|p| {
        p.source == source
            && p.leaves
                .iter()
                .any(|leaf| chain(root, &root.join(p.base).join(leaf)).is_ok())
    })
}

// Chromium net/disk_cache/blockfile/{disk_format,disk_format_base,addr}.h.
// Only the standard table and four original block files are supported.
const INDEX_HEADER: usize = 368;
const BUCKETS: usize = 65536;
const BLOCK_HEADER: usize = 8192;
const BLOCK_SIZES: [usize; 4] = [36, 256, 1024, 4096];
const MAX_BLOCKS: usize = (BLOCK_HEADER - 80) * 8;

fn word(data: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(data[offset..offset + 4].try_into().unwrap())
}

fn block_size(header: &[u8], i: usize) -> PResult<usize> {
    // The word at byte 8 stores the file selector and must not point at a chained file.
    if header.len() < BLOCK_HEADER {
        return Err(BAD.into());
    }
    let capacity = word(header, 20) as usize;
    if word(header, 0) != 0xc104cac3
        || word(header, 4) != 0x20000
        || word(header, 8) != i as u32
        || word(header, 12) as usize != BLOCK_SIZES[i]
        || capacity > MAX_BLOCKS
        || word(header, 16) as usize > capacity
    {
        return Err(BAD.into());
    }
    Ok(BLOCK_HEADER + capacity * BLOCK_SIZES[i])
}

// Chromium Addr stores the file selector, block count and first block in the
// same word. A reference outside the allocation bitmap is not a valid stream.
fn allocated(addr: u32, blocks: &[Vec<u8>]) -> PResult<usize> {
    let file = ((addr >> 16) & 255) as usize;
    let count = ((addr >> 24) & 3) as usize + 1;
    let start = (addr & 0xffff) as usize;
    let header = blocks.get(file).ok_or(BAD)?;
    if file == 0
        || file >= BLOCK_SIZES.len()
        || header.len() < BLOCK_HEADER
        || addr >> 26 != ((9 + file) << 2) as u32
        || start + count > MAX_BLOCKS
        || start + count > word(header, 20) as usize
        || (start..start + count).any(|i| header[80 + i / 8] & (1 << (i % 8)) == 0)
    {
        return Err(BAD.into());
    }
    Ok(BLOCK_SIZES[file] * count)
}

// A file named f_XXXXXX alone is not proof. Require the exact set of external
// streams reachable from the index, including their declared byte lengths.
fn external_files(
    index: &[u8],
    blocks: &[Vec<u8>],
    check: &dyn Fn() -> PResult<()>,
) -> PResult<BTreeMap<String, u64>> {
    let entries = blocks.get(1).ok_or(BAD)?;
    if index.len() != INDEX_HEADER + 4 * BUCKETS
        || entries.len() < BLOCK_HEADER
        || word(index, 0) != 0xc103cac3
        || word(index, 4) != 0x30000
        || word(index, 28) as usize != BUCKETS
        || word(index, 56) != 0
    {
        return Err(BAD.into());
    }
    let mut seen = HashSet::new();
    let mut files = BTreeMap::new();
    for bucket in 0..BUCKETS {
        let mut addr = word(index, INDEX_HEADER + bucket * 4);
        while addr != 0 {
            check()?;
            let block = (addr & 0xffff) as usize;
            let start = BLOCK_HEADER + block * 256;
            if addr & 0xfcff0000 != 0xa0010000 || !seen.insert(block) {
                return Err(BAD.into());
            }
            allocated(addr, blocks)?;
            let entry = entries.get(start..start + 256).ok_or(BAD)?;
            if (word(entry, 0) as usize) % BUCKETS != bucket {
                return Err(BAD.into());
            }
            for i in 0..4 {
                let stream = word(entry, 56 + i * 4);
                let size = word(entry, 40 + i * 4);
                if stream == 0 && size == 0 {
                    continue;
                }
                if stream >> 28 == 8 {
                    let number = stream & 0x0fffffff;

                    if number == 0
                        || number > word(index, 16)
                        || !(16385..=i32::MAX as u32).contains(&size)
                        || files
                            .insert(format!("f_{number:06x}"), u64::from(size))
                            .is_some()
                    {
                        return Err(BAD.into());
                    }
                } else if size == 0 || size as usize > allocated(stream, blocks)? {
                    return Err(BAD.into());
                }
            }
            addr = word(entry, 4);
        }
    }
    if seen.len() != word(index, 8) as usize {
        return Err(BAD.into());
    }
    Ok(files)
}

fn layout(
    platform: &dyn Platform,
    path: &Path,
    owner: &fs::Metadata,
    antigravity: bool,
    check: &dyn Fn() -> PResult<()>,
) -> PResult<String> {
    let mut lengths = BTreeMap::new();
    let mut attrs = BTreeMap::new();
    attrs.insert(String::new(), provenance::cache_attrs(path, antigravity)?);
    for entry in fs::read_dir(path).map_err(err)? {
        check()?;
        let file = entry.map_err(err)?.path();
        let name = file.file_name().and_then(|s| s.to_str()).ok_or(BAD)?;
        let m = file.symlink_metadata().map_err(err)?;
        if !m.is_file()
            || m.nlink() != 1
            || m.uid() != owner.uid()
            || m.dev() != owner.dev()
            || m.mode() & 0o133 != 0
            || m.len() == 0
        {
            return Err(BAD.into());
        }
        if !m
            .modified()
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|a| a.as_secs() >= DAY)
        {
            return Err("最近更新过图形缓存，已保留整个目录".into());
        }
        attrs.insert(
            name.to_owned(),
            provenance::cache_attrs(&file, antigravity)?,
        );
        if m.blocks() == 0 || platform.exclusive_bytes(&file) != Some(m.blocks() * 512) {
            return Err("无法核实图形缓存独占空间".into());
        }
        lengths.insert(name.to_owned(), m.len());
    }
    let mut read = |name: &str, limit: usize| -> PResult<(Vec<u8>, u64)> {
        let file = path.join(name);
        let (key, mut f, m) = cache::open_checked(platform, &file, owner, u64::MAX, check)?;
        if lengths.remove(name) != Some(m.len()) {
            return Err(BAD.into());
        }
        let mut bytes = vec![0; m.len().min(limit as u64) as usize];
        for chunk in bytes.chunks_mut(65536) {
            check()?;
            f.read_exact(chunk).map_err(err)?;
        }
        cache::still_same(platform, &file, &key, &m, m.len())?;
        Ok((bytes, m.len()))
    };
    let (index, _) = read("index", INDEX_HEADER + 4 * BUCKETS + 1)?;
    let mut blocks = Vec::new();
    for i in 0..4 {
        let name = format!("data_{i}");
        let limit = if i == 1 {
            BLOCK_HEADER + 256 * MAX_BLOCKS
        } else {
            BLOCK_HEADER
        };
        let (data, len) = read(&name, limit)?;
        if block_size(&data, i)? as u64 != len {
            return Err(BAD.into());
        }
        blocks.push(data);
    }
    if lengths != external_files(&index, &blocks, check)? {
        return Err(BAD.into());
    }
    Ok(format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&attrs).map_err(err)?)
    ))
}

fn candidate(
    platform: &dyn Platform,
    root: &Path,
    relative: &str,
    usage: &folder::Usage,
    check: &dyn Fn() -> PResult<()>,
) -> PResult<Target> {
    let p = profile(relative).ok_or(BAD)?;
    if root != home()? {
        return Err(BAD.into());
    }
    ensure_tool_idle(root, p.base, usage)?;
    let path = root.join(relative);
    let parent = path.parent().ok_or(BAD)?;
    let parents = chain(root, parent)?;
    chain(root, &path)?;
    let m = path.symlink_metadata().map_err(err)?;
    let attributes = layout(platform, &path, &m, p.source == GEMINI, check)?;
    let (identity, allocated) = obsolete::tree(platform, &path, true, check)?;
    let current = path.symlink_metadata().map_err(err)?;
    if parents != chain(root, parent)?
        || platform.directory_key(&path)? != identity.key
        || (m.ino(), m.ctime(), m.ctime_nsec())
            != (current.ino(), current.ctime(), current.ctime_nsec())
    {
        return Err(BAD.into());
    }
    Ok(Target {
        root: root.into(),
        root_key: platform.directory_key(root)?,
        parent_key: platform.directory_key(parent)?,
        relative: relative.into(),
        identity,
        allocated,
        manifest: Manifest::Graphics {
            parents,
            attributes,
        },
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
    if candidate(platform, &t.root, &t.relative, usage, &|| Ok(()))? != *t {
        return Err("图形缓存已变化，请重新扫描".into());
    }
    Ok(())
}

pub(in crate::project) fn verify_move(platform: &dyn Platform, t: &Target) -> PResult<()> {
    verify(platform, t, &folder::Usage::sample()?)?;
    ensure_tool_idle(
        &t.root,
        profile(&t.relative).ok_or(BAD)?.base,
        &folder::Usage::sample()?,
    )
}

pub(super) fn collect(
    platform: &dyn Platform,
    root: &Path,
    source: &str,
    usage: Option<&folder::Usage>,
    selection: &mut ProjectSelection,
    retained: &mut Vec<Value>,
    check: &dyn Fn() -> PResult<()>,
) -> PResult<u64> {
    let Some(p) = PROFILES.iter().find(|p| p.source == source) else {
        return Ok(0);
    };
    let mut bytes = 0;
    for leaf in p.leaves {
        check()?;
        let relative = format!("{}/{leaf}", p.base);
        let path = root.join(&relative);
        if matches!(path.symlink_metadata(),Err(e) if e.kind()==io::ErrorKind::NotFound) {
            continue;
        }
        match usage
            .ok_or_else(|| BUSY.to_owned())
            .and_then(|u| candidate(platform, root, &relative, u, check))
        {
            Ok(t) => {
                bytes += t.allocated;
                let row = json!({"id":id(),"root":root,"path":relative,"kind":"工具缓存与日志","tool":source,
                    "provenance":"graphics-cache-v1","suggested":false,"selectable":true,"bytes":t.allocated,
                    "reason":"图形缓存已超过 24 小时未更新。将整个目录移入废纸篓，下次使用时可能需要重新编译。"});
                selection.candidates.push((row, t));
            }
            Err(reason) => {
                check()?;
                let size = obsolete::tree(platform, &path, false, check)
                    .ok()
                    .map(|(_, bytes)| bytes);
                check()?;
                retained.push(
                    json!({"root":root,"path":relative,"kind":source,"bytes":size,"reason":reason}),
                );
            }
        }
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_exact_cache_directories_are_authorized() {
        let root = std::env::home_dir().unwrap();
        for p in PROFILES {
            for leaf in p.leaves {
                let key = format!("{}/{leaf}", p.base);
                assert!(graphics_cache_path(&root, &key));
                assert!(!graphics_cache_path(&root.join("other"), &key));
                for suffix in ["/", "/index", "/data_0", "/../GPUCache", ".bak"] {
                    assert!(!graphics_cache_path(&root, &format!("{key}{suffix}")));
                }
            }
        }
        for key in [
            "Library/Application Support/Code/User/GPUCache",
            ".gemini/antigravity-browser-profile/GPUCache",
            ".gemini/antigravity-browser-profile/Default/GraphiteDawnCache",
            ".gemini/tmp/GPUCache",
            ".codex/GPUCache",
        ] {
            assert!(!graphics_cache_path(&root, key));
        }
    }

    fn put(buf: &mut [u8], offset: usize, n: u32) {
        buf[offset..offset + 4].copy_from_slice(&n.to_le_bytes());
    }

    #[test]
    fn block_capacity_and_file_selector_must_match() {
        let mut block = vec![0u8; BLOCK_HEADER];
        put(&mut block, 0, 0xc104cac3);
        put(&mut block, 4, 0x20000);
        put(&mut block, 12, 36);
        assert_eq!(block_size(&block, 0).unwrap(), BLOCK_HEADER);
        assert!(block_size(&block, 1).is_err());
        assert!(block_size(&block[..128], 0).is_err());
        put(&mut block, 20, u32::MAX);
        assert!(block_size(&block, 0).is_err());
    }

    #[test]
    fn reject_missing_or_unallocated_internal_blocks() {
        let mut blocks = vec![vec![0; BLOCK_HEADER]; 4];
        assert!(allocated(0xb002ffff, &blocks).is_err());
        put(&mut blocks[2], 20, 4);
        assert!(allocated(0xb0020000, &blocks).is_err());
        blocks[2][80] = 1;
        assert_eq!(allocated(0xb0020000, &blocks).unwrap(), 1024);
        assert!(allocated(0xb1020000, &blocks).is_err());
        assert!(allocated(0xc0020000, &blocks).is_err());
    }

    #[test]
    fn external_files_require_a_reachable_allocated_entry() {
        let mut index = vec![0; INDEX_HEADER + 4 * BUCKETS];
        put(&mut index, 0, 0xc103cac3);
        put(&mut index, 4, 0x30000);
        put(&mut index, 28, BUCKETS as u32);
        let mut data = vec![0; BLOCK_HEADER + 256];
        put(&mut data, 20, 1);
        let ok = || Ok(());
        let files =
            |index: &[u8], data: &[u8]| external_files(index, &[vec![], data.to_vec()], &ok);
        assert!(files(&index, &data).unwrap().is_empty());
        put(&mut index, 8, 1);
        put(&mut index, 16, 3);
        put(&mut index, INDEX_HEADER, 0xa0010000);
        put(&mut data, BLOCK_HEADER + 56, 0x80000003);
        put(&mut data, BLOCK_HEADER + 40, 24_000);
        assert!(files(&index, &data).is_err());
        data[80] = 1;
        assert_eq!(
            files(&index, &data).unwrap(),
            BTreeMap::from([("f_000003".into(), 24_000)])
        );
        put(&mut data, BLOCK_HEADER + 4, 0xa0010000);
        assert!(files(&index, &data).is_err()); // cyclic chain
        put(&mut index, INDEX_HEADER, 0xa001ffff);
        assert!(files(&index, &data).is_err()); // outside bitmap
        put(&mut index, INDEX_HEADER, 0xa0010000);
        assert!(files(&index, &data[..BLOCK_HEADER]).is_err());
    }
}
