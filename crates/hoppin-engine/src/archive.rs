//! Compressed input files and archives (`.zip`, `.7z`, `.lzh`, `.tar` also
//! compressed, `.gz`, `.bz2`, `.xz`, `.zst`) are unpacked into a temporary
//! folder and read as the file inside.
//!
//! An archive with one file is read as that file. With several, the one to
//! read is named after `!`: `orders.zip!2026/売上.csv`. The password of an
//! encrypted zip or 7z is in `HOPPIN_ARCHIVE_PASSWORD`. CSV files ending in
//! `.gz` are not handled here: the CSV reader unpacks them as it goes.

use std::fs::File;
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};

use hoppin_core::data::{DataError, Item, RecordSource, Schema};
use hoppin_encoding::{TextEncoding, decode_strict};

/// Unpacked files larger than this are refused (a zip bomb would otherwise
/// fill the disk).
const LIMIT: u64 = 16 << 30;

const PASSWORD: &str = "HOPPIN_ARCHIVE_PASSWORD";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stream {
    Plain,
    Gzip,
    Bzip2,
    Xz,
    Zstd,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Zip,
    SevenZ,
    Lzh,
    Tar(Stream),
    /// One compressed file.
    Single(Stream),
}

/// The endings of file names, longer ones first.
const ENDINGS: &[(&str, Kind)] = &[
    (".tar.gz", Kind::Tar(Stream::Gzip)),
    (".tar.bz2", Kind::Tar(Stream::Bzip2)),
    (".tar.xz", Kind::Tar(Stream::Xz)),
    (".tar.zst", Kind::Tar(Stream::Zstd)),
    (".tgz", Kind::Tar(Stream::Gzip)),
    (".tbz2", Kind::Tar(Stream::Bzip2)),
    (".txz", Kind::Tar(Stream::Xz)),
    (".tar", Kind::Tar(Stream::Plain)),
    (".zip", Kind::Zip),
    (".7z", Kind::SevenZ),
    (".lzh", Kind::Lzh),
    (".lha", Kind::Lzh),
    (".gz", Kind::Single(Stream::Gzip)),
    (".bz2", Kind::Single(Stream::Bzip2)),
    (".xz", Kind::Single(Stream::Xz)),
    (".zst", Kind::Single(Stream::Zstd)),
];

fn kind(name: &str) -> Option<Kind> {
    let lower = name.to_ascii_lowercase();
    ENDINGS
        .iter()
        .find(|(e, _)| lower.ends_with(e))
        .map(|(_, k)| *k)
}

/// `dir/a.zip!sales.csv` is the archive `dir/a.zip` and the entry
/// `sales.csv`.
pub(crate) fn split(path: &str) -> (&str, Option<&str>) {
    // ASCII lower case keeps byte positions.
    let lower = path.to_ascii_lowercase();
    ENDINGS
        .iter()
        .filter(|(_, k)| !matches!(k, Kind::Single(_)))
        .filter_map(|(e, _)| lower.find(&format!("{e}!")).map(|i| i + e.len()))
        .min()
        .map_or((path, None), |at| (&path[..at], Some(&path[at + 1..])))
}

/// Whether reading `path` needs it unpacked first. `csv`: the CSV reader
/// unpacks `.gz` itself.
pub(crate) fn needs_unpacking(path: &Path, csv: bool) -> bool {
    let text = path.to_string_lossy();
    let (archive, entry) = split(&text);
    entry.is_some() || matches!(kind(archive), Some(k) if !(csv && k == Kind::Single(Stream::Gzip)))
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
    let password = std::env::var(PASSWORD).ok().filter(|p| !p.is_empty());
    let to = dir.path();
    let out = match kind(&name) {
        Some(Kind::Zip) => unzip(archive, entry, to, password.as_deref())?,
        Some(Kind::SevenZ) => unpack_7z(archive, entry, to, password.as_deref())?,
        Some(Kind::Lzh) => unlzh(archive, entry, to)?,
        Some(Kind::Tar(stream)) => untar(archive, stream, entry, to)?,
        Some(Kind::Single(stream)) => {
            // `sales.csv.gz` holds `sales.csv`.
            let inner = name.rsplit_once('.').map_or(name.as_str(), |(s, _)| s);
            let out = to.join(inner);
            copy(open(archive, stream)?, &out, LIMIT)?;
            out
        }
        None => return Err("not a compressed file or archive".into()),
    };
    Ok(Unpacked {
        path: out,
        _dir: dir,
    })
}

