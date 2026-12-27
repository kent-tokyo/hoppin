//! Compressed input files: `.zip`, `.gz` and `.zst` are unpacked into a
//! temporary folder and read as the file inside.
//!
//! A zip with one file is read as that file. With several, the one to read
//! is named after `!`: `orders.zip!2026/売上.csv`. CSV files ending in `.gz`
//! are not handled here: the CSV reader unpacks them as it goes.

use std::fs::File;
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};

use hoppin_core::data::{DataError, Item, RecordSource, Schema};
use hoppin_encoding::{TextEncoding, decode_strict};

/// An unpacked file larger than this is refused (a zip bomb would otherwise
/// fill the disk).
const LIMIT: u64 = 16 << 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Zip,
    Gzip,
    Zstd,
}

fn kind(name: &str) -> Option<Kind> {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".zip") {
        Some(Kind::Zip)
    } else if lower.ends_with(".gz") {
        Some(Kind::Gzip)
    } else if lower.ends_with(".zst") {
        Some(Kind::Zstd)
    } else {
        None
    }
}

/// `dir/a.zip!sales.csv` is the archive `dir/a.zip` and the entry
/// `sales.csv`.
pub(crate) fn split(path: &str) -> (&str, Option<&str>) {
    // ASCII lower case keeps byte positions.
    match path.to_ascii_lowercase().find(".zip!") {
        Some(i) => (&path[..i + 4], Some(&path[i + 5..])),
        None => (path, None),
    }
}

/// Whether reading `path` needs it unpacked first. `csv`: the CSV reader
/// unpacks `.gz` itself.
pub(crate) fn needs_unpacking(path: &Path, csv: bool) -> bool {
    let text = path.to_string_lossy();
    let (archive, entry) = split(&text);
    entry.is_some() || matches!(kind(archive), Some(k) if !(csv && k == Kind::Gzip))
}

/// The unpacked file, removed when this is dropped.
pub(crate) struct Unpacked {
    pub path: PathBuf,
    _dir: tempfile::TempDir,
}

pub(crate) fn unpack(path: &Path) -> Result<Unpacked, String> {
    let text = path.to_string_lossy();
    let (archive, entry) = split(&text);
    let archive = Path::new(archive);
    if !archive.is_file() {
        return Err("the file does not exist".into());
    }
    let dir = tempfile::Builder::new()
        .prefix("hoppin-unpack-")
        .tempdir()
        .map_err(|e| format!("cannot create a temporary folder: {e}"))?;
    let name = archive
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let file = File::open(archive).map_err(|e| e.to_string())?;
    let out = match kind(&name) {
        Some(Kind::Zip) => unzip(file, entry, dir.path())?,
        Some(k) => {
            // `sales.csv.gz` holds `sales.csv`.
            let inner = name.rsplit_once('.').map_or(name.as_str(), |(s, _)| s);
            let out = dir.path().join(inner);
            let reader: Box<dyn Read> = match k {
                Kind::Gzip => Box::new(flate2::bufread::MultiGzDecoder::new(BufReader::new(file))),
                _ => Box::new(
                    zstd::stream::read::Decoder::new(file)
                        .map_err(|e| format!("not a zstd file: {e}"))?,
                ),
            };
            copy(reader, &out, LIMIT)?;
            out
        }
        None => return Err("not a .zip, .gz or .zst file".into()),
    };
    Ok(Unpacked {
        path: out,
        _dir: dir,
    })
}

fn copy(reader: impl Read, out: &Path, limit: u64) -> Result<(), String> {
    let mut file = File::create(out).map_err(|e| format!("cannot unpack: {e}"))?;
    let mut reader = reader.take(limit + 1);
    let n = std::io::copy(&mut reader, &mut file).map_err(|e| format!("cannot unpack: {e}"))?;
    if n > limit {
        return Err(format!(
            "it unpacks to more than {} GB; unpack it yourself and read the result",
            limit >> 30
        ));
    }
    file.flush().map_err(|e| format!("cannot unpack: {e}"))
}

