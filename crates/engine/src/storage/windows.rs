//! Windows storage backend.
//!
//! `FILE_FLAG_WRITE_THROUGH` stops the cache manager from accumulating
//! gigabytes of dirty pages for a 20 GB download, which is what causes the
//! classic "fast then frozen" IDM behaviour on NTFS. `SetFileValidData` gives
//! instant cluster allocation when the process holds SeManageVolumePrivilege.

use std::fs::{File, OpenOptions};
use std::io;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::Path;

use windows_sys::Win32::Storage::FileSystem::{SetFileValidData, FILE_FLAG_WRITE_THROUGH};

/// Open (and optionally create) the target with write-through semantics.
pub fn open(path: &Path, create: bool) -> io::Result<File> {
    let mut opts = OpenOptions::new();
    opts.read(true)
        .write(true)
        .custom_flags(FILE_FLAG_WRITE_THROUGH);
    if create {
        opts.create(true);
    }
    opts.open(path)
}

/// Mark already-allocated clusters as valid data, skipping the zero-fill pass.
///
/// This requires SeManageVolumePrivilege; without it the call fails and NTFS
/// keeps the set_len zero fill, which is correct but slower.
pub fn preallocate(file: &File, len: u64) -> io::Result<()> {
    if len == 0 {
        return Ok(());
    }
    let handle = file.as_raw_handle();
    let ok = unsafe { SetFileValidData(handle as _, len as i64) };
    if ok == 0 {
        tracing::debug!(
            error = %io::Error::last_os_error(),
            "SetFileValidData unavailable; relying on set_len"
        );
    }
    Ok(())
}