/// The bytes of a file, decompressed.
fn open(path: &Path, stream: Stream) -> Result<Box<dyn Read>, String> {
    let file = BufReader::new(File::open(path).map_err(|e| e.to_string())?);
    Ok(match stream {
        Stream::Plain => Box::new(file),
        Stream::Gzip => Box::new(flate2::bufread::MultiGzDecoder::new(file)),
        Stream::Bzip2 => Box::new(bzip2::bufread::MultiBzDecoder::new(file)),
        Stream::Xz => Box::new(lzma_rust2::XzReader::new(file, true)),
        Stream::Zstd => Box::new(
            zstd::stream::read::Decoder::with_buffer(file)
                .map_err(|e| format!("not a zstd file: {e}"))?,
        ),
    })
}

/// Writes `reader` to `out` and returns the bytes written.
fn copy(reader: impl Read, out: &Path, limit: u64) -> Result<u64, String> {
    let mut file = File::create(out).map_err(|e| format!("cannot unpack: {e}"))?;
    let mut reader = reader.take(limit + 1);
    let n = std::io::copy(&mut reader, &mut file).map_err(|e| format!("cannot unpack: {e}"))?;
    if n > limit {
        return Err(too_large());
    }
    file.flush().map_err(|e| format!("cannot unpack: {e}"))?;
    Ok(n)
}

fn too_large() -> String {
    format!(
        "it unpacks to more than {} GB; unpack it yourself and read the result",
        LIMIT >> 30
    )
}

/// A name in an archive: UTF-8, else the code page of the machine that made
/// it (Japanese Windows writes CP932 without saying so).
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

/// The files of an archive by their position in it, and the one to read.
struct Choice {
    name: String,
    /// The positions to unpack: the file, and the files beside it with the
    /// same name before the extension (a DBF table's memo file, the parts of
    /// a shapefile).
    take: Vec<(usize, String)>,
}

fn choose(mut names: Vec<(usize, String)>, wanted: Option<&str>) -> Result<Choice, String> {
    // macOS adds `__MACOSX/` copies of every file.
    names.retain(|(_, n)| !n.starts_with("__MACOSX/") && base_name(n) != ".DS_Store");
    let list = || {
        let shown: Vec<&str> = names.iter().take(20).map(|(_, n)| n.as_str()).collect();
        let more = if names.len() > 20 { ", ..." } else { "" };
        format!("{}{more}", shown.join(", "))
    };
    let (index, name) = match wanted {
        Some(w) => names.iter().find(|(_, n)| n == w).ok_or_else(|| {
            format!(
                "the archive has no file `{w}`{}; it has: {}",
                crate::suggest::closest(w, names.iter().map(|(_, n)| n.as_str()))
                    .map(|s| format!(" (did you mean `{s}`?)"))
                    .unwrap_or_default(),
                list()
            )
        })?,
        None => match names.as_slice() {
            [one] => one,
            [] => return Err("the archive has no files".into()),
            // The parts of one shapefile or table are one choice.
            _ => main_of(&names).ok_or_else(|| {
                format!(
                    "the archive has {} files; say which to read, as archive!name. It has: {}",
                    names.len(),
                    list()
                )
            })?,
        },
    };
    let (index, name) = (*index, name.clone());
    let take = names
        .iter()
        .filter(|(i, n)| *i == index || stem(n) == stem(&name))
        .cloned()
        .collect();
    Ok(Choice { name, take })
}

