//! File paths.

use std::path::{Path, PathBuf};

/// `std::fs::canonicalize` without Windows' verbatim prefix (`\\?\C:\x`
/// becomes `C:\x`, `\\?\UNC\srv\x` becomes `\\srv\x`), so paths compare
/// with, and print like, the paths users write, and joining a relative path
/// written with `/` (`metadata/rdbms`) works: in a verbatim path `/` is not
/// a separator.
pub fn canonicalize(p: &Path) -> std::io::Result<PathBuf> {
    let c = std::fs::canonicalize(p)?;
    if cfg!(windows) {
        let s = c.to_string_lossy();
        if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
            return Ok(PathBuf::from(format!(r"\\{rest}")));
        }
        if let Some(rest) = s.strip_prefix(r"\\?\")
            && rest.as_bytes().get(1) == Some(&b':')
        {
            return Ok(PathBuf::from(rest));
        }
    }
    Ok(c)
}

/// A relative path written with `/` on every platform
/// (`pipelines/01-load.hpl`), for reports.
pub fn slashed(p: &Path) -> PathBuf {
    PathBuf::from(
        p.components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slashes() {
        let p: PathBuf = ["pipelines", "a.hpl"].iter().collect();
        assert_eq!(slashed(&p).to_string_lossy(), "pipelines/a.hpl");
    }

    #[test]
    fn canonical_paths_join_with_slashes() {
        let d = canonicalize(Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap();
        assert!(!d.to_string_lossy().starts_with(r"\\?\"));
        assert!(d.join("src/paths.rs").exists());
    }
}
