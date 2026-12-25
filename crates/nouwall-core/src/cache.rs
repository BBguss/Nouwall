//! A folder of files that can always be made again, kept below a size limit.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// A name for some content: the same bytes always give the same key.
pub fn content_key(parts: &[&[u8]]) -> String {
    // FNV-1a with 128 bits.
    let mut hash: u128 = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d;
    let mut add = |b: u8| hash = (hash ^ u128::from(b)).wrapping_mul(0x0000_0000_0100_0000_0000_0000_0000_013b);
    for part in parts {
        (part.len() as u64).to_le_bytes().iter().for_each(|b| add(*b));
        part.iter().for_each(|b| add(*b));
    }
    format!("{hash:032x}")
}

#[derive(Debug, Clone)]
pub struct DiskCache {
    dir: PathBuf,
    max_files: usize,
    max_bytes: u64,
}

impl DiskCache {
    pub fn new(dir: impl Into<PathBuf>, max_files: usize, max_bytes: u64) -> Self {
        Self { dir: dir.into(), max_files, max_bytes }
    }

    fn path(&self, key: &str) -> Option<PathBuf> {
        let plain = !key.is_empty() && key.bytes().all(|b| b.is_ascii_alphanumeric());
        plain.then(|| self.dir.join(format!("{key}.bin")))
    }

    pub fn get(&self, key: &str) -> Option<Vec<u8>> {
        let path = self.path(key)?;
        let bytes = fs::read(&path).ok().filter(|b| !b.is_empty())?;
        // The date is the last use; the oldest files go first.
        let _ = fs::File::options().write(true).open(&path).and_then(|f| f.set_modified(SystemTime::now()));
        Some(bytes)
    }

    pub fn put(&self, key: &str, bytes: &[u8]) -> io::Result<()> {
        let path = self.path(key).ok_or(io::ErrorKind::InvalidInput)?;
        if bytes.len() as u64 > self.max_bytes {
            return Ok(());
        }
        fs::create_dir_all(&self.dir)?;
        let tmp = self.dir.join(format!("{key}.{}.tmp", std::process::id()));
        if let Err(e) = fs::write(&tmp, bytes).and_then(|()| fs::rename(&tmp, &path)) {
            let _ = fs::remove_file(&tmp);
            return Err(e);
        }
        self.trim(&path);
        Ok(())
    }

    pub fn remove(&self, key: &str) {
        if let Some(p) = self.path(key) {
            let _ = fs::remove_file(p);
        }
    }

    /// Delete the files not used for the longest time until the limits hold.
    fn trim(&self, keep: &Path) {
        let Ok(dir) = fs::read_dir(&self.dir) else { return };
        let mut files: Vec<(SystemTime, u64, PathBuf)> = dir
            .flatten()
            .filter_map(|e| {
                let m = e.metadata().ok().filter(|m| m.is_file())?;
                Some((m.modified().unwrap_or(SystemTime::UNIX_EPOCH), m.len(), e.path()))
            })
            .collect();
        files.sort();
        let mut bytes: u64 = files.iter().map(|f| f.1).sum();
        let mut count = files.len();
        for (_, size, path) in files.iter().filter(|f| f.2 != keep) {
            if count <= self.max_files && bytes <= self.max_bytes {
                break;
            }
            if fs::remove_file(path).is_ok() {
                count -= 1;
                bytes -= size;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Self {
            let d = std::env::temp_dir().join(format!("nouwall-cache-{}-{name}", std::process::id()));
            let _ = fs::remove_dir_all(&d);
            Dir(d)
        }
        fn age(&self, key: &str, seconds: u64) {
            let f = fs::File::options().write(true).open(self.0.join(format!("{key}.bin"))).unwrap();
            f.set_modified(SystemTime::now() - Duration::from_secs(seconds)).unwrap();
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn keys_depend_on_content_and_borders() {
        assert_eq!(content_key(&[b"a", b"b"]), content_key(&[b"a", b"b"]));
        assert_ne!(content_key(&[b"ab", b""]), content_key(&[b"a", b"b"]));
        assert_eq!(content_key(&[b""]).len(), 32);
    }

    #[test]
    fn keeps_files_until_there_are_too_many() {
        let d = Dir::new("count");
        let c = DiskCache::new(&d.0, 2, 1000);
        assert_eq!(c.get("a"), None);
        c.put("a", b"1").unwrap();
        c.put("b", b"2").unwrap();
        d.age("a", 50);
        d.age("b", 100);
        c.put("c", b"3").unwrap();
        assert_eq!((c.get("a"), c.get("b"), c.get("c")), (Some(b"1".to_vec()), None, Some(b"3".to_vec())));
    }

    #[test]
    fn reading_makes_a_file_recent_and_size_is_bounded() {
        let d = Dir::new("size");
        let c = DiskCache::new(&d.0, 100, 10);
        c.put("a", b"1234").unwrap();
        c.put("b", b"1234").unwrap();
        d.age("a", 100);
        d.age("b", 50);
        assert!(c.get("a").is_some());
        c.put("c", b"1234").unwrap();
        assert!(c.get("a").is_some() && c.get("b").is_none() && c.get("c").is_some());
        c.put("huge", &[0; 11]).unwrap();
        assert!(c.get("huge").is_none() && c.get("c").is_some());
        c.remove("c");
        assert!(c.get("c").is_none());
    }

    #[test]
    fn a_key_cannot_leave_the_folder() {
        let d = Dir::new("path");
        let c = DiskCache::new(&d.0, 2, 100);
        assert!(c.put("../x", b"1").is_err() && c.put("", b"1").is_err());
        assert!(c.get("../x").is_none());
    }
}