/// The `.shp` of an archive that holds one shapefile and its parts.
fn main_of(names: &[(usize, String)]) -> Option<&(usize, String)> {
    let mut shp = names
        .iter()
        .filter(|(_, n)| n.to_ascii_lowercase().ends_with(".shp"));
    match (shp.next(), shp.next()) {
        (Some(one), None) if names.iter().all(|(_, n)| n.starts_with(stem(&one.1))) => Some(one),
        _ => None,
    }
}

fn unzip(
    path: &Path,
    wanted: Option<&str>,
    dir: &Path,
    password: Option<&str>,
) -> Result<PathBuf, String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(BufReader::new(file))
        .map_err(|e| format!("not a readable zip file: {e}"))?;
    let mut names = Vec::new();
    for i in 0..zip.len() {
        let entry = zip.by_index_raw(i).map_err(|e| e.to_string())?;
        if !entry.is_dir() {
            names.push((i, entry_name(entry.name_raw())));
        }
    }
    let choice = choose(names, wanted)?;
    let mut left = LIMIT;
    for (i, n) in &choice.take {
        let encrypted = zip.by_index_raw(*i).map_err(|e| e.to_string())?.encrypted();
        let cannot = |e: String| {
            if encrypted {
                format!("cannot read `{n}`: {e}; check the password in {PASSWORD}")
            } else {
                format!("cannot read `{n}` from the zip: {e}")
            }
        };
        let entry = match (encrypted, password) {
            (false, _) => zip.by_index(*i),
            (true, Some(p)) => zip.by_index_decrypt(*i, p.as_bytes()),
            (true, None) => {
                return Err(format!(
                    "`{n}` is protected by a password; put it in {PASSWORD}"
                ));
            }
        }
        .map_err(|e| cannot(e.to_string()))?;
        // The size in the zip's table may lie; `copy` stops at the limit.
        left -= copy(entry, &dir.join(base_name(n)), left).map_err(cannot)?;
    }
    Ok(dir.join(base_name(&choice.name)))
}

fn unpack_7z(
    path: &Path,
    wanted: Option<&str>,
    dir: &Path,
    password: Option<&str>,
) -> Result<PathBuf, String> {
    use sevenz_rust2::{ArchiveReader, Error, Password};
    let cannot = |e: Error| match e {
        Error::PasswordRequired => {
            format!("the 7z file is protected by a password; put it in {PASSWORD}")
        }
        Error::MaybeBadPassword(_) => "cannot read the 7z file".into(),
        e => format!("not a readable 7z file: {e}"),
    };
    // With a wrong password the data only fails to decompress.
    let hint = match password {
        Some(_) => format!("; check the password in {PASSWORD}"),
        None => String::new(),
    };
    let password = password.map_or_else(Password::empty, Password::new);
    let mut reader =
        ArchiveReader::open(path, password).map_err(|e| format!("{}{hint}", cannot(e)))?;
    let names = reader
        .archive()
        .files
        .iter()
        .enumerate()
        .filter(|(_, f)| !f.is_directory && !f.is_anti_item)
        .map(|(i, f)| (i, f.name.clone()))
        .collect();
    let choice = choose(names, wanted)?;
    let mut left = LIMIT;
    let mut done = 0;
    let mut failed = None;
    reader
        .for_each_entries(|entry, data| {
            match choice.take.iter().find(|(_, n)| *n == entry.name) {
                Some((_, n)) if !entry.is_directory => {
                    match copy(data, &dir.join(base_name(n)), left) {
                        Ok(written) => {
                            left -= written;
                            done += 1;
                        }
                        Err(e) => failed = Some(format!("{e}{hint}")),
                    }
                }
                // A solid archive is read in order, wanted or not.
                _ => {
                    std::io::copy(data, &mut std::io::sink())?;
                }
            }
            Ok(failed.is_none() && done < choice.take.len())
        })
        .map_err(|e| format!("not a readable 7z file: {e}{hint}"))?;
    match failed {
        Some(e) => Err(e),
        None if done < choice.take.len() => Err("the 7z file ends too early".into()),
        None => Ok(dir.join(base_name(&choice.name))),
    }
}

