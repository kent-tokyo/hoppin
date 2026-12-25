//! File, download and notification helpers for the actions.

use super::*;

/// `path` with `_1`, `_2`, ... before the extension: the first name that is
/// free.
/// Whether two paths name the same existing file (`./a.csv` and `a.csv`).
pub(super) fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

pub(super) fn free_name(path: &Path) -> PathBuf {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ext = path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    (1..)
        .map(|n| path.with_file_name(format!("{stem}_{n}{ext}")))
        .find(|p| !p.exists())
        .expect("a free name")
}

/// The files `pattern` names, each with its path below the pattern's
/// folder (just the file name unless `subfolders`).
pub(super) fn matching_tree(
    pattern: &Path,
    subfolders: bool,
) -> Result<Vec<(PathBuf, PathBuf)>, String> {
    let name = pattern
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let (dir, mask) = if pattern.is_dir() && !name.contains(['*', '?']) {
        (pattern.to_path_buf(), "*".to_string())
    } else {
        (
            pattern.parent().unwrap_or(Path::new(".")).to_path_buf(),
            name,
        )
    };
    if !subfolders {
        return Ok(matching(pattern)?
            .into_iter()
            .map(|p| {
                let rel = PathBuf::from(p.file_name().expect("a file"));
                (p, rel)
            })
            .collect());
    }
    let mut out = Vec::new();
    let mut stack = vec![dir.clone()];
    while let Some(d) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if wildcard(&mask, &e.file_name().to_string_lossy()) {
                let rel = p.strip_prefix(&dir).unwrap_or(&p).to_path_buf();
                out.push((p, rel));
            }
        }
    }
    out.sort();
    Ok(out)
}

/// The files `pattern` names: one path, or `*` / `?` in its last part.
pub(super) fn matching(pattern: &Path) -> Result<Vec<PathBuf>, String> {
    let name = pattern
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    if !name.contains(['*', '?']) && pattern.is_dir() {
        return matching(&pattern.join("*"));
    }
    if !name.contains(['*', '?']) {
        return Ok(if pattern.is_file() {
            vec![pattern.to_path_buf()]
        } else {
            Vec::new()
        });
    }
    let dir = pattern.parent().unwrap_or(Path::new("."));
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => return Ok(Vec::new()),
    };
    let mut out: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .filter(|e| e.path().is_file())
        .filter(|e| wildcard(&name, &e.file_name().to_string_lossy()))
        .map(|e| e.path())
        .collect();
    out.sort();
    Ok(out)
}

pub(crate) fn wildcard(p: &str, s: &str) -> bool {
    let (p, s): (Vec<char>, Vec<char>) = (p.chars().collect(), s.chars().collect());
    let (mut i, mut j, mut star, mut mark) = (0, 0, None, 0);
    while j < s.len() {
        if i < p.len() && (p[i] == '?' || p[i] == s[j]) {
            i += 1;
            j += 1;
        } else if i < p.len() && p[i] == '*' {
            star = Some(i);
            mark = j;
            i += 1;
        } else if let Some(st) = star {
            i = st + 1;
            mark += 1;
            j = mark;
        } else {
            return false;
        }
    }
    while i < p.len() && p[i] == '*' {
        i += 1;
    }
    i == p.len()
}

/// The file `pattern` names (as in [`matching`]) that was changed last, and
/// when. `None` when there is none; a folder that cannot be read is an error.
pub(super) fn newest_file(
    pattern: &Path,
) -> Result<Option<(PathBuf, std::time::SystemTime)>, String> {
    if !pattern.is_dir() && !checked_files(pattern, false)? {
        return Ok(None);
    }
    let mut newest: Option<(PathBuf, std::time::SystemTime)> = None;
    for path in matching(pattern)? {
        let changed = std::fs::metadata(&path)
            .and_then(|m| m.modified())
            .map_err(|e| format!("{}: {e}", path.display()))?;
        if newest.as_ref().is_none_or(|(_, t)| changed > *t) {
            newest = Some((path, changed));
        }
    }
    Ok(newest)
}

