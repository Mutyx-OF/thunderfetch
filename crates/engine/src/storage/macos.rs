//! macOS storage backend.
//!
//! Large sequential writes normally push clean pages through the unified
//! buffer cache, which evicts useful application memory and then stalls on
//! writeback. `F_NOCACHE` removes that hop, so the bytes go straight to the
//! NVMe device. `F_PREALLOCATE` reserves contiguous extents up front.

use std::fs::{File, OpenOptions};
use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::io::AsRawFd;
use std::path::Path;

/// Open (and optionally create) the target file and disable the page cache.
pub fn open(path: &Path, create: bool) -> io::Result<File> {
    let mut opts = OpenOptions::new();
    opts.read(true).write(true).mode(0o644);
    if create {
        opts.create(true);
    }
    let file = opts.open(path)?;

    // F_NOCACHE tells the kernel not to retain this file in the unified cache.
    // A failure is not fatal: the write path is still correct.
    let rc = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_NOCACHE, 1) };
    if rc == -1 {
        tracing::debug!(
            path = %path.display(),
            error = %io::Error::last_os_error(),
            "F_NOCACHE rejected; continuing with the buffer cache"
        );
    }
    Ok(file)
}

/// Reserve contiguous disk extents before the file is sized.
///
/// Tries `F_ALLOCATECONTIG` first and falls back to `F_ALLOCATEALL`, which
/// still reserves the space, just without the contiguity guarantee.
pub fn preallocate(file: &File, len: u64) -> io::Result<()> {
    if len == 0 {
        return Ok(());
    }
    let fd = file.as_raw_fd();
    let mut store = libc::fstore_t {
        fst_flags: libc::F_ALLOCATECONTIG,
        fst_posmode: libc::F_PEOFPOSMODE,
        fst_offset: 0,
        fst_length: len.min(libc::off_t::MAX as u64) as libc::off_t,
        fst_bytesalloc: 0,
    };

    let contiguous = unsafe { libc::fcntl(fd, libc::F_PREALLOCATE, &mut store) };
    if contiguous != -1 {
        return Ok(());
    }

    let first_error = io::Error::last_os_error();
    store.fst_flags = libc::F_ALLOCATEALL;
    let any = unsafe { libc::fcntl(fd, libc::F_PREALLOCATE, &mut store) };
    if any == -1 {
        return Err(io::Error::new(
            first_error.kind(),
            format!(
                "F_PREALLOCATE failed (contiguous: {first_error}, any: {})",
                io::Error::last_os_error()
            ),
        ));
    }
    Ok(())
}