fn untar(path: &Path, stream: Stream, wanted: Option<&str>, dir: &Path) -> Result<PathBuf, String> {
    let cannot = |e: std::io::Error| format!("not a readable tar file: {e}");
    // A tar has no table of contents: read once for the names.
    let mut tar = tar::Archive::new(open(path, stream)?);
    let mut names = Vec::new();
    for (i, entry) in tar.entries().map_err(cannot)?.enumerate() {
        let entry = entry.map_err(cannot)?;
        if entry.header().entry_type().is_file() {
            let name = entry_name(&entry.path_bytes());
            names.push((i, name.strip_prefix("./").unwrap_or(&name).to_string()));
        }
    }
    let choice = choose(names, wanted)?;
    let mut tar = tar::Archive::new(open(path, stream)?);
    let mut left = LIMIT;
    let mut done = 0;
    for (i, entry) in tar.entries().map_err(cannot)?.enumerate() {
        let entry = entry.map_err(cannot)?;
        let Some((_, n)) = choice.take.iter().find(|(at, _)| *at == i) else {
            continue;
        };
        let size = entry.size();
        let written = copy(entry, &dir.join(base_name(n)), left)?;
        if written != size {
            return Err(format!("the tar file is cut off in `{n}`"));
        }
        left -= written;
        done += 1;
        if done == choice.take.len() {
            break;
        }
    }
    if done < choice.take.len() {
        return Err("the tar file changed while it was read".into());
    }
    Ok(dir.join(base_name(&choice.name)))
}

/// The path of an LZH entry, from the bytes of the header (the library's own
/// reading of it loses Japanese names).
fn lzh_name(header: &delharc::LhaHeader) -> String {
    let (mut folder, mut file) = (Vec::new(), Vec::new());
    for extra in header.iter_extra() {
        match extra {
            [0x01, data @ ..] => file = data.to_vec(),
            // Folder names are separated by 0xFF.
            [0x02, data @ ..] => {
                for part in data.split(|b| *b == 0xFF).filter(|p| !p.is_empty()) {
                    folder.push(entry_name(part));
                }
            }
            _ => {}
        }
    }
    if file.is_empty() {
        file = header.filename.to_vec();
    }
    folder.push(entry_name(&file));
    folder.join("/").replace('\\', "/")
}

fn unlzh(path: &Path, wanted: Option<&str>, dir: &Path) -> Result<PathBuf, String> {
    let cannot = |e: String| format!("not a readable LZH file: {e}");
    let reader = || -> Result<_, String> {
        let file = BufReader::new(File::open(path).map_err(|e| e.to_string())?);
        delharc::LhaDecodeReader::new(file).map_err(|e| cannot(e.to_string()))
    };
    let mut lzh = reader()?;
    let mut names = Vec::new();
    let mut i = 0;
    loop {
        if lzh.is_present() && !lzh.header().is_directory() {
            names.push((i, lzh_name(lzh.header())));
        }
        i += 1;
        if !lzh.next_file().map_err(|e| cannot(e.to_string()))? {
            break;
        }
    }
    let choice = choose(names, wanted)?;
    let mut lzh = reader()?;
    let mut left = LIMIT;
    let mut done = 0;
    let mut i = 0;
    loop {
        if let Some((_, n)) = choice.take.iter().find(|(at, _)| *at == i) {
            if !lzh.is_decoder_supported() {
                return Err(format!(
                    "`{n}` is compressed by a method that is not supported"
                ));
            }
            let size = lzh.header().original_size;
            let written = copy(&mut lzh, &dir.join(base_name(n)), left)?;
            if written != size || lzh.crc_check().is_err() {
                return Err(format!("the LZH file is damaged in `{n}`"));
            }
            left -= written;
            done += 1;
            if done == choice.take.len() {
                break;
            }
        }
        i += 1;
        if !lzh.next_file().map_err(|e| cannot(e.to_string()))? {
            break;
        }
    }
    if done < choice.take.len() {
        return Err("the LZH file ends too early".into());
    }
    Ok(dir.join(base_name(&choice.name)))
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
