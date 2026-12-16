//! Built-in skins, read from the user's own `cursorqt_core.exe`.
//!
//! The exe embeds a Qt resource bundle (rcc format v3) with three tables:
//! - names: `u16 BE length, u32 BE qt_hash, length x UTF-16BE`
//! - tree:  22-byte nodes `u32 name_offset, u16 flags, (dir: u32 child_count,
//!          u32 first_child | file: u16 territory, u16 language, u32 data_offset),
//!          u64 mtime`; flag 2 = directory, 1 = zlib, 4 = zstd
//! - data:  `u32 BE size + bytes`
//!
//! There is no header pointing at these tables, so we find them: the names
//! table by a known file name (with its hash as proof), the tree by a node
//! that refers to that name, and the data table by lining up two PNG files
//! with their magic bytes. Every read is bounds-checked; the skins are only
//! ever held in memory, never written to disk.

use crate::error::{Error, Result};

const ANCHOR: &str = "Duck.curskin";
const NODE: usize = 22;
const FLAG_DIR: u16 = 2;
const MAX_NODES: usize = 100_000;
/// Largest exe we read (Mouse X 1.5.6 is 14 MB).
pub const MAX_EXE_BYTES: u64 = 512 * 1024 * 1024;

/// One built-in skin file, e.g. ("Duck", bytes of /skins/Duck.curskin).
#[derive(Clone, Debug)]
pub struct BuiltinFile {
    pub name: String,
    pub bytes: Vec<u8>,
}

/// Extract every `/skins/*.curskin` from the exe bytes.
pub fn extract(exe: &[u8]) -> Result<Vec<BuiltinFile>> {
    let names = Names::find(exe).ok_or_else(|| not_found("names table"))?;
    let tree = Tree::find(exe, &names).ok_or_else(|| not_found("resource tree"))?;
    let files = tree.files();
    let data_base = find_data_base(exe, &files).ok_or_else(|| not_found("data table"))?;

    let mut out = Vec::new();
    for f in files.iter().filter(|f| f.path.starts_with("/skins/")) {
        let Some(name) = f
            .path
            .strip_prefix("/skins/")
            .and_then(|n| n.strip_suffix(".curskin"))
        else {
            continue;
        };
        if f.flags & (1 | 4) != 0 {
            tracing::warn!("built-in skin {name} is compressed; not supported");
            continue;
        }
        let Some(bytes) = data_at(exe, data_base, f.data_offset) else {
            tracing::warn!("built-in skin {name}: data out of range");
            continue;
        };
        out.push(BuiltinFile {
            name: name.to_string(),
            bytes: bytes.to_vec(),
        });
    }
    if out.is_empty() {
        return Err(not_found("built-in skins"));
    }
    Ok(out)
}

fn not_found(what: &str) -> Error {
    Error::Unsupported(format!(
        "could not find the {what} in cursorqt_core.exe (untested Mouse X version?); \
         Workshop skins still work"
    ))
}

fn u16_at(d: &[u8], off: usize) -> Option<u16> {
    Some(u16::from_be_bytes(
        d.get(off..off.checked_add(2)?)?.try_into().ok()?,
    ))
}

fn u32_at(d: &[u8], off: usize) -> Option<u32> {
    Some(u32::from_be_bytes(
        d.get(off..off.checked_add(4)?)?.try_into().ok()?,
    ))
}

