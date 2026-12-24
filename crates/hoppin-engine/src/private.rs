//! Temporary files and folders that other users of the computer cannot
//! read or prepare in advance: unpredictable names, created new, and for
//! this user only.

use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

/// A new folder under the system's temporary folder. The caller removes it.
pub(crate) fn dir(prefix: &str) -> io::Result<PathBuf> {
    let mut builder = tempfile::Builder::new();
    builder.prefix(prefix);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    Ok(builder.tempdir()?.keep())
}

/// A new file in `folder`. The caller removes it.
pub(crate) fn file(folder: &Path, prefix: &str) -> io::Result<(File, PathBuf)> {
    tempfile::Builder::new()
        .prefix(prefix)
        .suffix(".tmp")
        .tempfile_in(folder)?
        .keep()
        .map_err(|e| e.error)
}
