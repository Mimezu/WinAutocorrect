//! The engine's data package: what the app downloads so it can be installed on another
//! computer. A manifest `data-manifest.json` = `{ version, files: [{ name, bytes, sha256,
//! zst_bytes? }] }` names the 8 files of `data/build/bin` plus `licenses/*`; each file is
//! served as `<asset name>` or, compressed, `<asset name>.zst` (a release asset has no
//! folders, so `licenses/SCOWL.txt` is the asset `licenses-SCOWL.txt.zst`). A file is kept
//! when its size and SHA-256 match the manifest; anything else is downloaded again.
//! Pure parts (tested): sha256, the manifest, what is needed, the asset names, the package.
//! Doc: docs/APP.md "Engine data".

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const MANIFEST_NAME: &str = "data-manifest.json";
/// The sentence model's package (llama.dll and its DLLs, the `.gguf`, their licenses), served
/// from the same release and downloaded into `sentence\` of the data folder.
pub const SENTENCE_MANIFEST_NAME: &str = "sentence-manifest.json";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEntry {
    /// Path relative to the data folder (`lexicon.fst`, `licenses/SCOWL.txt`).
    pub name: String,
    pub bytes: u64,
    /// Lowercase hex of the plain file.
    pub sha256: String,
    /// Size of the `.zst` asset when the file is served compressed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zst_bytes: Option<u64>,
}

impl FileEntry {
    /// The release asset's name: no folders, `.zst` when compressed.
    pub fn asset_name(&self) -> String {
        let flat = self.name.replace('/', "-");
        if self.zst_bytes.is_some() { format!("{flat}.zst") } else { flat }
    }

    /// Bytes to transfer.
    pub fn transfer_bytes(&self) -> u64 {
        self.zst_bytes.unwrap_or(self.bytes)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Manifest {
    pub version: String,
    pub files: Vec<FileEntry>,
}

impl Manifest {
    pub fn from_json(text: &str) -> Result<Manifest, String> {
        let m: Manifest = serde_json::from_str(text).map_err(|e| format!("manifest: {e}"))?;
        if m.files.is_empty() {
            return Err("manifest: no files".into());
        }
        for f in &m.files {
            if f.name.is_empty() || f.name.contains("..") || f.name.starts_with('/') || f.name.contains('\\') || f.sha256.len() != 64 {
                return Err(format!("manifest: bad entry {:?}", f.name));
            }
        }
        Ok(m)
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    /// The entries whose file in `dir` is missing or differs (size first, then the hash).
    pub fn needed(&self, dir: &Path) -> Vec<&FileEntry> {
        self.files.iter().filter(|f| !matches(dir, f)).collect()
    }

    pub fn total_bytes(&self) -> u64 {
        self.files.iter().map(|f| f.bytes).sum()
    }
}

/// Does the file in `dir` match the entry?
pub fn matches(dir: &Path, f: &FileEntry) -> bool {
    let p = dir.join(&f.name);
    if std::fs::metadata(&p).map(|m| m.len()).ok() != Some(f.bytes) {
        return false;
    }
    sha256_file(&p).is_ok_and(|h| h == f.sha256)
}

/// The engine's binary files (the set `DataSet::load` maps).
pub fn bin_files() -> &'static [&'static str] {
    &engine::dataset::FILES
}

/// The package: (relative name, source path) for the bin files and the licenses.
pub fn package(bin_dir: &Path, licenses_dir: &Path) -> std::io::Result<Vec<(String, PathBuf)>> {
    let mut out = vec![];
    for name in bin_files() {
        let p = bin_dir.join(name);
        if !p.is_file() {
            return Err(std::io::Error::new(std::io::ErrorKind::NotFound, format!("{} is missing", p.display())));
        }
        out.push((name.to_string(), p));
    }
    let mut lic: Vec<PathBuf> = std::fs::read_dir(licenses_dir).map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.is_file()).collect()).unwrap_or_default();
    lic.sort();
    for p in lic {
        if let Some(n) = p.file_name().and_then(|n| n.to_str()) {
            out.push((format!("licenses/{n}"), p));
        }
    }
    Ok(out)
}

