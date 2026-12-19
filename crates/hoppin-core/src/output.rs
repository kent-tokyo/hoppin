//! Safe output files.
//!
//! Two rules keep a run from destroying its own input:
//!
//! 1. [`check_paths`] refuses a run where an output is one of the inputs or two
//!    outputs are the same file, however the paths are spelled: relative or
//!    absolute, through a symlink or a hard link, or in another letter case
//!    on a case-insensitive file system.
//! 2. [`OutputFile`] writes to a temporary file next to the target and only
//!    replaces the target in [`OutputFile::commit`]. A run that fails, or is
//!    stopped, leaves the target as it was.

use std::fmt;
use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Why [`check_paths`] refused a set of paths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PathConflict {
    /// An output would overwrite an input.
    OutputIsInput { output: PathBuf, input: PathBuf },
    /// Two outputs are the same file.
    SameOutput { first: PathBuf, second: PathBuf },
}

impl fmt::Display for PathConflict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PathConflict::OutputIsInput { output, input } => write!(
                f,
                "output {} is the input file {}; choose another output path",
                output.display(),
                input.display()
            ),
            PathConflict::SameOutput { first, second } => write!(
                f,
                "outputs {} and {} are the same file; give each output its own path",
                first.display(),
                second.display()
            ),
        }
    }
}

impl std::error::Error for PathConflict {}

/// Checks that no output is an input and that all outputs differ.
pub fn check_paths(inputs: &[&Path], outputs: &[&Path]) -> Result<(), PathConflict> {
    for (i, out) in outputs.iter().enumerate() {
        for input in inputs {
            if same_file(out, input) {
                return Err(PathConflict::OutputIsInput {
                    output: out.to_path_buf(),
                    input: input.to_path_buf(),
                });
            }
        }
        for other in &outputs[..i] {
            if same_file(out, other) {
                return Err(PathConflict::SameOutput {
                    first: other.to_path_buf(),
                    second: out.to_path_buf(),
                });
            }
        }
    }
    Ok(())
}

/// Whether two paths name the same file.
///
/// Existing files are compared by identity (device and inode on Unix, the
/// resolved path elsewhere). Paths that do not exist yet are compared by
/// their resolved parent folder and file name, ignoring letter case: on a
/// case-sensitive file system this refuses `a.csv` next to `A.csv`, which is
/// the safe side.
pub fn same_file(a: &Path, b: &Path) -> bool {
    if let (Ok(ma), Ok(mb)) = (fs::metadata(a), fs::metadata(b)) {
        if let Some(same) = same_identity(&ma, &mb) {
            return same;
        }
        if let (Ok(ca), Ok(cb)) = (fs::canonicalize(a), fs::canonicalize(b)) {
            return ca == cb || fold(&ca) == fold(&cb);
        }
    }
    match (resolve(a), resolve(b)) {
        (Some(ra), Some(rb)) => fold(&ra) == fold(&rb),
        _ => a == b,
    }
}

#[cfg(unix)]
fn same_identity(a: &fs::Metadata, b: &fs::Metadata) -> Option<bool> {
    use std::os::unix::fs::MetadataExt;
    Some(a.dev() == b.dev() && a.ino() == b.ino())
}

#[cfg(not(unix))]
fn same_identity(_: &fs::Metadata, _: &fs::Metadata) -> Option<bool> {
    None
}

/// The absolute path with symlinks in the existing part resolved.
fn resolve(p: &Path) -> Option<PathBuf> {
    if let Ok(c) = fs::canonicalize(p) {
        return Some(c);
    }
    let name = p.file_name()?;
    let parent = match p.parent() {
        Some(d) if !d.as_os_str().is_empty() => d.to_path_buf(),
        _ => PathBuf::from("."),
    };
    Some(resolve(&parent)?.join(name))
}

fn fold(p: &Path) -> String {
    p.to_string_lossy().to_lowercase()
}

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// A file written under a temporary name and moved into place on
/// [`commit`](OutputFile::commit). Dropping it without committing removes
/// the temporary file and leaves the target untouched.
pub struct OutputFile {
    target: PathBuf,
    temp: PathBuf,
    writer: Option<BufWriter<File>>,
}