fn find(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    let first = *needle.first()?;
    let mut i = from;
    while i + needle.len() <= hay.len() {
        let rel = hay[i..hay.len() - needle.len() + 1]
            .iter()
            .position(|&b| b == first)?;
        i += rel;
        if &hay[i..i + needle.len()] == needle {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// Qt's resource name hash (qt_hash).
fn qt_hash(chars: &[u16]) -> u32 {
    let mut h: u32 = 0;
    for &c in chars {
        h = (h << 4).wrapping_add(u32::from(c));
        h ^= (h & 0xf000_0000) >> 23;
        h &= 0x0fff_ffff;
    }
    h
}

fn utf16be(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(u16::to_be_bytes).collect()
}

/// The names table: entry offset (relative to its start) -> name.
struct Names {
    entries: std::collections::BTreeMap<u32, String>,
}

impl Names {
    /// Parse one entry at `pos`; returns (name, entry length) if the hash matches.
    fn entry(d: &[u8], pos: usize) -> Option<(String, usize)> {
        let len = usize::from(u16_at(d, pos)?);
        if len == 0 || len > 512 {
            return None;
        }
        let hash = u32_at(d, pos + 2)?;
        let raw = d.get(pos + 6..pos + 6 + 2 * len)?;
        let chars: Vec<u16> = raw
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_be_bytes(c))
            .collect();
        (qt_hash(&chars) == hash).then(|| (String::from_utf16_lossy(&chars), 6 + 2 * len))
    }

    fn find(d: &[u8]) -> Option<Self> {
        let needle = utf16be(ANCHOR);
        let mut from = 0;
        loop {
            let hit = find(d, &needle, from)?;
            from = hit + 1;
            let Some(anchor) = hit.checked_sub(6) else {
                continue;
            };
            if Self::entry(d, anchor).is_none() {
                continue;
            }
            // Walk back entry by entry while the previous entry is valid and
            // ends exactly where the current one starts.
            let mut base = anchor;
            'back: loop {
                for len in 1..=512usize {
                    let Some(prev) = base.checked_sub(6 + 2 * len) else {
                        break;
                    };
                    if u16_at(d, prev) == Some(len as u16) && Self::entry(d, prev).is_some() {
                        base = prev;
                        continue 'back;
                    }
                }
                break;
            }
            let mut entries = std::collections::BTreeMap::new();
            let mut pos = base;
            while let Some((name, n)) = Self::entry(d, pos) {
                entries.insert((pos - base) as u32, name);
                pos += n;
            }
            return Some(Names { entries });
        }
    }
}

struct FileNode {
    path: String,
    flags: u16,
    data_offset: u32,
}

struct Tree<'a> {
    d: &'a [u8],
    base: usize,
    names: &'a Names,
    count: usize,
}

impl<'a> Tree<'a> {
    fn find(d: &'a [u8], names: &'a Names) -> Option<Self> {
        let anchor_off = names
            .entries
            .iter()
            .find(|(_, n)| n.as_str() == ANCHOR)
            .map(|(o, _)| *o)?;
        let valid = |pos: usize| -> bool {
            u32_at(d, pos).is_some_and(|o| names.entries.contains_key(&o))
                && u16_at(d, pos + 4).is_some_and(|f| matches!(f, 0 | 1 | 2 | 4))
        };
        let pattern = anchor_off.to_be_bytes();
        let mut from = 0;
        while let Some(hit) = find(d, &pattern, from) {
            from = hit + 1;
            if !valid(hit) || u16_at(d, hit + 4) == Some(FLAG_DIR) {
                continue;
            }
            // Walk back to the root node (node 0), which is a directory.
            let mut base = hit;
            while base >= NODE && valid(base - NODE) {
                base -= NODE;
            }
            let mut count = (hit - base) / NODE + 1;
            while count < MAX_NODES && valid(base + count * NODE) {
                count += 1;
            }
            let tree = Tree {
                d,
                base,
                names,
                count,
            };
            if u16_at(d, base + 4) == Some(FLAG_DIR)
                && tree.files().iter().any(|f| f.path.ends_with(ANCHOR))
            {
                return Some(tree);
            }
        }
        None
    }

    fn files(&self) -> Vec<FileNode> {
        let mut out = Vec::new();
        self.walk(0, String::new(), 0, &mut out);
        out
    }

    fn walk(&self, index: usize, path: String, depth: u32, out: &mut Vec<FileNode>) {
        if depth > 32 || index >= self.count {
            return;
        }
        let pos = self.base + index * NODE;
        let (Some(name_off), Some(flags)) = (u32_at(self.d, pos), u16_at(self.d, pos + 4)) else {
            return;
        };
        let name = if index == 0 {
            String::new()
        } else {
            self.names
                .entries
                .get(&name_off)
                .cloned()
                .unwrap_or_default()
        };
        let path = if index == 0 {
            path
        } else {
            format!("{path}/{name}")
        };
        if flags & FLAG_DIR != 0 {
            let (Some(n), Some(first)) = (u32_at(self.d, pos + 6), u32_at(self.d, pos + 10)) else {
                return;
            };
            let (n, first) = (n as usize, first as usize);
            // Children always come after their parent; anything else is a loop.
            if first <= index || n > self.count {
                return;
            }
            for child in first..first.saturating_add(n).min(self.count) {
                self.walk(child, path.clone(), depth + 1, out);
            }
        } else if let Some(data_offset) = u32_at(self.d, pos + 10) {
            out.push(FileNode {
                path,
                flags,
                data_offset,
            });
        }
    }
}

/// Find where the data table starts: for some PNG magic at position `p`,
/// `p - 4 - offset_a` must also put file b's data right on a PNG magic.
fn find_data_base(d: &[u8], files: &[FileNode]) -> Option<usize> {
    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";
    let pngs: Vec<&FileNode> = files
        .iter()
        .filter(|f| f.path.ends_with(".png") && f.flags == 0)
        .take(2)
        .collect();
    let [a, b] = pngs.as_slice() else { return None };
    let mut from = 0;
    while let Some(p) = find(d, PNG, from) {
        from = p + 1;
        let Some(base) = p.checked_sub(4 + a.data_offset as usize) else {
            continue;
        };
        let b_at = base + b.data_offset as usize + 4;
        if d.get(b_at..b_at + PNG.len()) == Some(PNG) {
            return Some(base);
        }
    }
    None
}