/// The sentence package: every file of `dir` (flat), `llama.dll` last, so a download cut short
/// never leaves a folder that looks complete (`second_look::model_files_in` needs `llama.dll`).
pub fn sentence_package(dir: &Path) -> std::io::Result<Vec<(String, PathBuf)>> {
    let mut files: Vec<(String, PathBuf)> = std::fs::read_dir(dir)?.flatten().map(|e| e.path()).filter(|p| p.is_file()).filter_map(|p| Some((p.file_name()?.to_str()?.to_string(), p))).collect();
    if !files.iter().any(|(n, _)| n.eq_ignore_ascii_case("llama.dll")) || !files.iter().any(|(n, _)| n.to_ascii_lowercase().ends_with(".gguf")) {
        return Err(std::io::Error::new(std::io::ErrorKind::NotFound, format!("{} needs llama.dll and a .gguf", dir.display())));
    }
    files.sort_by_key(|(n, _)| (n.eq_ignore_ascii_case("llama.dll"), n.to_ascii_lowercase()));
    Ok(files)
}

/// Write the package into `out_dir`: each file as its asset (compressed when `compress` and it
/// saves a tenth or more; large files at a quick level), and the manifest `manifest_name`.
pub fn pack(files: &[(String, PathBuf)], version: &str, compress: bool, out_dir: &Path, manifest_name: &str) -> std::io::Result<Manifest> {
    std::fs::create_dir_all(out_dir)?;
    let mut m = Manifest { version: version.to_string(), files: vec![] };
    for (name, src) in files {
        let bytes = std::fs::read(src)?;
        let mut entry = FileEntry { name: name.clone(), bytes: bytes.len() as u64, sha256: hex(&sha256(&bytes)), zst_bytes: None };
        let mut data = None;
        if compress {
            let level = if bytes.len() > 64 << 20 { 3 } else { 19 };
            let z = zstd::encode_all(&bytes[..], level)?;
            if z.len() as u64 * 10 <= bytes.len() as u64 * 9 {
                entry.zst_bytes = Some(z.len() as u64);
                data = Some(z);
            }
        }
        crate::settings::atomic_write(&out_dir.join(entry.asset_name()), data.as_deref().unwrap_or(&bytes))?;
        m.files.push(entry);
    }
    crate::settings::atomic_write(&out_dir.join(manifest_name), m.to_json().as_bytes())?;
    Ok(m)
}

/// Decompress a `.zst` asset into `dst` (streaming).
pub fn decompress_zst(src: &Path, dst: &Path) -> std::io::Result<()> {
    let f = std::fs::File::open(src)?;
    let mut dec = zstd::Decoder::new(std::io::BufReader::new(f))?;
    let mut out = std::io::BufWriter::new(std::fs::File::create(dst)?);
    std::io::copy(&mut dec, &mut out)?;
    out.flush()?;
    out.get_ref().sync_data()
}

// --- SHA-256 (FIPS 180-4), hand-written: no crate in the cache does it ------------------------

const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

/// A streaming SHA-256.
pub struct Sha256 {
    h: [u32; 8],
    block: [u8; 64],
    filled: usize,
    len: u64,
}

impl Default for Sha256 {
    fn default() -> Self {
        Sha256::new()
    }
}

impl Sha256 {
    pub fn new() -> Sha256 {
        Sha256 { h: [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19], block: [0; 64], filled: 0, len: 0 }
    }