/// Reads a length of time: `90s`, `30m`, `24h`, `2d`, or several together
/// (`1d12h`).
pub(super) fn parse_age(s: &str) -> Result<Duration, String> {
    let bad = || {
        format!(
            "max-age = \"{s}\": write a number and a unit, such as \"30m\", \"24h\" or \"2d\" (s, m, h, d)"
        )
    };
    let mut total = 0u64;
    let mut number = String::new();
    for c in s.chars().filter(|c| !c.is_whitespace()) {
        if c.is_ascii_digit() {
            number.push(c);
            continue;
        }
        let unit = match c {
            's' => 1,
            'm' => 60,
            'h' => 3600,
            'd' => 86400,
            _ => return Err(bad()),
        };
        total = number
            .parse::<u64>()
            .ok()
            .and_then(|n| n.checked_mul(unit))
            .and_then(|n| n.checked_add(total))
            .ok_or_else(bad)?;
        number.clear();
    }
    if total == 0 || !number.is_empty() {
        return Err(bad());
    }
    Ok(Duration::from_secs(total))
}

/// The two largest units of a length of time: `2d 3h`, `5m 10s`, `0s`.
pub(super) fn age_text(age: Duration) -> String {
    let s = age.as_secs();
    let parts = [
        (s / 86400, "d"),
        (s / 3600 % 24, "h"),
        (s / 60 % 60, "m"),
        (s % 60, "s"),
    ];
    let first = parts.iter().position(|(n, _)| *n > 0).unwrap_or(3);
    parts[first..]
        .iter()
        .take(2)
        .filter(|(n, _)| *n > 0 || first == 3)
        .map(|(n, unit)| format!("{n}{unit}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Count regular files or their bytes; a direct file ignores the wildcard, as Hop does.
pub(super) fn file_metrics(
    source: &Path,
    regex: Option<&regex::Regex>,
    subfolders: bool,
    size: bool,
) -> Result<u64, String> {
    let meta =
        std::fs::symlink_metadata(source).map_err(|e| format!("{}: {e}", source.display()))?;
    if meta.file_type().is_symlink() {
        return Err(format!(
            "{}: symbolic links are not supported",
            source.display()
        ));
    }
    if meta.is_file() {
        return Ok(if size { meta.len() } else { 1 });
    }
    if !meta.is_dir() {
        return Err(format!("{} is not a file or folder", source.display()));
    }
    let mut pending = vec![source.to_path_buf()];
    let mut total = 0u64;
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))? {
            let entry = entry.map_err(|e| format!("{}: {e}", dir.display()))?;
            let kind = entry
                .file_type()
                .map_err(|e| format!("{}: {e}", entry.path().display()))?;
            if kind.is_symlink() {
                return Err(format!(
                    "{}: symbolic links are not supported",
                    entry.path().display()
                ));
            }
            if kind.is_dir() && subfolders {
                pending.push(entry.path());
            }
            if kind.is_file() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if regex.is_none_or(|r| r.is_match(&name)) {
                    let add = if size {
                        entry
                            .metadata()
                            .map_err(|e| format!("{}: {e}", entry.path().display()))?
                            .len()
                    } else {
                        1
                    };
                    total = total
                        .checked_add(add)
                        .ok_or("file-metrics total overflows")?;
                }
            }
        }
    }
    Ok(total)
}

