//! Direct positional writes into a preallocated target file.
//!
//! Turbofetch never writes chunk files and never concatenates: the destination
//! is sized once, then workers write into their exact final offsets through a
//! shared file handle. That removes the merge pass that dominates IDM's wall
//! clock time on multi-gigabyte downloads.
//!
//! Platform backends:
//! - macOS: `F_NOCACHE` (page-cache bypass) and `F_PREALLOCATE` (contiguous).
//! - Windows: `FILE_FLAG_WRITE_THROUGH` and best-effort `SetFileValidData`.
//! - Other Unix: `posix_fallocate`-free fallback using `set_len`.

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::{EngineError, Result};

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos as platform;

#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
use windows as platform;

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
mod platform {
    //! Portable fallback used by the CLI on Linux.
    use std::fs::{File, OpenOptions};
    use std::io;
    use std::path::Path;

    /// Open or create the target file.
    pub fn open(path: &Path, create: bool) -> io::Result<File> {
        let mut opts = OpenOptions::new();
        opts.read(true).write(true);
        if create {
            opts.create(true);
        }
        opts.open(path)
    }

    /// Advisory preallocation is a no-op here; `set_len` still reserves.
    pub fn preallocate(_file: &File, _len: u64) -> io::Result<()> {
        Ok(())
    }
}

/// Hash algorithms supported for post-download verification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChecksumAlgorithm {
    /// SHA-256, streamed in 1 MiB blocks.
    Sha256,
    /// MD5, kept for legacy mirrors.
    Md5,
}

impl ChecksumAlgorithm {
    /// Parse a checksum name from user input.
    pub fn parse(name: &str) -> Option<Self> {
        match name.to_ascii_lowercase().as_str() {
            "sha256" | "sha-256" => Some(Self::Sha256),
            "md5" => Some(Self::Md5),
            _ => None,
        }
    }
}

/// A preallocated destination file with concurrent positional writes.
pub struct DirectFile {
    file: Arc<File>,
    path: PathBuf,
    len: u64,
}

impl DirectFile {
    /// Create (or truncate) `path` and reserve `len` bytes.
    pub fn create(path: &Path, len: u64) -> Result<Self> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        let file = platform::open(path, true)?;
        // Reserve extents before sizing so the filesystem cannot fragment a
        // 20 GB stream into scattered clusters.
        if let Err(error) = platform::preallocate(&file, len) {
            tracing::warn!(path = %path.display(), %error, "preallocation failed; falling back to set_len");
        }
        file.set_len(len)?;
        Ok(Self {
            file: Arc::new(file),
            path: path.to_path_buf(),
            len,
        })
    }

    /// Open an existing preallocated file for resume.
    pub fn open(path: &Path, len: u64) -> Result<Self> {
        let file = platform::open(path, false)?;
        Ok(Self {
            file: Arc::new(file),
            path: path.to_path_buf(),
            len,
        })
    }

    /// Destination path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Reserved length in bytes.
    pub fn len(&self) -> u64 {
        self.len
    }

    /// True when the file reserves no bytes.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Shared handle, cheap to clone into `spawn_blocking` closures.
    pub fn handle(&self) -> Arc<File> {
        Arc::clone(&self.file)
    }

    /// Write `buf` at an absolute offset without seeking.
    ///
    /// Concurrent calls from different tasks are safe: each write targets
    /// disjoint byte ranges, so the kernel serialises nothing but page faults.
    pub fn write_at(&self, buf: &[u8], offset: u64) -> Result<()> {
        write_all_at(&self.file, buf, offset)?;
        Ok(())
    }

    /// Flush kernel page cache to the device.
    pub fn sync(&self) -> Result<()> {
        self.file.sync_all()?;
        Ok(())
    }

    /// Validate the resulting size and flush.
    pub fn finalize(&self) -> Result<()> {
        let actual = self.file.metadata()?.len();
        if self.len > 0 && actual < self.len {
            return Err(EngineError::SizeMismatch {
                expected: self.len,
                actual,
            });
        }
        self.sync()
    }
}

/// Write the whole buffer at `offset` using positional writes.
#[inline]
fn write_all_at(file: &File, buf: &[u8], offset: u64) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileExt;
        file.write_all_at(buf, offset)
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileExt;
        let mut written = 0usize;
        while written < buf.len() {
            let n = file.seek_write(&buf[written..], offset + written as u64)?;
            if n == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::WriteZero,
                    "seek_write returned 0 bytes",
                ));
            }
            written += n;
        }
        Ok(())
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (file, buf, offset);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "positional writes unavailable on this platform",
        ))
    }
}