    fn compress(&mut self, block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for (i, c) in block.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*c);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let t1 = h.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (x, y) in self.h.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *x = x.wrapping_add(y);
        }
    }

    pub fn update(&mut self, mut data: &[u8]) {
        self.len += data.len() as u64;
        if self.filled > 0 {
            let take = (64 - self.filled).min(data.len());
            self.block[self.filled..self.filled + take].copy_from_slice(&data[..take]);
            self.filled += take;
            data = &data[take..];
            if self.filled < 64 {
                return; // (the block is still partial, and the data is used up)
            }
            let b = self.block;
            self.compress(&b);
            self.filled = 0;
        }
        let (full, rest) = data.as_chunks::<64>();
        for b in full {
            self.compress(b);
        }
        self.block[..rest.len()].copy_from_slice(rest);
        self.filled = rest.len();
    }

    pub fn finish(mut self) -> [u8; 32] {
        let bits = self.len * 8;
        let mut pad = vec![0x80u8];
        while (self.filled + pad.len()) % 64 != 56 {
            pad.push(0);
        }
        pad.extend_from_slice(&bits.to_be_bytes());
        self.len = 0;
        self.update(&pad);
        let mut out = [0u8; 32];
        for (i, h) in self.h.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&h.to_be_bytes());
        }
        out
    }
}

