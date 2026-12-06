//! Bytes on disk and in memory: every binary artifact `build-data` writes is a flat
//! little-endian file read back through `memmap2` with no deserialisation step. This module
//! has the byte helpers, the `Bytes` holder (mapped or owned) and the shared open-addressing
//! `HashIndex` (hash -> word ids) that SymSpell and the accent index both use.
//! Pure parts (tested): the readers, the hash index round trip. Doc: docs/ENGINE.md §7.

use std::fs::File;
use std::io;
use std::path::Path;

use memmap2::Mmap;

/// A read-only byte buffer: a memory map of a file, or a Vec (tests, in-memory builds).
pub enum Bytes {
    Mapped(Mmap),
    Owned(Vec<u8>),
}

impl Bytes {
    /// Map a file read-only.
    pub fn map(path: &Path) -> io::Result<Bytes> {
        let f = File::open(path)?;
        // SAFETY: the file is opened read-only and the artifacts are never written while the
        // engine runs (build-data writes to a temp name and renames).
        let m = unsafe { Mmap::map(&f)? };
        Ok(Bytes::Mapped(m))
    }

    pub fn len(&self) -> usize {
        self.as_ref().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl AsRef<[u8]> for Bytes {
    fn as_ref(&self) -> &[u8] {
        match self {
            Bytes::Mapped(m) => m,
            Bytes::Owned(v) => v,
        }
    }
}

impl std::ops::Deref for Bytes {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        self.as_ref()
    }
}

#[inline]
pub fn u16_at(b: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([b[off], b[off + 1]])
}

#[inline]
pub fn u32_at(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

#[inline]
pub fn u64_at(b: &[u8], off: usize) -> u64 {
    let mut a = [0u8; 8];
    a.copy_from_slice(&b[off..off + 8]);
    u64::from_le_bytes(a)
}

#[inline]
pub fn f32_at(b: &[u8], off: usize) -> f32 {
    f32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

/// A growing byte sink for the builders.
#[derive(Default)]
pub struct Out(pub Vec<u8>);

impl Out {
    pub fn magic(&mut self, m: &[u8; 8], version: u32) {
        self.0.extend_from_slice(m);
        self.u32(version);
    }
    pub fn u8(&mut self, v: u8) {
        self.0.push(v);
    }
    pub fn u16(&mut self, v: u16) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    pub fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    pub fn u64(&mut self, v: u64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    pub fn f32(&mut self, v: f32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    pub fn bytes(&mut self, b: &[u8]) {
        self.0.extend_from_slice(b);
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// Check a file's magic and version; the error names the file.
pub fn check_magic(b: &[u8], magic: &[u8; 8], version: u32, what: &str) -> io::Result<()> {
    if b.len() < 12 || &b[..8] != magic {
        return Err(io::Error::new(io::ErrorKind::InvalidData, format!("{what}: not a WinAutocorrect data file")));
    }
    let v = u32_at(b, 8);
    if v != version {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{what}: version {v}, this build reads {version} (run build-data again)"),
        ));
    }
    Ok(())
}

/// Write a file atomically: to `<name>.tmp`, then rename.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes)?;
    if path.exists() {
        std::fs::remove_file(path)?;
    }
    std::fs::rename(&tmp, path)
}

// ---------------------------------------------------------------------------------------------
// HashIndex: hash(u64) -> one or more u32 ids, open addressing, linear probing, no deserialisation.
//
// Layout after the 12-byte magic:
//   cap: u64 (power of two)   n_keys: u64   n_ids: u64
//   slots: cap x 12 bytes: key u64 (0 = empty), value u32
//          value high bit set -> a single id (value & 0x7fff_ffff)
//          else -> offset into ids where ids[off] = count, ids[off+1..] = the ids
//   ids: n_ids x u32
// ---------------------------------------------------------------------------------------------

const INDEX_MAGIC: &[u8; 8] = b"WACHIDX1";
const INDEX_VERSION: u32 = 1;
const SLOT: usize = 12;
const HDR: usize = 12 + 24;

/// Builder: collect (hash, id) pairs, then `finish`.
#[derive(Default)]
pub struct HashIndexBuilder {
    /// (key, weight, id)
    pairs: Vec<(u64, u32, u32)>,
}

impl HashIndexBuilder {
    pub fn insert(&mut self, hash: u64, id: u32) {
        self.insert_weighted(hash, id, 0);
    }

    pub fn insert_weighted(&mut self, hash: u64, id: u32, weight: u32) {
        // (0 marks an empty slot, so a real hash of 0 moves to 1)
        self.pairs.push((if hash == 0 { 1 } else { hash }, weight, id));
    }

    pub fn len(&self) -> usize {
        self.pairs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pairs.is_empty()
    }

    /// Serialise with the given load factor (0.5–0.9).
    pub fn finish(mut self, load: f32) -> Vec<u8> {
        self.pairs.sort_unstable_by(|a, b| a.0.cmp(&b.0).then_with(|| a.2.cmp(&b.2)).then_with(|| b.1.cmp(&a.1)));
        self.pairs.dedup_by(|a, b| a.0 == b.0 && a.2 == b.2);
        self.pairs.sort_unstable_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.cmp(&a.1)).then_with(|| a.2.cmp(&b.2)));
        // group by key
        let mut groups: Vec<(u64, usize, usize)> = Vec::new(); // (key, start, len)
        let mut i = 0;
        while i < self.pairs.len() {
            let k = self.pairs[i].0;
            let s = i;
            while i < self.pairs.len() && self.pairs[i].0 == k {
                i += 1;
            }
            groups.push((k, s, i - s));
        }
        let n_keys = groups.len();
        let mut cap: u64 = 16;
        while (cap as f32 * load) < n_keys as f32 {
            cap *= 2;
        }
        let mut slots = vec![0u8; cap as usize * SLOT];
        let mut ids: Vec<u32> = Vec::new();
        for &(k, s, len) in &groups {
            let value = if len == 1 {
                0x8000_0000 | self.pairs[s].2
            } else {
                let off = ids.len() as u32;
                ids.push(len as u32);
                ids.extend(self.pairs[s..s + len].iter().map(|p| p.2));
                off
            };
            let mut pos = (mix(k) & (cap - 1)) as usize;
            loop {
                let off = pos * SLOT;
                if u64_at(&slots, off) == 0 {
                    slots[off..off + 8].copy_from_slice(&k.to_le_bytes());
                    slots[off + 8..off + 12].copy_from_slice(&value.to_le_bytes());
                    break;
                }
                pos = (pos + 1) & (cap as usize - 1);
            }
        }
        let mut out = Out::default();
        out.magic(INDEX_MAGIC, INDEX_VERSION);
        out.u64(cap);
        out.u64(n_keys as u64);
        out.u64(ids.len() as u64);
        out.bytes(&slots);
        for id in ids {
            out.u32(id);
        }
        out.0
    }
}

#[inline]
fn mix(k: u64) -> u64 {
    // (one round of splitmix so FNV hashes spread over the table)
    let mut z = k.wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// The read side of the index.
pub struct HashIndex {
    bytes: Bytes,
    cap: u64,
    ids_off: usize,
    n_ids: usize,
}

impl HashIndex {
    pub fn open(bytes: Bytes, what: &str) -> io::Result<HashIndex> {
        check_magic(&bytes, INDEX_MAGIC, INDEX_VERSION, what)?;
        let cap = u64_at(&bytes, 12);
        let n_ids_u64 = u64_at(&bytes, 28);
        let slot_bytes = usize::try_from(cap)
            .ok()
            .and_then(|c| c.checked_mul(SLOT))
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, format!("{what}: overflow")))?;
        let ids_off = HDR
            .checked_add(slot_bytes)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, format!("{what}: overflow")))?;
        let n_ids = usize::try_from(n_ids_u64)
            .ok()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, format!("{what}: overflow")))?;
        let ids_bytes = n_ids
            .checked_mul(4)
            .and_then(|b| ids_off.checked_add(b))
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, format!("{what}: overflow")))?;
        if !cap.is_power_of_two() || bytes.len() < ids_bytes {
            return Err(io::Error::new(io::ErrorKind::InvalidData, format!("{what}: truncated")));
        }
        Ok(HashIndex { bytes, cap, ids_off, n_ids })
    }

    pub fn keys(&self) -> u64 {
        u64_at(&self.bytes, 20)
    }

    pub fn size_bytes(&self) -> usize {
        self.bytes.len()
    }

    /// Call `f(id)` for every id stored under `hash`. Returns how many were found.
    #[inline]
    pub fn for_each(&self, hash: u64, mut f: impl FnMut(u32)) -> usize {
        let k = if hash == 0 { 1 } else { hash };
        let b: &[u8] = &self.bytes;
        let mask = (self.cap - 1) as usize;
        let mut pos = (mix(k) as usize) & mask;
        for _ in 0..self.cap {
            let off = HDR + pos * SLOT;
            let key = u64_at(b, off);
            if key == 0 {
                return 0;
            }
            if key == k {
                let v = u32_at(b, off + 8);
                if v & 0x8000_0000 != 0 {
                    f(v & 0x7fff_ffff);
                    return 1;
                }
                let v_idx = v as usize;
                if v_idx >= self.n_ids {
                    return 0;
                }
                let base = self.ids_off + v_idx * 4;
                let n = u32_at(b, base) as usize;
                let count = n.min(self.n_ids - v_idx - 1);
                for i in 0..count {
                    f(u32_at(b, base + 4 + i * 4));
                }
                return count;
            }
            pos = (pos + 1) & mask;
        }
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hash_index_returns_what_was_inserted() {
        let mut b = HashIndexBuilder::default();
        for i in 1..5000u32 {
            b.insert(i as u64 * 7919, i);
            if i % 3 == 0 {
                b.insert(i as u64 * 7919, i + 100_000);
            }
        }
        b.insert(0, 42); // hash zero is allowed
        let bytes = b.finish(0.75);
        let idx = HashIndex::open(Bytes::Owned(bytes), "test").unwrap();
        let mut got = Vec::new();
        idx.for_each(3 * 7919, |id| got.push(id));
        got.sort();
        assert_eq!(got, vec![3, 100_003]);
        let mut got = Vec::new();
        idx.for_each(4 * 7919, |id| got.push(id));
        assert_eq!(got, vec![4]);
        assert_eq!(idx.for_each(999_999_999, |_| {}), 0);
        let mut got = Vec::new();
        idx.for_each(0, |id| got.push(id));
        assert_eq!(got, vec![42]);
        assert_eq!(idx.keys(), 5000);
    }

    #[test]
    fn a_wrong_magic_is_refused_with_the_file_name() {
        let e = HashIndex::open(Bytes::Owned(vec![0; 64]), "symspell.idx").err().expect("refused");
        assert!(e.to_string().contains("symspell.idx"));
    }
}
