//! The files a run wrote, to look at or download. Only paths the run itself
//! recorded are served, and of those only regular files under the folder
//! `hoppin serve` was started in, with no hidden part.

use std::io::Read as _;
use std::path::{Component, Path, PathBuf};

use axum::body::{Body, Bytes};
use axum::extract::Path as UrlPath;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Json, Response};
use serde::Serialize;

use crate::{ApiError, base_dir, run};

/// One file of `GET /api/pipeline/run/{id}/outputs`.
#[derive(Debug, Serialize)]
pub struct OutputFile {
    /// Position in the run's outputs, to ask for the file.
    pub index: usize,
    /// The step that wrote it.
    pub step: String,
    pub name: String,
    pub bytes: u64,
}

/// Where `written` really is, when it is a file that may be served.
fn servable(base: &Path, written: &str) -> Option<PathBuf> {
    let root = base.canonicalize().ok()?;
    let real = root.join(written).canonicalize().ok()?;
    let hidden = real
        .strip_prefix(&root)
        .ok()?
        .components()
        .any(|c| !matches!(c, Component::Normal(n) if !n.to_string_lossy().starts_with('.')));
    (!hidden && real.is_file()).then_some(real)
}

fn found(base: &Path, outputs: &[(String, String)]) -> Vec<(OutputFile, PathBuf)> {
    outputs
        .iter()
        .enumerate()
        .filter_map(|(index, (step, written))| {
            let path = servable(base, written)?;
            let file = OutputFile {
                index,
                step: step.clone(),
                name: path.file_name()?.to_string_lossy().into_owned(),
                bytes: path.metadata().ok()?.len(),
            };
            Some((file, path))
        })
        .collect()
}

async fn of_run(id: u64) -> Option<Vec<(OutputFile, PathBuf)>> {
    let answer = run::status(id).await?.answer?;
    Some(found(&base_dir(), &answer.outputs))
}

fn missing(message: String) -> Response {
    (StatusCode::NOT_FOUND, Json(ApiError::new(message))).into_response()
}

pub(crate) async fn list(UrlPath(id): UrlPath<u64>) -> Response {
    match of_run(id).await {
        Some(files) => Json(files.into_iter().map(|(f, _)| f).collect::<Vec<_>>()).into_response(),
        None => missing(format!("no finished run {id}")),
    }
}

/// `name` as the value of `Content-Disposition` (RFC 6266).
fn attachment(name: &str) -> String {
    let encoded: String = name
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                char::from(b).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect();
    format!("attachment; filename*=UTF-8''{encoded}")
}

pub(crate) async fn download(UrlPath((id, index)): UrlPath<(u64, usize)>) -> Response {
    let file = of_run(id)
        .await
        .and_then(|files| files.into_iter().find(|(f, _)| f.index == index));
    let Some((info, path)) = file else {
        return missing(format!("run {id} has no such output file"));
    };
    let Ok(open) = std::fs::File::open(&path) else {
        return missing(format!("cannot read {}", info.name));
    };
    // A large file is sent as it is read.
    let chunks = futures_util::stream::unfold(Some(open), |file| async move {
        let mut file = file?;
        let read = tokio::task::spawn_blocking(move || {
            let mut buf = vec![0; 64 * 1024];
            let n = file.read(&mut buf)?;
            buf.truncate(n);
            Ok::<_, std::io::Error>((Bytes::from(buf), file))
        })
        .await;
        match read {
            Ok(Ok((bytes, _))) if bytes.is_empty() => None,
            Ok(Ok((bytes, file))) => Some((Ok(bytes), Some(file))),
            Ok(Err(e)) => Some((Err(e), None)),
            Err(e) => Some((Err(std::io::Error::other(e)), None)),
        }
    });
    (
        [
            (header::CONTENT_TYPE, "application/octet-stream".to_string()),
            (header::CONTENT_DISPOSITION, attachment(&info.name)),
        ],
        Body::from_stream(chunks),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serves_only_plain_files_inside_the_start_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().join("work");
        std::fs::create_dir_all(base.join(".hoppin")).unwrap();
        std::fs::write(base.join("out.csv"), "a\n").unwrap();
        std::fs::write(base.join(".hoppin/history.sqlite"), "x").unwrap();
        std::fs::write(base.join(".env"), "x").unwrap();
        std::fs::write(tmp.path().join("secret"), "x").unwrap();

        let full = base.join("out.csv").display().to_string();
        assert!(servable(&base, "out.csv").is_some());
        assert!(servable(&base, &full).is_some());
        let outside = tmp.path().join("secret").display().to_string();
        for bad in [
            "../secret",
            &outside,
            ".env",
            ".hoppin/history.sqlite",
            "missing.csv",
            "",
            "s3://bucket/key",
            "table t at sqlite://x.db",
        ] {
            assert!(servable(&base, bad).is_none(), "{bad}");
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(tmp.path().join("secret"), base.join("link.csv")).unwrap();
            assert!(servable(&base, "link.csv").is_none());
        }
    }

    #[test]
    fn a_japanese_name_is_encoded() {
        assert_eq!(
            attachment("集計 1.csv"),
            "attachment; filename*=UTF-8''%E9%9B%86%E8%A8%88%201.csv"
        );
    }
}
