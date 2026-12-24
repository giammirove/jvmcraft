//! Minimal ZIP/jar reader for the class loader.
//!
//! Why this exists: a real JVM reads each classpath entry as a zip in place —
//! `java -cp foo.jar` never unpacks foo.jar to a directory. Our Rust class
//! loader was directory-only, which forced the whole flatten-jars-into-one-dir
//! dance (and, because a directory can't hold two files at one path, the
//! Log4j2Plugins.dat merge hack). This reader lets the loader pull `.class`
//! bytes straight out of a jar, matching the real JVM's model.
//!
//! Scope: we parse the End-Of-Central-Directory record + the central directory
//! and support the only two storage methods jars actually use — STORED (0) and
//! DEFLATE (8) — inflating the latter with the same `flate2` (miniz_oxide)
//! backend the Inflater natives already use. This is NOT a general ZIP64 /
//! encrypted / spanned-archive implementation; jars in the wild (JDK tooling,
//! Gradle, Mojang's bundler) emit plain ZIP with those two methods.

use color_eyre::eyre::{eyre, Result};
use flate2::{Decompress, FlushDecompress};
use fxhash::FxHashMap as HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

const EOCD_SIG: u32 = 0x0605_4b50; // "PK\x05\x06"
const CEN_SIG: u32 = 0x0201_4b50; // "PK\x01\x02"
const LOC_SIG: u32 = 0x0403_4b50; // "PK\x03\x04"

const METHOD_STORED: u16 = 0;
const METHOD_DEFLATE: u16 = 8;

/// One central-directory entry: enough to locate + extract the file data.
#[derive(Debug, Clone)]
struct Entry {
    method: u16,
    comp_size: u64,
    uncomp_size: u64,
    /// Offset of the local file header (from the start of the archive).
    local_header_off: u64,
}

/// A parsed jar/zip. Holds the file path + the central directory index in
/// memory (name -> entry); file data is read lazily on `read`.
#[derive(Debug)]
pub struct ZipArchive {
    path: String,
    entries: HashMap<String, Entry>,
    /// Insertion order of entry names, for enumeration (get_classnames).
    names: Vec<String>,
}

impl ZipArchive {
    /// Open a jar/zip and parse its central directory.
    pub fn open(path: &str) -> Result<ZipArchive> {
        let mut f = File::open(path)
            .map_err(|e| eyre!("cannot open jar {}: {}", path, e))?;
        let file_len = f.seek(SeekFrom::End(0))?;

        // The EOCD is at the very end, but a trailing comment (max 65535 bytes)
        // can push it back. Scan the last (22 + 65535) bytes for the signature.
        let scan_len = std::cmp::min(file_len, 22 + 0xffff);
        let scan_start = file_len - scan_len;
        f.seek(SeekFrom::Start(scan_start))?;
        let mut tail = vec![0u8; scan_len as usize];
        f.read_exact(&mut tail)?;

        // Find the EOCD signature scanning backwards (last match wins — the
        // real EOCD is the last one; a comment could contain the bytes).
        let mut eocd_pos = None;
        if tail.len() >= 22 {
            for i in (0..=tail.len() - 22).rev() {
                if rd_u32(&tail, i) == EOCD_SIG {
                    eocd_pos = Some(i);
                    break;
                }
            }
        }
        let eocd = eocd_pos.ok_or_else(|| eyre!("no EOCD found in {} (not a zip?)", path))?;

        // EOCD layout: sig(4) diskno(2) cd_disk(2) cd_entries_disk(2)
        // cd_entries_total(2) cd_size(4) cd_offset(4) comment_len(2)
        let cd_entries = rd_u16(&tail, eocd + 10) as usize;
        let cd_size = rd_u32(&tail, eocd + 12) as u64;
        let cd_offset = rd_u32(&tail, eocd + 16) as u64;

        // Read the whole central directory in one shot.
        f.seek(SeekFrom::Start(cd_offset))?;
        let mut cd = vec![0u8; cd_size as usize];
        f.read_exact(&mut cd)?;

        let mut entries = HashMap::default();
        let mut names = Vec::with_capacity(cd_entries);
        let mut p = 0usize;
        for _ in 0..cd_entries {
            if p + 46 > cd.len() || rd_u32(&cd, p) != CEN_SIG {
                break; // malformed / truncated central directory
            }
            // CEN layout (offsets from p):
            //  0 sig(4) 4 ver_made(2) 6 ver_need(2) 8 flags(2) 10 method(2)
            //  12 mtime(2) 14 mdate(2) 16 crc(4) 20 comp_size(4)
            //  24 uncomp_size(4) 28 name_len(2) 30 extra_len(2) 32 comment_len(2)
            //  34 disk(2) 36 int_attr(2) 38 ext_attr(4) 42 local_off(4) 46 name...
            let method = rd_u16(&cd, p + 10);
            let comp_size = rd_u32(&cd, p + 20) as u64;
            let uncomp_size = rd_u32(&cd, p + 24) as u64;
            let name_len = rd_u16(&cd, p + 28) as usize;
            let extra_len = rd_u16(&cd, p + 30) as usize;
            let comment_len = rd_u16(&cd, p + 32) as usize;
            let local_off = rd_u32(&cd, p + 42) as u64;
            let name_start = p + 46;
            let name = String::from_utf8_lossy(&cd[name_start..name_start + name_len]).into_owned();

            entries.insert(
                name.clone(),
                Entry { method, comp_size, uncomp_size, local_header_off: local_off },
            );
            names.push(name);
            p = name_start + name_len + extra_len + comment_len;
        }

        Ok(ZipArchive { path: path.to_owned(), entries, names })
    }