pub fn sha256(data: &[u8]) -> [u8; 32] {
    let mut s = Sha256::new();
    s.update(data);
    s.finish()
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Lowercase hex SHA-256 of a file, streamed.
pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut f = std::fs::File::open(path)?;
    let mut s = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        s.update(&buf[..n]);
    }
    Ok(hex(&s.finish()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_known_answers_and_streaming_boundaries() {
        assert_eq!(hex(&sha256(b"")), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(hex(&sha256(b"abc")), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(hex(&sha256(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq")), "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1");
        let million_a = vec![b'a'; 1_000_000];
        assert_eq!(hex(&sha256(&million_a)), "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0");
        // the same bytes in odd pieces give the same hash
        let mut s = Sha256::new();
        for chunk in million_a.chunks(1000 + 7) {
            s.update(chunk);
        }
        assert_eq!(hex(&s.finish()), "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0");
        for n in [55usize, 56, 63, 64, 65, 119, 120, 128] {
            let data: Vec<u8> = (0..n as u8).collect();
            let mut s = Sha256::new();
            s.update(&data[..n / 2]);
            s.update(&data[n / 2..]);
            assert_eq!(s.finish(), sha256(&data), "{n}");
        }
    }

    #[test]
    fn the_manifest_round_trips_and_refuses_bad_entries() {
        let m = Manifest { version: "2026-12-04".into(), files: vec![FileEntry { name: "lexicon.fst".into(), bytes: 3, sha256: hex(&sha256(b"abc")), zst_bytes: Some(20) }, FileEntry { name: "licenses/SCOWL.txt".into(), bytes: 2, sha256: hex(&sha256(b"hi")), zst_bytes: None }] };
        let back = Manifest::from_json(&m.to_json()).unwrap();
        assert_eq!(back, m);
        assert_eq!(back.files[0].asset_name(), "lexicon.fst.zst");
        assert_eq!(back.files[1].asset_name(), "licenses-SCOWL.txt");
        assert_eq!(back.files[0].transfer_bytes(), 20);
        assert_eq!(back.total_bytes(), 5);
        assert!(!m.to_json().contains("zst_bytes\": null"));
        assert!(Manifest::from_json("{\"version\":\"x\",\"files\":[]}").is_err());
        assert!(Manifest::from_json("{\"version\":\"x\",\"files\":[{\"name\":\"../x\",\"bytes\":1,\"sha256\":\"0\"}]}").is_err());
        assert!(Manifest::from_json("{\"version\":\"x\",\"files\":[{\"name\":\"a\\\\b\",\"bytes\":1,\"sha256\":\"0\"}]}").is_err());
    }

    #[test]
    fn needed_is_what_is_missing_or_different() {
        let dir = crate::settings::data_dir().join("needed-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("licenses")).unwrap();
        std::fs::write(dir.join("ok.bin"), b"abc").unwrap();
        std::fs::write(dir.join("wrong.bin"), b"abd").unwrap();
        std::fs::write(dir.join("short.bin"), b"ab").unwrap();
        let e = |name: &str, bytes: u64, of: &[u8]| FileEntry { name: name.into(), bytes, sha256: hex(&sha256(of)), zst_bytes: None };
        let m = Manifest { version: "1".into(), files: vec![e("ok.bin", 3, b"abc"), e("wrong.bin", 3, b"abc"), e("short.bin", 3, b"abc"), e("missing.bin", 3, b"abc")] };
        let need: Vec<&str> = m.needed(&dir).iter().map(|f| f.name.as_str()).collect();
        assert_eq!(need, vec!["wrong.bin", "short.bin", "missing.bin"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn packing_writes_assets_and_a_manifest_that_verifies() {
        let root = crate::settings::data_dir().join("pack-test");
        let _ = std::fs::remove_dir_all(&root);
        let bin = root.join("bin");
        let lic = root.join("licenses");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(&lic).unwrap();
        for name in bin_files() {
            std::fs::write(bin.join(name), format!("content of {name} ").repeat(50)).unwrap();
        }
        std::fs::write(lic.join("SCOWL.txt"), "license text ".repeat(40)).unwrap();
        let files = package(&bin, &lic).unwrap();
        assert_eq!(files.len(), bin_files().len() + 1);
        assert_eq!(files.last().unwrap().0, "licenses/SCOWL.txt");
        let out = root.join("out");
        let m = pack(&files, "test", true, &out, MANIFEST_NAME).unwrap();
        assert!(out.join(MANIFEST_NAME).is_file());
        for f in &m.files {
            let asset = out.join(f.asset_name());
            assert_eq!(std::fs::metadata(&asset).unwrap().len(), f.zst_bytes.unwrap(), "{}", f.name);
            assert!(f.zst_bytes.unwrap() < f.bytes, "repetitive content compresses: {}", f.name);
            // what a download does: decompress, then verify
            let plain = out.join(format!("{}.tmp", f.asset_name()));
            decompress_zst(&asset, &plain).unwrap();
            assert_eq!(std::fs::metadata(&plain).unwrap().len(), f.bytes);
            assert_eq!(sha256_file(&plain).unwrap(), f.sha256);
        }
        let m2 = pack(&files, "plain", false, &root.join("out2"), MANIFEST_NAME).unwrap();
        assert!(m2.files.iter().all(|f| f.zst_bytes.is_none()));
        assert!(root.join("out2").join("licenses-SCOWL.txt").is_file());
        // a plain package verifies in place as a data folder would, once laid out
        assert!(bin_files().iter().all(|n| matches(&bin, m2.files.iter().find(|f| f.name == *n).unwrap())));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_sentence_package_puts_llama_last_and_keeps_random_bytes_plain() {
        let root = crate::settings::data_dir().join("pack-sentence-test");
        let _ = std::fs::remove_dir_all(&root);
        let src = root.join("src");
        std::fs::create_dir_all(&src).unwrap();
        assert!(sentence_package(&src).is_err(), "an empty folder is no package");
        std::fs::write(src.join("llama.dll"), "dll ".repeat(100)).unwrap();
        std::fs::write(src.join("ggml.dll"), "dll ".repeat(100)).unwrap();
        // (a quantised model hardly compresses: random bytes stand in for it)
        let mut x = 0x2545_f491_4f6c_dd1du64;
        let noise: Vec<u8> = (0..4096).map(|_| { x ^= x << 13; x ^= x >> 7; x ^= x << 17; x as u8 }).collect();
        std::fs::write(src.join("Model-Q8_0.gguf"), &noise).unwrap();
        let files = sentence_package(&src).unwrap();
        let names: Vec<&str> = files.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["ggml.dll", "Model-Q8_0.gguf", "llama.dll"]);
        let out = root.join("out");
        let m = pack(&files, "s", true, &out, SENTENCE_MANIFEST_NAME).unwrap();
        assert!(out.join(SENTENCE_MANIFEST_NAME).is_file());
        let gguf = m.files.iter().find(|f| f.name.ends_with(".gguf")).unwrap();
        assert_eq!(gguf.zst_bytes, None, "not worth compressing");
        assert!(out.join("Model-Q8_0.gguf").is_file());
        assert!(m.files.iter().find(|f| f.name == "llama.dll").unwrap().zst_bytes.is_some());
        let _ = std::fs::remove_dir_all(&root);
    }
}