/// Stream a file through SHA-256 or MD5 and return the lowercase hex digest.
pub fn checksum_file(path: &Path, algorithm: ChecksumAlgorithm) -> Result<String> {
    let mut file = File::open(path)?;
    let mut buffer = vec![0u8; 1024 * 1024];
    match algorithm {
        ChecksumAlgorithm::Sha256 => {
            let mut hasher = Sha256::new();
            loop {
                let read = file.read(&mut buffer)?;
                if read == 0 {
                    break;
                }
                hasher.update(&buffer[..read]);
            }
            Ok(hex::encode(hasher.finalize()))
        }
        ChecksumAlgorithm::Md5 => {
            use md5::Md5;
            let mut hasher = Md5::new();
            loop {
                let read = file.read(&mut buffer)?;
                if read == 0 {
                    break;
                }
                hasher.update(&buffer[..read]);
            }
            Ok(hex::encode(hasher.finalize()))
        }
    }
}

/// Category folder for a filename, matching the sidebar filters.
pub fn category_for(filename: &str) -> &'static str {
    let ext = filename
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "mp4" | "mkv" | "mov" | "avi" | "webm" | "m4v" => "Video",
        "iso" | "img" | "dmg" => "ISOs",
        "zip" | "tar" | "gz" | "xz" | "7z" | "rar" | "xip" | "bz2" | "zst" => "Archives",
        "exe" | "msi" | "pkg" | "deb" | "rpm" | "appimage" => "Software",
        _ => "Other",
    }
}

/// Final path for a completed file, optionally sorted into a category folder.
pub fn destination_for(base: &Path, filename: &str, categorize: bool) -> PathBuf {
    if categorize {
        base.join(category_for(filename)).join(filename)
    } else {
        base.join(filename)
    }
}

/// Move a completed file into its category folder, returning the new path.
///
/// A cross-device move falls back to copy + remove.
pub fn place_file(from: &Path, to: &Path) -> Result<PathBuf> {
    if from == to {
        return Ok(to.to_path_buf());
    }
    if let Some(parent) = to.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    match fs::rename(from, to) {
        Ok(()) => Ok(to.to_path_buf()),
        Err(rename_error) => {
            // A rename across filesystems fails with EXDEV; copy then unlink.
            match fs::copy(from, to) {
                Ok(_) => {
                    fs::remove_file(from)?;
                    Ok(to.to_path_buf())
                }
                Err(_) => Err(EngineError::Io(rename_error)),
            }
        }
    }
}

/// Expand a leading `~` to the platform home directory.
pub fn expand_home(path: &str) -> PathBuf {
    if let Some(rest) = path.strip_prefix("~/") {
        if let Some(home) = home_dir() {
            return home.join(rest);
        }
    }
    PathBuf::from(path)
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").map(PathBuf::from))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn positional_writes_land_at_exact_offsets() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("payload.bin");
        let target = DirectFile::create(&path, 64).expect("create");
        target.write_at(b"hello", 0).expect("write head");
        target.write_at(b"world", 32).expect("write tail");
        target.finalize().expect("finalize");

        let mut contents = Vec::new();
        File::open(&path)
            .expect("open")
            .read_to_end(&mut contents)
            .expect("read");
        assert_eq!(contents.len(), 64);
        assert_eq!(&contents[..5], b"hello");
        assert_eq!(&contents[32..37], b"world");
        assert_eq!(&contents[5..32], &[0u8; 27]);
    }

    #[test]
    fn preallocated_writes_survive_on_this_platform() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("note.txt");
        let payload = vec![b'x'; 4 * 1024];
        let target = DirectFile::create(&path, payload.len() as u64).expect("create");
        target.write_at(&payload, 0).expect("write");
        target.finalize().expect("finalize");
        let contents = fs::read(&path).expect("read");
        assert_eq!(contents.len(), payload.len());
        assert_eq!(contents, payload);
    }

    #[test]
    fn categorization_routes_known_extensions() {
        assert_eq!(category_for("ubuntu.iso"), "ISOs");
        assert_eq!(category_for("movie.MKV"), "Video");
        assert_eq!(category_for("toolchain.tar.gz"), "Archives");
        assert_eq!(category_for("installer.dmg"), "ISOs");
        assert_eq!(category_for("notes.txt"), "Other");
    }

    #[test]
    fn checksum_matches_known_sha256() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("abc.txt");
        fs::write(&path, b"abc").expect("write");
        let digest = checksum_file(&path, ChecksumAlgorithm::Sha256).expect("hash");
        assert_eq!(
            digest,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