fn data_at(d: &[u8], base: usize, offset: u32) -> Option<&[u8]> {
    let pos = base.checked_add(offset as usize)?;
    let size = u32_at(d, pos)? as usize;
    d.get(pos + 4..pos.checked_add(4)?.checked_add(size)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds a fake exe: junk, data table, junk, names table, tree, junk.
    /// Layout: / -> { defaultcursor/ -> {A.png, B.png}, skins/ -> {Duck.curskin} }
    fn fake_exe(skin: &[u8]) -> Vec<u8> {
        let png = |tag: u8| {
            let mut v = b"\x89PNG\r\n\x1a\n".to_vec();
            v.push(tag);
            v
        };
        let files: Vec<(&str, Vec<u8>)> = vec![
            ("A.png", png(1)),
            ("B.png", png(2)),
            (ANCHOR, skin.to_vec()),
        ];

        let mut data = Vec::new();
        let mut data_offs = Vec::new();
        for (_, bytes) in &files {
            data_offs.push(data.len() as u32);
            data.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
            data.extend_from_slice(bytes);
        }

        let mut names = Vec::new();
        let mut name_off = std::collections::HashMap::new();
        for n in ["defaultcursor", "skins", "A.png", "B.png", ANCHOR] {
            name_off.insert(n, names.len() as u32);
            let chars: Vec<u16> = n.encode_utf16().collect();
            names.extend_from_slice(&(chars.len() as u16).to_be_bytes());
            names.extend_from_slice(&qt_hash(&chars).to_be_bytes());
            names.extend_from_slice(&utf16be(n));
        }

        let dir = |name: u32, count: u32, first: u32| {
            let mut v = name.to_be_bytes().to_vec();
            v.extend_from_slice(&FLAG_DIR.to_be_bytes());
            v.extend_from_slice(&count.to_be_bytes());
            v.extend_from_slice(&first.to_be_bytes());
            v.extend_from_slice(&[0; 8]);
            v
        };
        let file = |name: u32, data: u32| {
            let mut v = name.to_be_bytes().to_vec();
            v.extend_from_slice(&[0, 0, 0, 0, 0, 0]);
            v.extend_from_slice(&data.to_be_bytes());
            v.extend_from_slice(&[0; 8]);
            v
        };
        let mut tree = Vec::new();
        tree.extend(dir(0, 2, 1)); // 0: root
        tree.extend(dir(name_off["defaultcursor"], 2, 3)); // 1
        tree.extend(dir(name_off["skins"], 1, 5)); // 2
        tree.extend(file(name_off["A.png"], data_offs[0])); // 3
        tree.extend(file(name_off["B.png"], data_offs[1])); // 4
        tree.extend(file(name_off[ANCHOR], data_offs[2])); // 5

        let mut exe = vec![0x4D, 0x5A];
        exe.extend(std::iter::repeat_n(0xCC, 300));
        exe.extend(data);
        exe.extend(std::iter::repeat_n(0xEE, 77));
        exe.extend(names);
        exe.extend([0, 0]);
        exe.extend(tree);
        exe.extend(std::iter::repeat_n(0xFF, 100));
        exe
    }

    #[test]
    fn hash_matches_qt() {
        // Value taken from the real Mouse X 1.5.6 names table.
        let chars: Vec<u16> = ANCHOR.encode_utf16().collect();
        assert_eq!(qt_hash(&chars), 0x03be_dd7e);
    }

    #[test]
    fn extracts_skins_from_fake_exe() {
        let exe = fake_exe(b"SKINBYTES");
        let files = extract(&exe).expect("extract");
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].name, "Duck");
        assert_eq!(files[0].bytes, b"SKINBYTES");
    }

    #[test]
    fn garbage_and_truncation_fail_cleanly() {
        assert!(extract(b"").is_err());
        assert!(extract(&[0u8; 4096]).is_err());
        let exe = fake_exe(b"SKINBYTES");
        for cut in (0..exe.len()).step_by(7) {
            let _ = extract(&exe[..cut]);
        }
        // Corrupt a hash in the names table: the anchor is no longer trusted.
        let mut bad = exe.clone();
        let pos = find(&bad, &utf16be(ANCHOR), 0).expect("anchor") - 4;
        bad[pos] ^= 0xFF;
        assert!(extract(&bad).is_err());
    }
}
