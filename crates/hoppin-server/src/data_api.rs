//! Reading uploaded CSV and Excel files.

use super::*;
use hoppin_csv::structure::Structure;

/// Query of `POST /api/inspect`. Empty or `auto` values mean "detect".
#[derive(Debug, Default, Deserialize)]
pub struct InspectQuery {
    #[serde(flatten)]
    pub profile: ProfileQuery,
    pub name: Option<String>,
    pub encoding: Option<String>,
    pub lang: Option<String>,
    pub delimiter: Option<String>,
}

/// Optional whole-input sampling is explicit because it reads beyond the table preview.
#[derive(Debug, Default, Deserialize)]
pub struct ProfileQuery {
    pub profile_sampling: Option<String>,
    pub profile_size: Option<String>,
    pub profile_seed: Option<String>,
}
impl ProfileQuery {
    pub(crate) fn settings(&self) -> Result<hoppin_engine::reliability::ProfileOptions, String> {
        use hoppin_engine::reliability::{ProfileOptions, Sampling};
        let sampling = match self.profile_sampling.as_deref().unwrap_or("first") {
            "first" => Sampling::First,
            "reservoir" => Sampling::Reservoir,
            _ => return Err("profile_sampling must be first or reservoir".into()),
        };
        let sample_size = match &self.profile_size {
            Some(n) => n
                .parse::<usize>()
                .map_err(|_| "profile_size must be 1..10000")?,
            None => PREVIEW_ROWS,
        };
        if !(1..=10000).contains(&sample_size) {
            return Err("profile_size must be 1..10000".into());
        }
        let seed = match &self.profile_seed {
            Some(n) => n
                .parse::<u64>()
                .map_err(|_| "profile_seed must be a nonnegative integer")?,
            None => 42,
        };
        Ok(ProfileOptions {
            dataset: None,
            sample_size,
            sampling,
            seed,
        })
    }
}

/// Answer of `POST /api/inspect`.
#[derive(Debug, Serialize)]
pub struct Preview {
    #[serde(flatten)]
    pub inspection: Inspection,
    /// The delimiter itself (`delimiter` is a description).
    pub delimiter_char: String,
    pub headers: Vec<String>,
    /// First rows with the expected number of fields.
    pub sample: Vec<SampleRow>,
    pub profile: hoppin_engine::reliability::ProfileReport,
    pub schema: hoppin_engine::reliability::schema_drift::InputSchema,
    /// Warnings, isolated rows and suspected mojibake as codes for the UI.
    pub issues: Vec<messages::Issue>,
    /// Set when the file is laid out as a report: title lines, a moved or
    /// repeated header, notes, totals or aligned columns.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layout: Option<Structure>,
}

/// The layout of `path`, when reading it as a report differs from reading it
/// as a plain table.
fn report_layout(path: &Path, options: CsvOptions) -> Option<Structure> {
    let s = hoppin_csv::structure::analyze(path, options).ok()?;
    let moved = s.header_lines.len() > 1 || s.header_lines.first().is_some_and(|&l| l > 1);
    (moved
        || s.preamble.count + s.repeated_header.count + s.footer.count > 0
        || s.possible_totals.count > 0
        || !s.rules.column_starts.is_empty())
    .then_some(s)
}

#[derive(Debug, Serialize)]
pub struct SampleRow {
    pub line: u64,
    pub fields: Vec<String>,
}

/// Builds reader options from the query.
pub fn options_from_query(q: &InspectQuery) -> Result<CsvOptions, String> {
    fn given(v: &Option<String>) -> Option<&str> {
        v.as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && *s != "auto")
    }
    let mut o = CsvOptions::default();
    if let Some(e) = given(&q.encoding) {
        o.encoding = Some(e.parse::<TextEncoding>().map_err(|e| e.to_string())?);
    }
    if let Some(l) = given(&q.lang) {
        // The UI sends its own language; `en` carries no hint.
        if l != "en" {
            o.lang = Some(l.parse::<LangHint>()?);
        }
    }
    if let Some(d) = given(&q.delimiter) {
        o.delimiter = Some(match d {
            "comma" | "," => b',',
            "tab" | "\\t" | "\t" => b'\t',
            "semicolon" | ";" => b';',
            "pipe" | "|" => b'|',
            _ => return Err(format!("invalid delimiter `{d}`")),
        });
    }
    Ok(o)
}

/// Keeps only the last path component, so the name cannot leave the
/// temporary directory. The name is kept because the period
/// (`売上_202611.csv` → `202611`) is read from it.
pub fn safe_file_name(name: Option<&str>) -> String {
    let base = name
        .unwrap_or_default()
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .trim()
        .trim_start_matches('.');
    let cleaned: String = base
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, ':' | '*' | '?' | '"' | '<' | '>' | '|'))
        .collect();
    if cleaned.is_empty() {
        "upload.csv".into()
    } else {
        cleaned
    }
}

pub(super) async fn inspect(Query(q): Query<InspectQuery>, body: Body) -> Response {
    let profile = match q.profile.settings() {
        Ok(c) => c,
        Err(e) => return bad_request(e),
    };
    let options = match options_from_query(&q) {
        Ok(o) => o,
        Err(e) => return bad_request(e),
    };
    let name = safe_file_name(q.name.as_deref());
    let dir = match tempfile::tempdir() {
        Ok(d) => d,
        Err(e) => return server_error(format!("cannot create a temporary folder: {e}")),
    };
    let path = dir.path().join(&name);
    if let Err(e) = save_body(body, &path).await {
        return bad_request(format!("upload failed: {e}"));
    }
    let result = tokio::task::spawn_blocking(move || {
        let r = preview_file_profile(&path, options, &name, &profile);
        drop(dir);
        r
    })
    .await;
    match result {
        Ok(Ok(p)) => Json(p).into_response(),
        Ok(Err(e)) => bad_request(e.to_string()),
        Err(e) => server_error(e.to_string()),
    }
}

