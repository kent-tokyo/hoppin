//! Managed immutable typed snapshots. Catalog identities never resolve to a moving head.
use crate::{
    auth::Who,
    bad_request, base_dir,
    history::{self, Store},
    server_error,
};
use axum::{
    Json,
    body::{Body, Bytes},
    extract::{Extension, Query},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use hoppin_core::data::{Item, RecordSource};
use hoppin_engine::reference::{self, Column, Input, SnapshotWriter, Source};
use http_body_util::BodyExt;
use serde::{Deserialize, Serialize};
use sqlx::Row;
use std::{
    fs::File,
    io::{Read, Write},
    path::{Path, PathBuf},
};
pub(crate) const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS reference_data(reference TEXT NOT NULL,version TEXT NOT NULL,sha256 TEXT NOT NULL,metadata TEXT NOT NULL,created_at INTEGER NOT NULL,PRIMARY KEY(reference,version));";
const UPLOAD_BYTES: u64 = 512 * 1024 * 1024;
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Version {
    pub reference: String,
    pub version: String,
    pub sha256: String,
    pub bytes: u64,
    pub rows: u64,
    pub columns: Vec<Column>,
    pub created_at: u64,
    pub created_by: String,
    pub source: String,
    pub note: String,
    pub file: String,
}
#[derive(Debug, Serialize)]
pub struct Head {
    pub reference: String,
    pub version: String,
    pub sha256: String,
    pub created_at: u64,
    pub rows: u64,
    pub created_by: String,
}
#[derive(Debug, Default, Deserialize)]
pub struct Selection {
    pub reference: Option<String>,
    pub version: Option<String>,
}
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Import {
    pub reference: String,
    pub version: String,
    pub name: Option<String>,
    pub note: Option<String>,
    pub encoding: Option<String>,
    pub delimiter: Option<String>,
    pub sheet: Option<String>,
    pub header: Option<String>,
}
impl Store {
    async fn reference_list(&self, name: Option<&str>) -> Result<Vec<Head>, String> {
        let rows=sqlx::query("SELECT reference,version,sha256,created_at,json_extract(metadata,'$.rows') row_count,json_extract(metadata,'$.created_by') author FROM reference_data WHERE (? IS NULL OR reference=?) ORDER BY created_at DESC,reference,version LIMIT 200").bind(name).bind(name).fetch_all(&self.pool).await.map_err(|e|e.to_string())?;
        Ok(rows
            .into_iter()
            .map(|r| Head {
                reference: r.get("reference"),
                version: r.get("version"),
                sha256: r.get("sha256"),
                created_at: r.get::<i64, _>("created_at") as u64,
                rows: r.get::<i64, _>("row_count") as u64,
                created_by: r.get("author"),
            })
            .collect())
    }
    async fn reference_get(&self, name: &str, version: &str) -> Result<Option<Version>, String> {
        let row =
            sqlx::query("SELECT metadata FROM reference_data WHERE reference=? AND version=?")
                .bind(name)
                .bind(version)
                .fetch_optional(&self.pool)
                .await
                .map_err(|e| e.to_string())?;
        row.map(|r| {
            serde_json::from_str(&r.get::<String, _>("metadata")).map_err(|e| e.to_string())
        })
        .transpose()
    }
    // Return None for a conflicting immutable version; idempotent retries keep original attribution.
    async fn reference_save(&self, v: &Version) -> Result<Option<Version>, String> {
        reference::identity(&v.reference, &v.version)?;
        reference::digest_bytes(&v.sha256)?;
        let metadata = serde_json::to_string(v).map_err(|e| e.to_string())?;
        if metadata.len() > 1_048_576 {
            return Err("reference metadata exceeds 1 MiB".into());
        }
        sqlx::query("INSERT OR IGNORE INTO reference_data(reference,version,sha256,metadata,created_at) VALUES(?,?,?,?,?)").bind(&v.reference).bind(&v.version).bind(&v.sha256).bind(metadata).bind(v.created_at as i64).execute(&self.pool).await.map_err(|e|e.to_string())?;
        Ok(self
            .reference_get(&v.reference, &v.version)
            .await?
            .filter(|old| old.sha256 == v.sha256))
    }
}
fn relative(digest: &str) -> String {
    format!(".hoppin/references/blobs/{digest}.hoppin-ref")
}
fn blob_dir(base: &Path) -> Result<PathBuf, String> {
    let mut path = base.to_path_buf();
    for component in [".hoppin", "references", "blobs"] {
        path.push(component);
        match std::fs::symlink_metadata(&path) {
            Ok(m) if m.is_dir() && !m.file_type().is_symlink() => {}
            Ok(_) => return Err("reference storage directory must not be a symlink or file".into()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                std::fs::create_dir(&path).map_err(|e| e.to_string())?;
            }
            Err(e) => return Err(e.to_string()),
        }
        history::restrict(&path, 0o700).map_err(|e| e.to_string())?;
    }
    Ok(path)
}
fn open_source(path: &Path, q: &Import) -> Result<Box<dyn RecordSource>, String> {
    let filename = q
        .name
        .as_deref()
        .unwrap_or("upload.csv")
        .to_ascii_lowercase();
    if [".xlsx", ".xls", ".xlsb", ".ods"]
        .iter()
        .any(|e| filename.ends_with(e))
    {
        let options = crate::excel::options_from_query(&crate::excel::ExcelQuery {
            sheet: q.sheet.clone(),
            header: q.header.clone(),
            ..Default::default()
        })
        .map_err(|e| e.message)?;
        hoppin_excel::ExcelSource::open(path, options)
            .map(|s| Box::new(s) as Box<dyn RecordSource>)
            .map_err(|e| e.to_string())
    } else {
        let mut options = crate::data_api::options_from_query(&crate::data_api::InspectQuery {
            encoding: q.encoding.clone(),
            delimiter: q.delimiter.clone(),
            ..Default::default()
        })?;
        options.header = match q.header.as_deref().unwrap_or("auto") {
            "auto" => hoppin_csv::HeaderMode::Auto,
            "yes" => hoppin_csv::HeaderMode::Yes,
            "none" => hoppin_csv::HeaderMode::No,
            _ => return Err("CSV header must be auto, yes or none".into()),
        };
        hoppin_csv::CsvSource::open(path, options)
            .map(|s| Box::new(s) as Box<dyn RecordSource>)
            .map_err(|e| e.to_string())
    }
}
fn input(v: &Version) -> Input {
    Input {
        file: v.file.clone(),
        reference: v.reference.clone(),
        version: v.version.clone(),
        sha256: v.sha256.clone(),
        columns: v.columns.clone(),
    }
}
fn import_file(base: &Path, path: &Path, q: &Import, who: &str) -> Result<Version, String> {
    reference::identity(&q.reference, &q.version)?;
    let note = q.note.clone().unwrap_or_default();
    if note.len() > 4096 {
        return Err("reference note exceeds 4096 bytes".into());
    }
    let directory = blob_dir(base)?;
    let mut output = tempfile::NamedTempFile::new_in(&directory).map_err(|e| e.to_string())?;
    let is_snapshot = q
        .name
        .as_deref()
        .is_some_and(|n| n.to_ascii_lowercase().ends_with(".hoppin-ref"));
    if is_snapshot {
        let (sha256, _) = reference::sha256_file(path)?;
        let pin = Input {
            file: path.display().to_string(),
            reference: q.reference.clone(),
            version: q.version.clone(),
            sha256,
            columns: Vec::new(),
        };
        let mut source = Source::open(path, &pin)?;
        while source.next_item().map_err(|e| e.to_string())?.is_some() {}
        let mut file = File::open(path).map_err(|e| e.to_string())?;
        std::io::copy(&mut file, &mut output).map_err(|e| e.to_string())?;
    } else {
        let mut source = open_source(path, q)?;
        let mut writer = SnapshotWriter::new(&mut output, q.reference.clone(), q.version.clone())?;
        writer.begin(source.schema())?;
        while let Some(item) = source.next_item().map_err(|e| e.to_string())? {
            match item {
                Item::Row(row) => writer.write(&row)?,
                Item::Rejected(r) => {
                    return Err(format!(
                        "reference import rejected an input row at {}; no version registered",
                        r.location
                    ));
                }
            }
        }
        writer.finish()?;
    }
    output.flush().map_err(|e| e.to_string())?;
    output.as_file().sync_all().map_err(|e| e.to_string())?;
    // Validate the exact bytes to be published (including a copied snapshot).
    let (sha256, bytes) = reference::sha256_file(output.path())?;
    let pin = Input {
        file: output.path().display().to_string(),
        reference: q.reference.clone(),
        version: q.version.clone(),
        sha256: sha256.clone(),
        columns: Vec::new(),
    };
    let mut check = Source::open(output.path(), &pin)?;
    while check.next_item().map_err(|e| e.to_string())?.is_some() {}
    let provenance = check.reference_version().expect("snapshot");
    let columns = check.header().columns.clone();
    let target = directory.join(format!("{sha256}.hoppin-ref"));
    match output.persist_noclobber(&target) {
        Ok(_) => {
            history::restrict(&target, 0o400).map_err(|e| e.to_string())?;
        }
        Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => {
            let m = std::fs::symlink_metadata(&target).map_err(|e| e.to_string())?;
            if !m.is_file()
                || m.file_type().is_symlink()
                || reference::sha256_file(&target)?.0 != sha256
            {
                return Err("existing reference blob is invalid".into());
            }
        }
        Err(e) => return Err(e.error.to_string()),
    }
    Ok(Version {
        reference: q.reference.clone(),
        version: q.version.clone(),
        file: relative(&sha256),
        sha256,
        bytes,
        rows: provenance.rows,
        columns,
        created_at: history::now_millis(),
        created_by: who.into(),
        source: crate::safe_file_name(q.name.as_deref()),
        note,
    })
}
pub(crate) async fn list(Extension(who): Extension<Who>, Query(q): Query<Selection>) -> Response {
    if !who.admin() {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(s) = history::store() else {
        return Json(Vec::<Head>::new()).into_response();
    };
    match s.reference_list(q.reference.as_deref()).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => server_error(e),
    }
}
pub(crate) async fn import(
    Extension(who): Extension<Who>,
    Query(q): Query<Import>,
    body: Body,
) -> Response {
    if !who.admin() {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(s) = history::store() else {
        return bad_request("persistent history is required for reference versions");
    };
    if let Err(e) = reference::identity(&q.reference, &q.version) {
        return bad_request(e);
    }
    let mut upload = match tempfile::NamedTempFile::new() {
        Ok(f) => f,
        Err(e) => return server_error(e.to_string()),
    };
    let mut body = body;
    let mut bytes = 0u64;
    while let Some(frame) = body.frame().await {
        let frame = match frame {
            Ok(f) => f,
            Err(e) => return bad_request(e.to_string()),
        };
        if let Some(data) = frame.data_ref() {
            bytes = bytes.saturating_add(data.len() as u64);
            if bytes > UPLOAD_BYTES {
                return (
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "reference upload exceeds 512 MiB",
                )
                    .into_response();
            }
            if let Err(e) = upload.write_all(data) {
                return server_error(e.to_string());
            }
        }
    }
    let base = base_dir();
    let author = who
        .0
        .as_ref()
        .map_or("local", |u| u.name.as_str())
        .to_string();
    let built =
        tokio::task::spawn_blocking(move || import_file(&base, upload.path(), &q, &author)).await;
    let v = match built {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => return bad_request(e),
        Err(e) => return server_error(e.to_string()),
    };
    match s.reference_save(&v).await {
        Ok(Some(v)) => Json(v).into_response(),
        Ok(None) => (
            StatusCode::CONFLICT,
            "reference version already has different content; choose a new version",
        )
            .into_response(),
        Err(e) => server_error(e),
    }
}
async fn selected(q: &Selection) -> Result<Version, Response> {
    let (Some(name), Some(version)) = (&q.reference, &q.version) else {
        return Err(bad_request("reference and version are required"));
    };
    reference::identity(name, version).map_err(bad_request)?;
    let Some(s) = history::store() else {
        return Err(StatusCode::NOT_FOUND.into_response());
    };
    s.reference_get(name, version)
        .await
        .map_err(server_error)?
        .ok_or_else(|| StatusCode::NOT_FOUND.into_response())
}
pub(crate) async fn get(Extension(who): Extension<Who>, Query(q): Query<Selection>) -> Response {
    if !who.admin() {
        return StatusCode::FORBIDDEN.into_response();
    }
    match selected(&q).await {
        Ok(v) => Json(v).into_response(),
        Err(r) => r,
    }
}
#[derive(Serialize)]
struct Preview {
    version: Version,
    sample: Vec<Vec<Option<String>>>,
    truncated: bool,
}
fn preview_file(base: &Path, v: Version) -> Result<Preview, String> {
    reference::digest_bytes(&v.sha256)?;
    let mut source = Source::open(&base.join(relative(&v.sha256)), &input(&v))?;
    let mut sample = Vec::new();
    let mut used = 0usize;
    let mut truncated = false;
    while let Some(item) = source.next_item().map_err(|e| e.to_string())? {
        if let Item::Row(row) = item {
            if sample.len() >= 100 || used >= 2 * 1024 * 1024 {
                truncated = true;
                continue;
            }
            let mut row_bytes = 0usize;
            let values: Vec<Option<String>> = row
                .values
                .iter()
                .map(|v| {
                    if v.is_null() {
                        return None;
                    }
                    let s = v.to_string();
                    let text: String = s.chars().take(2048).collect();
                    truncated |= text.len() < s.len();
                    row_bytes += text.len();
                    Some(text)
                })
                .collect();
            if used + row_bytes > 2 * 1024 * 1024 {
                truncated = true;
                continue;
            }
            used += row_bytes;
            sample.push(values);
        }
    }
    Ok(Preview {
        version: v,
        sample,
        truncated,
    })
}
pub(crate) async fn preview(
    Extension(who): Extension<Who>,
    Query(q): Query<Selection>,
) -> Response {
    if !who.admin() {
        return StatusCode::FORBIDDEN.into_response();
    }
    let v = match selected(&q).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    let base = base_dir();
    match tokio::task::spawn_blocking(move || preview_file(&base, v)).await {
        Ok(Ok(p)) => Json(p).into_response(),
        Ok(Err(e)) => bad_request(e),
        Err(e) => server_error(e.to_string()),
    }
}
pub(crate) async fn download(
    Extension(who): Extension<Who>,
    Query(q): Query<Selection>,
) -> Response {
    if !who.admin() {
        return StatusCode::FORBIDDEN.into_response();
    }
    let v = match selected(&q).await {
        Ok(v) => v,
        Err(r) => return r,
    };
    let base = base_dir();
    let verified = tokio::task::spawn_blocking(move || {
        reference::digest_bytes(&v.sha256)?;
        let path = base.join(relative(&v.sha256));
        if reference::sha256_file(&path)?.0 != v.sha256 {
            return Err("reference checksum mismatch".to_string());
        }
        File::open(path).map_err(|e| e.to_string())
    })
    .await;
    let file = match verified {
        Ok(Ok(f)) => f,
        Ok(Err(e)) => return bad_request(e),
        Err(e) => return server_error(e.to_string()),
    };
    let chunks = futures_util::stream::unfold(Some(file), |file| async move {
        let mut file = file?;
        let read = tokio::task::spawn_blocking(move || {
            let mut b = vec![0; 65536];
            let n = file.read(&mut b)?;
            b.truncate(n);
            Ok::<_, std::io::Error>((Bytes::from(b), file))
        })
        .await;
        match read {
            Ok(Ok((b, file))) if !b.is_empty() => Some((Ok::<_, std::io::Error>(b), Some(file))),
            Ok(Ok(_)) => None,
            Ok(Err(e)) => Some((Err(e), None)),
            Err(e) => Some((Err(std::io::Error::other(e)), None)),
        }
    });
    (
        [
            (header::CONTENT_TYPE, "application/x-ndjson"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=reference.hoppin-ref",
            ),
        ],
        Body::from_stream(chunks),
    )
        .into_response()
}
#[cfg(test)]
#[path = "../tests/unit/reference_data_tests.rs"]
mod tests;
