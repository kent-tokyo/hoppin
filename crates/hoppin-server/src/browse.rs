//! One folder of the folder `hoppin serve` was started in, to pick a file or
//! a folder for a step's setting. Nothing outside it is listed.

use std::path::{Component, Path};

use serde::Serialize;

/// Most entries listed for one folder.
const MAX_ENTRIES: usize = 1000;

#[derive(Debug, Serialize)]
pub struct Entry {
    pub name: String,
    /// Relative to the start folder, with `/`: what a setting holds.
    pub path: String,
    pub dir: bool,
    pub size: u64,
}

/// Answer of `GET /api/browse`.
#[derive(Debug, Serialize)]
pub struct Listing {
    /// The folder listed, relative to the start folder; empty for itself.
    pub dir: String,
    /// Folders first, then files, each by name.
    pub entries: Vec<Entry>,
    /// The folder holds more than [`MAX_ENTRIES`].
    pub more: bool,
}

/// Lists `rel` under `base`. Hidden entries are left out.
pub fn list(base: &Path, rel: &str) -> Result<Listing, String> {
    let outside = || format!("`{rel}` is not a folder under the folder hoppin serve runs in");
    let parts = Path::new(rel)
        .components()
        .map(|c| match c {
            Component::Normal(n) => Ok(n.to_string_lossy().into_owned()),
            _ => Err(outside()),
        })
        .collect::<Result<Vec<_>, _>>()?;
    let dir = parts.join("/");
    let root = base.canonicalize().map_err(|e| e.to_string())?;
    // A link may lead elsewhere: compare where the folder really is.
    let here = root.join(&dir).canonicalize().map_err(|_| outside())?;
    if !here.starts_with(&root) {
        return Err(outside());
    }
    let mut entries: Vec<Entry> = std::fs::read_dir(&here)
        .map_err(|e| e.to_string())?
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                return None;
            }
            let real = e.path().canonicalize().ok()?;
            if !real.starts_with(&root) {
                return None;
            }
            let meta = std::fs::metadata(real).ok()?;
            Some(Entry {
                path: if dir.is_empty() {
                    name.clone()
                } else {
                    format!("{dir}/{name}")
                },
                name,
                dir: meta.is_dir(),
                size: meta.len(),
            })
        })
        .collect();
    entries.sort_by(|a, b| b.dir.cmp(&a.dir).then_with(|| a.name.cmp(&b.name)));
    let more = entries.len() > MAX_ENTRIES;
    entries.truncate(MAX_ENTRIES);
    Ok(Listing { dir, entries, more })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_only_inside_the_start_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().join("work");
        std::fs::create_dir_all(base.join("data")).unwrap();
        std::fs::write(base.join("data/売上.csv"), "a\n").unwrap();
        std::fs::write(base.join(".env"), "x").unwrap();
        std::fs::write(tmp.path().join("secret"), "x").unwrap();

        let top = list(&base, "").unwrap();
        let names: Vec<_> = top.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["data"]);
        assert_eq!(
            list(&base, "data").unwrap().entries[0].path,
            "data/売上.csv"
        );
        for bad in ["..", "data/../..", "/", "missing"] {
            assert!(list(&base, bad).is_err(), "{bad}");
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(tmp.path(), base.join("up")).unwrap();
            assert!(list(&base, "up").is_err());
            assert_eq!(list(&base, "").unwrap().entries.len(), 1);
        }
    }
}