pub(super) async fn excel_preview(Query(q): Query<excel::ExcelQuery>, body: Body) -> Response {
    let failed = |status: StatusCode, f: excel::ExcelFailure| {
        (
            status,
            Json(ApiError {
                error: f.message,
                code: Some(f.code),
                params: f.params,
            }),
        )
            .into_response()
    };
    let profile = match q.profile.settings() {
        Ok(c) => c,
        Err(e) => return bad_request(e),
    };
    let options = match excel::options_from_query(&q) {
        Ok(o) => o,
        Err(f) => return failed(StatusCode::BAD_REQUEST, f),
    };
    let name = safe_file_name(q.name.as_deref());
    let dir = match tempfile::tempdir() {
        Ok(d) => d,
        Err(e) => return server_error(format!("cannot create a temporary folder: {e}")),
    };
    let path = dir.path().join(&name);
    if let Err(e) = save_body(body, &path).await {
        return bad_request(format!("upload failed: {e}"));
    }
    let result = tokio::task::spawn_blocking(move || {
        let r = excel::preview_excel_profile(&path, options, &name, &profile);
        drop(dir);
        r
    })
    .await;
    match result {
        Ok(Ok(p)) => Json(p).into_response(),
        Ok(Err(f)) => failed(StatusCode::BAD_REQUEST, f),
        Err(e) => server_error(e.to_string()),
    }
}

/// Streams the request body to `path` (files can be larger than memory).
pub(super) async fn save_body(body: Body, path: &Path) -> io::Result<()> {
    let mut file = File::create(path)?;
    let mut body = body;
    while let Some(frame) = body.frame().await {
        let frame = frame.map_err(io::Error::other)?;
        if let Some(data) = frame.data_ref() {
            file.write_all(data)?;
        }
    }
    file.flush()
}

/// Inspects a whole file and reads the first [`PREVIEW_ROWS`] rows.
/// `display_name` replaces the temporary path in the answer.
pub fn preview_file(path: &Path, options: CsvOptions, display_name: &str) -> io::Result<Preview> {
    preview_file_profile(
        path,
        options,
        display_name,
        &ProfileQuery::default().settings().expect("default profile"),
    )
}
pub(crate) fn preview_file_profile(
    path: &Path,
    options: CsvOptions,
    display_name: &str,
    config: &hoppin_engine::reliability::ProfileOptions,
) -> io::Result<Preview> {
    let mut inspection = hoppin_csv::inspect(path, options.clone())?;
    inspection.file = display_name.to_string();
    let mut reader = CsvReader::open(path, options.clone())?;
    let headers = reader.headers().to_vec();
    let delimiter_char = (reader.delimiter() as char).to_string();
    let schema = hoppin_engine::reliability::schema_drift::InputSchema {
        version: 1,
        source: display_name.into(),
        format: "csv".into(),
        sheet: None,
        sheets: Vec::new(),
        header_row: reader.header_line(),
        header_rows: 1,
        columns: crate::schema_contracts::columns(&inspection.columns),
    };
    let mut sample = Vec::new();
    let mut profiler = new_profiler(&headers, config);
    let mut seen = 0usize;
    for row in reader.by_ref() {
        if let Row::Good(rec) = row? {
            let row = SampleRow {
                line: rec.line,
                fields: rec.fields,
            };
            profiler.observe(&profile_row(&row, headers.len()));
            seen += 1;
            if sample.len() < PREVIEW_ROWS {
                sample.push(row);
            }
            if config.sampling == hoppin_engine::reliability::Sampling::First
                && seen >= PREVIEW_ROWS.max(config.sample_size)
            {
                break;
            }
        }
    }
    let profile = finish_profile(profiler, inspection.rows);
    let layout = report_layout(path, options.clone());
    Ok(Preview {
        layout,
        schema,
        profile,
        issues: messages::issues(&inspection),
        inspection,
        delimiter_char,
        headers,
        sample,
    })
}

pub(crate) fn new_profiler(
    headers: &[String],
    config: &hoppin_engine::reliability::ProfileOptions,
) -> hoppin_engine::reliability::Profiler {
    use hoppin_core::data::{DataType, Field, Schema};
    let schema = Schema::new(
        headers
            .iter()
            .map(|h| Field::new(h, DataType::String))
            .collect(),
    );
    hoppin_engine::reliability::Profiler::with_sampling(
        schema,
        config.sample_size,
        config.sampling,
        config.seed,
    )
}
pub(crate) fn profile_row(row: &SampleRow, width: usize) -> hoppin_core::data::Row {
    use hoppin_core::data::{Row, Value};
    Row {
        row: row.line,
        values: (0..width)
            .map(|i| {
                row.fields
                    .get(i)
                    .filter(|s| !s.is_empty())
                    .map(|s| Value::Text(s.clone()))
                    .unwrap_or(Value::Null)
            })
            .collect(),
    }
}
pub(crate) fn finish_profile(
    profiler: hoppin_engine::reliability::Profiler,
    total: u64,
) -> hoppin_engine::reliability::ProfileReport {
    let mut report = profiler.report();
    report.rows_seen = total;
    report.complete = total == report.sampled_rows as u64;
    report
}