/// A zip entry's name: UTF-8, else the code page of the machine that made
/// the zip (Japanese Windows writes CP932 without saying so).
fn entry_name(raw: &[u8]) -> String {
    if let Ok(s) = std::str::from_utf8(raw) {
        return s.to_string();
    }
    ["cp932", "gb18030"]
        .iter()
        .filter_map(|e| e.parse::<TextEncoding>().ok())
        .find_map(|e| decode_strict(raw, e).ok())
        .unwrap_or_else(|| String::from_utf8_lossy(raw).into_owned())
}

/// The file name an entry is unpacked to: never a path, so that an entry
/// cannot be written outside the folder.
fn base_name(entry: &str) -> &str {
    let name = entry.rsplit(['/', '\\']).next().unwrap_or(entry);
    if matches!(name, "" | "." | "..") {
        "entry"
    } else {
        name
    }
}

fn stem(entry: &str) -> &str {
    entry.rsplit_once('.').map_or(entry, |(s, _)| s)
}

fn unzip(file: File, wanted: Option<&str>, dir: &Path) -> Result<PathBuf, String> {
    let mut zip = zip::ZipArchive::new(BufReader::new(file))
        .map_err(|e| format!("not a readable zip file: {e}"))?;
    let mut names = Vec::new();
    for i in 0..zip.len() {
        let entry = zip.by_index_raw(i).map_err(|e| e.to_string())?;
        let name = entry_name(entry.name_raw());
        // macOS adds `__MACOSX/` copies of every file.
        if !entry.is_dir() && !name.starts_with("__MACOSX/") && base_name(&name) != ".DS_Store" {
            names.push((i, name));
        }
    }
    let list = |names: &[(usize, String)]| {
        let shown: Vec<&str> = names.iter().take(20).map(|(_, n)| n.as_str()).collect();
        let more = if names.len() > 20 { ", ..." } else { "" };
        format!("{}{more}", shown.join(", "))
    };
    let (index, name) = match wanted {
        Some(w) => names.iter().find(|(_, n)| n == w).ok_or_else(|| {
            format!(
                "the zip has no file `{w}`{}; it has: {}",
                crate::suggest::closest(w, names.iter().map(|(_, n)| n.as_str()))
                    .map(|s| format!(" (did you mean `{s}`?)"))
                    .unwrap_or_default(),
                list(&names)
            )
        })?,
        None => match names.as_slice() {
            [one] => one,
            [] => return Err("the zip has no files".into()),
            _ => {
                return Err(format!(
                    "the zip has {} files; say which to read, as file.zip!name. It has: {}",
                    names.len(),
                    list(&names)
                ));
            }
        },
    };
    // Files beside it with the same name before the extension go with it (a
    // DBF table's memo file).
    let mut used = 0;
    let beside: Vec<(usize, String)> = names
        .iter()
        .filter(|(i, n)| i == index || stem(n) == stem(name))
        .cloned()
        .collect();
    for (i, n) in beside {
        let entry = zip.by_index(i).map_err(|e| {
            format!(
                "cannot read `{n}` from the zip (password protected zips are not supported): {e}"
            )
        })?;
        let size = entry.size();
        used += size;
        if used > LIMIT {
            return Err(format!("it unpacks to more than {} GB", LIMIT >> 30));
        }
        // The size in the zip's table may lie; `copy` stops at the limit.
        copy(entry, &dir.join(base_name(&n)), LIMIT)?;
    }
    Ok(dir.join(base_name(name)))
}

/// A source reading an unpacked file, which lives as long as it does.
pub(crate) struct UnpackedSource {
    pub inner: Box<dyn RecordSource>,
    pub _file: Unpacked,
}

impl RecordSource for UnpackedSource {
    fn schema(&self) -> &Schema {
        self.inner.schema()
    }

    fn next_item(&mut self) -> Result<Option<Item>, DataError> {
        self.inner.next_item()
    }

    fn name(&self) -> String {
        self.inner.name()
    }
}