/// Hop's empty-folder check ignores directories and optionally searches below them.
pub(super) fn folder_has_matching_file(
    folder: &Path,
    regex: Option<&regex::Regex>,
    subfolders: bool,
) -> Result<bool, String> {
    let meta =
        std::fs::symlink_metadata(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    if !meta.is_dir() {
        return Err(format!("{} is not a local folder", folder.display()));
    }
    let mut pending = vec![folder.to_path_buf()];
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))? {
            let entry = entry.map_err(|e| format!("{}: {e}", dir.display()))?;
            let kind = entry
                .file_type()
                .map_err(|e| format!("{}: {e}", entry.path().display()))?;
            if kind.is_symlink() {
                return Err(format!(
                    "{}: symbolic links are not supported",
                    entry.path().display()
                ));
            }
            if kind.is_dir() && subfolders {
                pending.push(entry.path());
            }
            if kind.is_file() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if regex.is_none_or(|r| r.is_match(&name)) {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

pub(super) fn download(
    url: &str,
    file: &std::path::Path,
    headers: &[(String, String)],
    append: bool,
    proxy: Option<&str>,
    insecure: bool,
) -> Result<String, String> {
    let shown = crate::rest::redact(url);
    let mut cfg = crate::redirect::manual(ureq::Agent::config_builder())
        .timeout_global(Some(Duration::from_secs(300)))
        .http_status_as_error(true);
    if let Some(p) = proxy.filter(|p| !p.trim().is_empty()) {
        let p = ureq::Proxy::new(p)
            .map_err(|e| format!("proxy `{}`: {e}", hoppin_db::redact_url(p)))?;
        cfg = cfg.proxy(Some(p));
    }
    if insecure {
        cfg = cfg.tls_config(
            ureq::tls::TlsConfig::builder()
                .disable_verification(true)
                .build(),
        );
    }
    let agent: ureq::Agent = cfg.build().into();
    let sent = crate::redirect::follow(url, "GET", |at, trusted, _| {
        let mut req = agent
            .get(at)
            .header("User-Agent", concat!("hoppin/", env!("CARGO_PKG_VERSION")));
        for (k, v) in trusted.then_some(headers).into_iter().flatten() {
            req = req.header(k.as_str(), v.as_str());
        }
        req.call()
    });
    let mut res = match sent {
        Ok(r) => r,
        Err(ureq::Error::StatusCode(code)) => {
            return Err(format!("{shown} answered HTTP {code}"));
        }
        Err(e) => {
            return Err(format!(
                "{shown} could not be reached ({})",
                match e {
                    ureq::Error::Timeout(_) => "timed out".to_string(),
                    ureq::Error::HostNotFound => "host not found".to_string(),
                    ureq::Error::Io(e) => e.kind().to_string(),
                    other => crate::rest::redact(&other.to_string()),
                }
            ));
        }
    };
    if let Some(parent) = file.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    }
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .append(append)
        .truncate(!append)
        .open(file)
        .map_err(|e| format!("cannot open {}: {e}", file.display()))?;
    let n = std::io::copy(&mut res.body_mut().as_reader(), &mut f)
        .map_err(|e| format!("cannot save {shown} to {}: {e}", file.display()))?;
    Ok(format!("{n} bytes saved to {}", file.display()))
}

pub(super) fn notify(url: &str, text: &str, workflow: &str) -> Result<String, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(10)))
        .http_status_as_error(true)
        .build()
        .into();
    let body = serde_json::json!({ "text": text, "workflow": workflow }).to_string();
    match agent
        .post(url)
        .header("Content-Type", "application/json; charset=utf-8")
        .header("User-Agent", concat!("hoppin/", env!("CARGO_PKG_VERSION")))
        .send(body.as_str())
    {
        Ok(r) => Ok(format!("sent (HTTP {})", r.status().as_u16())),
        Err(ureq::Error::StatusCode(code)) => Err(format!("the webhook answered HTTP {code}")),
        Err(e) => Err(format!(
            "the webhook could not be reached ({})",
            match e {
                ureq::Error::Timeout(_) => "timed out".to_string(),
                ureq::Error::HostNotFound => "host not found".to_string(),
                ureq::Error::Io(e) => e.kind().to_string(),
                _ => "connection failed".to_string(),
            }
        )),
    }
}