    /// True if the archive contains this exact entry name (e.g.
    /// "com/foo/Bar.class").
    pub fn contains(&self, name: &str) -> bool {
        self.entries.contains_key(name)
    }

    /// Read + decompress a single entry to raw bytes. Re-opens the file per
    /// read (cheap vs. holding an fd; matches how the JDK's ZipFile seeks).
    pub fn read(&self, name: &str) -> Result<Vec<u8>> {
        let e = self
            .entries
            .get(name)
            .ok_or_else(|| eyre!("entry {} not in {}", name, self.path))?;

        let mut f = File::open(&self.path)?;
        // The local header has its own (possibly different) name/extra lengths,
        // so we must read it to find where the file data actually starts —
        // the central-directory extra field length is NOT the local one.
        f.seek(SeekFrom::Start(e.local_header_off))?;
        let mut lh = [0u8; 30];
        f.read_exact(&mut lh)?;
        if rd_u32(&lh, 0) != LOC_SIG {
            return Err(eyre!("bad local header for {} in {}", name, self.path));
        }
        let lh_name_len = rd_u16(&lh, 26) as u64;
        let lh_extra_len = rd_u16(&lh, 28) as u64;
        let data_off = e.local_header_off + 30 + lh_name_len + lh_extra_len;

        f.seek(SeekFrom::Start(data_off))?;
        let mut comp = vec![0u8; e.comp_size as usize];
        f.read_exact(&mut comp)?;

        match e.method {
            METHOD_STORED => Ok(comp),
            METHOD_DEFLATE => inflate_raw(&comp, e.uncomp_size as usize),
            m => Err(eyre!("unsupported zip method {} for {} in {}", m, name, self.path)),
        }
    }

    /// Read an entry as UTF-8 text (lossy). None if the entry is absent.
    pub fn read_text(&self, name: &str) -> Option<String> {
        self.read(name).ok().map(|b| String::from_utf8_lossy(&b).into_owned())
    }

    /// Extract every file entry to `dest_dir`, preserving relative paths (like
    /// `unzip -d`). Directory entries are implied by their files' parents.
    pub fn extract_all(&self, dest_dir: &str) -> Result<()> {
        for name in &self.names {
            if name.ends_with('/') {
                continue; // directory marker — created via file parents below
            }
            let out = std::path::Path::new(dest_dir).join(name);
            if let Some(parent) = out.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(&out, self.read(name)?)?;
        }
        Ok(())
    }

    /// All ".class" entry names, in internal form without the extension
    /// (e.g. "com/foo/Bar"). Used to register the jar's packages like a dir.
    pub fn class_names(&self) -> Vec<String> {
        self.names
            .iter()
            .filter(|n| n.ends_with(".class") && !n.ends_with("module-info.class"))
            .map(|n| n[..n.len() - ".class".len()].to_owned())
            .collect()
    }
}

/// Inflate a raw (headerless, "nowrap") DEFLATE stream — the form ZIP stores —
/// into a buffer of the known uncompressed size. Same flate2/miniz_oxide
/// backend as the Inflater natives.
fn inflate_raw(comp: &[u8], uncomp_size: usize) -> Result<Vec<u8>> {
    let mut dec = Decompress::new(false); // false = raw, no zlib header
    let mut out = vec![0u8; uncomp_size];
    dec.decompress(comp, &mut out, FlushDecompress::Finish)
        .map_err(|e| eyre!("inflate error: {}", e))?;
    // Sanity: we should have produced exactly uncomp_size bytes.
    let produced = dec.total_out() as usize;
    if produced != uncomp_size {
        out.truncate(produced);
    }
    Ok(out)
}

#[inline]
fn rd_u16(b: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([b[off], b[off + 1]])
}

#[inline]
fn rd_u32(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    /// Build a jar with `jar cf` (from JHOME) containing a STORED-ish text
    /// resource + a DEFLATE-compressed one, then read both back and check the
    /// bytes match. Skips silently if jar isn't available.
    #[test]
    fn zip_read_roundtrip() {
        let jhome = crate::runtime::arguments::java_home();
        let jar_bin = format!("{}/bin/jar", jhome);
        if !std::path::Path::new(&jar_bin).exists() {
            eprintln!("skip: {} missing", jar_bin);
            return;
        }
        let dir = std::env::temp_dir().join("jvmcraft_ziptest");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("META-INF")).unwrap();
        // small file (jar may STORE it) + a large compressible file (DEFLATE).
        std::fs::write(dir.join("META-INF/small.txt"), b"hi").unwrap();
        let big = "abcdefgh".repeat(4096); // 32KB, very compressible
        std::fs::write(dir.join("big.txt"), big.as_bytes()).unwrap();

        let jar = dir.join("t.jar");
        let ok = Command::new(&jar_bin)
            .arg("cf").arg(&jar)
            .arg("-C").arg(&dir).arg("META-INF/small.txt")
            .arg("-C").arg(&dir).arg("big.txt")
            .status().map(|s| s.success()).unwrap_or(false);
        assert!(ok, "jar cf failed");

        let za = ZipArchive::open(jar.to_str().unwrap()).unwrap();
        assert!(za.contains("META-INF/small.txt"));
        assert!(za.contains("big.txt"));
        assert_eq!(za.read("META-INF/small.txt").unwrap(), b"hi");
        assert_eq!(za.read("big.txt").unwrap(), big.as_bytes());
    }
}
