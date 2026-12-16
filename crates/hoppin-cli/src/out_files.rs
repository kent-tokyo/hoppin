//! Safe output files for commands that read one file and write others.
//!
//! [`check_distinct`] refuses an output (or reject) path that names the input
//! or another output, also through relative paths, `..`, symlinks and hard
//! links. [`StagedFile`] writes next to its target and renames into place only
//! on [`StagedFile::commit`], so a failed run never leaves a half-written file
//! where the old one was.

use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};

/// The file a path names, as far as it can be resolved: the canonical path of
/// an existing file, else the canonical parent joined with the file name.
fn identity(p: &Path) -> PathBuf {
    if let Ok(real) = fs::canonicalize(p) {
        return real;
    }
    let name = p.file_name().map(PathBuf::from).unwrap_or_default();
    let parent = match p.parent() {
        Some(d) if !d.as_os_str().is_empty() => d,
        _ => Path::new("."),
    };
    fs::canonicalize(parent).map_or_else(|_| p.to_path_buf(), |d| d.join(name))
}

#[cfg(unix)]
fn same_inode(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (fs::metadata(a), fs::metadata(b)) {
        (Ok(x), Ok(y)) => x.dev() == y.dev() && x.ino() == y.ino(),
        _ => false,
    }
}

#[cfg(not(unix))]
fn same_inode(_: &Path, _: &Path) -> bool {
    false
}

fn same(a: &Path, b: &Path) -> bool {
    identity(a) == identity(b) || same_inode(a, b)
}

/// Fails when any of `outputs` (label, path) is the same file as `input` or
/// as another output.
pub fn check_distinct(input: &Path, outputs: &[(&str, &Path)]) -> Result<(), String> {
    for (i, (label, p)) in outputs.iter().enumerate() {
        if same(input, p) {
            return Err(format!(
                "{label} {} is the input file; refusing to overwrite it",
                p.display()
            ));
        }
        for (other, q) in &outputs[..i] {
            if same(p, q) {
                return Err(format!(
                    "{other} and {label} are the same file ({})",
                    p.display()
                ));
            }
        }
    }
    Ok(())
}

/// A file written to a temporary name beside its target and renamed into
/// place by [`commit`](Self::commit). Dropped without a commit, the temporary
/// file is removed and the target is untouched.
pub struct StagedFile {
    target: PathBuf,
    temp: PathBuf,
    writer: Option<BufWriter<File>>,
}

impl StagedFile {
    pub fn create(target: &Path) -> io::Result<StagedFile> {
        let name = target
            .file_name()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "not a file name"))?;
        let mut temp_name = std::ffi::OsString::from(".");
        temp_name.push(name);
        temp_name.push(format!(".hoppin-{}.tmp", std::process::id()));
        let temp = target.with_file_name(temp_name);
        let file = File::create(&temp)?;
        Ok(StagedFile {
            target: target.to_path_buf(),
            temp,
            writer: Some(BufWriter::new(file)),
        })
    }

    /// Flushes, syncs and renames the file into place.
    pub fn commit(mut self) -> io::Result<()> {
        let w = self.writer.take().expect("not committed yet");
        let file = w.into_inner().map_err(io::IntoInnerError::into_error)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&self.temp, &self.target)
    }
}

impl Write for StagedFile {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.writer.as_mut().expect("not committed").write(buf)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.writer.as_mut().expect("not committed").flush()
    }
}

impl Drop for StagedFile {
    fn drop(&mut self) {
        if self.writer.take().is_some() {
            let _ = fs::remove_file(&self.temp);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("hoppin-of-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("sub")).unwrap();
        fs::write(d.join("in.xlsx"), b"data").unwrap();
        d
    }

    #[test]
    fn catches_the_input_under_other_names() {
        let d = dir("names");
        let input = d.join("in.xlsx");
        for alias in [
            d.join("in.xlsx"),
            d.join("sub/../in.xlsx"),
            d.join("./in.xlsx"),
        ] {
            let err = check_distinct(&input, &[("output", &d.join("o.csv")), ("reject", &alias)]);
            assert!(err.unwrap_err().contains("reject"), "{}", alias.display());
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&input, d.join("link.xlsx")).unwrap();
            fs::hard_link(&input, d.join("hard.xlsx")).unwrap();
            for alias in ["link.xlsx", "hard.xlsx"] {
                assert!(check_distinct(&input, &[("output", &d.join(alias))]).is_err());
            }
        }
        // Two outputs naming one (not yet existing) file.
        let err = check_distinct(
            &input,
            &[
                ("output", &d.join("o.csv")),
                ("reject", &d.join("sub/../o.csv")),
            ],
        );
        assert!(err.unwrap_err().contains("same file"));
        assert!(
            check_distinct(
                &input,
                &[("output", &d.join("o.csv")), ("reject", &d.join("r.csv"))]
            )
            .is_ok()
        );
    }

    #[test]
    fn staged_file_replaces_only_on_commit() {
        let d = dir("staged");
        let target = d.join("out.csv");
        fs::write(&target, b"old").unwrap();
        {
            let mut f = StagedFile::create(&target).unwrap();
            f.write_all(b"half").unwrap();
        } // dropped: failed run
        assert_eq!(fs::read(&target).unwrap(), b"old");
        assert_eq!(
            fs::read_dir(&d).unwrap().count(),
            3,
            "temp file left behind"
        );
        let mut f = StagedFile::create(&target).unwrap();
        f.write_all(b"new").unwrap();
        f.commit().unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"new");
    }
}