impl OutputFile {
    /// Creates the temporary file in the target's folder, so the final rename
    /// stays on one file system.
    pub fn create(target: impl AsRef<Path>) -> io::Result<OutputFile> {
        let target = target.as_ref().to_path_buf();
        let name = target
            .file_name()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "not a file path"))?;
        let dir = match target.parent() {
            Some(d) if !d.as_os_str().is_empty() => d.to_path_buf(),
            _ => PathBuf::from("."),
        };
        loop {
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let temp = dir.join(format!(
                ".{}.hoppin-{}-{n}.tmp",
                name.to_string_lossy(),
                std::process::id()
            ));
            match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temp)
            {
                Ok(f) => {
                    return Ok(OutputFile {
                        target,
                        temp,
                        writer: Some(BufWriter::new(f)),
                    });
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
    }

    /// The path the file will have after [`commit`](OutputFile::commit).
    pub fn target(&self) -> &Path {
        &self.target
    }

    /// Sets the staged file's modification time before it is committed.
    pub fn set_modified(&mut self, modified: std::time::SystemTime) -> io::Result<()> {
        let writer = self.writer.as_mut().expect("writer present until commit");
        writer.flush()?;
        writer
            .get_ref()
            .set_times(std::fs::FileTimes::new().set_modified(modified))
    }

    /// Flushes, syncs and moves the file into place, replacing any file there.
    pub fn commit(mut self) -> io::Result<()> {
        let writer = self.writer.take().expect("writer present until commit");
        let file = writer.into_inner().map_err(|e| e.into_error())?;
        file.sync_all()?;
        drop(file);
        fs::rename(&self.temp, &self.target)
    }
}

impl Write for OutputFile {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.writer.as_mut().expect("not committed").write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.writer.as_mut().expect("not committed").flush()
    }
}

impl Drop for OutputFile {
    fn drop(&mut self) {
        if self.writer.take().is_some() {
            let _ = fs::remove_file(&self.temp);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tempdir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("hoppin-output-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn same_path_spelled_differently() {
        let d = tempdir("spell");
        let f = d.join("in.csv");
        fs::write(&f, "a\n").unwrap();
        let dotted = d.join(".").join("in.csv");
        assert!(same_file(&f, &dotted));
        let back = d.join("sub").join("..").join("in.csv");
        fs::create_dir_all(d.join("sub")).unwrap();
        assert!(same_file(&f, &back));
        assert!(!same_file(&f, &d.join("out.csv")));
        assert!(check_paths(&[&f], &[&dotted]).is_err());
    }

    #[test]
    fn new_outputs_compared_ignoring_case() {
        let d = tempdir("case");
        let a = d.join("Out.csv");
        let b = d.join("out.CSV");
        assert!(same_file(&a, &b));
        assert_eq!(
            check_paths(&[], &[&a, &b]),
            Err(PathConflict::SameOutput {
                first: a.clone(),
                second: b.clone()
            })
        );
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_and_hard_links_are_the_same_file() {
        let d = tempdir("links");
        let f = d.join("in.csv");
        fs::write(&f, "a\n").unwrap();
        let sym = d.join("sym.csv");
        std::os::unix::fs::symlink(&f, &sym).unwrap();
        let hard = d.join("hard.csv");
        fs::hard_link(&f, &hard).unwrap();
        assert!(same_file(&f, &sym));
        assert!(same_file(&f, &hard));
        let linked_dir = d.join("linkdir");
        std::os::unix::fs::symlink(&d, &linked_dir).unwrap();
        assert!(same_file(&f, &linked_dir.join("in.csv")));
        // A new file in a symlinked folder.
        assert!(same_file(&d.join("new.csv"), &linked_dir.join("new.csv")));
    }

    #[test]
    fn output_replaces_target_only_on_commit() {
        let d = tempdir("commit");
        let t = d.join("t.csv");
        fs::write(&t, "old").unwrap();
        let mut o = OutputFile::create(&t).unwrap();
        o.write_all(b"new").unwrap();
        assert_eq!(fs::read(&t).unwrap(), b"old");
        o.commit().unwrap();
        assert_eq!(fs::read(&t).unwrap(), b"new");
        assert_eq!(fs::read_dir(&d).unwrap().count(), 1, "no temp file left");
    }

    #[test]
    fn dropped_output_leaves_target_and_no_temp() {
        let d = tempdir("drop");
        let t = d.join("t.csv");
        fs::write(&t, "old").unwrap();
        {
            let mut o = OutputFile::create(&t).unwrap();
            o.write_all(b"partial").unwrap();
        }
        assert_eq!(fs::read(&t).unwrap(), b"old");
        assert_eq!(fs::read_dir(&d).unwrap().count(), 1);
    }

    #[test]
    fn relative_target_without_folder() {
        let o = OutputFile::create(Path::new("")).err();
        assert!(o.is_some());
    }
}
