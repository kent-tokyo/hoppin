//! COPY existing files from a Snowflake stage into a table.

use crate::replace::{quote_name, quote_str};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileFormat {
    Csv,
    Json,
    Parquet,
    Avro,
    Orc,
    Xml,
}

impl FileFormat {
    pub fn parse(name: &str) -> Option<Self> {
        match name.to_ascii_lowercase().as_str() {
            "csv" => Some(Self::Csv),
            "json" => Some(Self::Json),
            "parquet" => Some(Self::Parquet),
            "avro" => Some(Self::Avro),
            "orc" => Some(Self::Orc),
            "xml" => Some(Self::Xml),
            _ => None,
        }
    }
    fn sql(self) -> &'static str {
        match self {
            Self::Csv => "CSV",
            Self::Json => "JSON",
            Self::Parquet => "PARQUET",
            Self::Avro => "AVRO",
            Self::Orc => "ORC",
            Self::Xml => "XML",
        }
    }
}

/// How COPY handles errors while loading.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OnError {
    #[default]
    Abort,
    Continue,
    SkipFile,
    SkipCount(u32),
    SkipPercent(u8),
}

impl OnError {
    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "abort" => Ok(Self::Abort),
            "continue" => Ok(Self::Continue),
            "skip-file" => Ok(Self::SkipFile),
            _ => {
                let part = value.strip_prefix("skip-file-").ok_or(
                    "on-error must be abort, continue, skip-file, skip-file-N or skip-file-N%",
                )?;
                if let Some(percent) = part.strip_suffix('%') {
                    let value = percent
                        .parse::<u8>()
                        .map_err(|_| "invalid skip-file percentage")?;
                    if value > 100 {
                        return Err("skip-file percentage must be 0 to 100".into());
                    }
                    Ok(Self::SkipPercent(value))
                } else {
                    let value = part.parse::<u32>().map_err(|_| "invalid skip-file count")?;
                    if value == 0 {
                        return Err("skip-file count must be positive".into());
                    }
                    Ok(Self::SkipCount(value))
                }
            }
        }
    }
    fn sql(self) -> String {
        match self {
            Self::Abort => "ABORT_STATEMENT".into(),
            Self::Continue => "CONTINUE".into(),
            Self::SkipFile => "SKIP_FILE".into(),
            Self::SkipCount(n) => format!("SKIP_FILE_{n}"),
            Self::SkipPercent(n) => format!("'SKIP_FILE_{n}%'"),
        }
    }
}

/// Create a COPY statement for a named stage, user stage, or table stage.
/// Names are quoted as Snowflake identifiers; files are SQL string literals.
pub fn copy_sql(
    table: &str,
    stage: &str,
    files: &[String],
    format: FileFormat,
) -> Result<String, String> {
    copy_sql_with_options(table, stage, files, format, OnError::Abort, false)
}

#[derive(Debug, Clone, Copy, Default)]
pub struct CopyOptions {
    pub on_error: OnError,
    pub validate: bool,
    pub match_by_name: bool,
    pub force: bool,
}

/// Build a COPY statement, optionally validating files without loading them.
pub fn copy_sql_with_options(
    table: &str,
    stage: &str,
    files: &[String],
    format: FileFormat,
    on_error: OnError,
    validate: bool,
) -> Result<String, String> {
    build_copy_sql(
        table,
        stage,
        files,
        format,
        CopyOptions {
            on_error,
            validate,
            ..CopyOptions::default()
        },
    )
}

pub fn build_copy_sql(
    table: &str,
    stage: &str,
    files: &[String],
    format: FileFormat,
    options: CopyOptions,
) -> Result<String, String> {
    let CopyOptions {
        on_error,
        validate,
        match_by_name,
        force,
    } = options;
    if match_by_name && format != FileFormat::Csv {
        return Err("match by header name requires CSV".into());
    }
    if validate && (match_by_name || force) {
        return Err("validation cannot use match-by-name or force".into());
    }
    if validate && on_error != OnError::Abort {
        return Err("validation cannot use a non-default on-error option".into());
    }
    if matches!(
        on_error,
        OnError::SkipCount(0) | OnError::SkipPercent(101..=u8::MAX)
    ) {
        return Err("invalid skip-file error threshold".into());
    }
    if !valid_stage_name(table) {
        return Err("invalid target table name".into());
    }
    let location = stage_path(stage)?;
    if files.len() > 1000 {
        return Err("at most 1000 files can be specified".into());
    }
    if files
        .iter()
        .any(|f| f.is_empty() || f.chars().any(char::is_control))
    {
        return Err("file names must not be empty or contain control characters".into());
    }
    if files.iter().collect::<std::collections::HashSet<_>>().len() != files.len() {
        return Err("duplicate file names are not allowed".into());
    }
    let file_clause = if files.is_empty() {
        String::new()
    } else {
        format!(
            " FILES = ({})",
            files
                .iter()
                .map(|f| quote_str(f))
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    let options = if validate {
        "VALIDATION_MODE = RETURN_ALL_ERRORS".to_string()
    } else {
        let force_flag = if force { "TRUE" } else { "FALSE" };
        let matching = if match_by_name {
            " MATCH_BY_COLUMN_NAME = CASE_INSENSITIVE"
        } else {
            ""
        };
        format!(
            "ON_ERROR = {} PURGE = FALSE FORCE = {force_flag}{matching}",
            on_error.sql()
        )
    };
    let header = if match_by_name {
        r#" PARSE_HEADER = TRUE FIELD_OPTIONALLY_ENCLOSED_BY = '"' ERROR_ON_COLUMN_COUNT_MISMATCH = TRUE"#
    } else {
        ""
    };
    Ok(format!(
        "COPY INTO {} FROM {location}{file_clause} FILE_FORMAT = (TYPE = {}{header}) {options}",
        quote_name(table),
        format.sql()
    ))
}

fn valid_stage_name(name: &str) -> bool {
    !name.is_empty()
        && name.split('.').count() <= 3
        && name
            .split('.')
            .all(|p| !p.is_empty() && !p.chars().any(char::is_control))
}

fn stage_path(stage: &str) -> Result<String, String> {
    let stage = stage.strip_prefix('@').ok_or("stage must start with @")?;
    let (name, path) = stage.split_once('/').unwrap_or((stage, ""));
    if !path
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "-._/".contains(c))
    {
        return Err("stage path may contain only letters, digits, -, ., _ and /".into());
    }
    let location = if name == "~" {
        "@~".to_string()
    } else if name.starts_with('%')
        || name
            .rsplit('.')
            .next()
            .is_some_and(|part| part.starts_with('%'))
    {
        let table = if let Some(table) = name.strip_prefix('%') {
            table.to_string()
        } else {
            let (namespace, part) = name.rsplit_once('.').expect("qualified table stage");
            format!(
                "{namespace}.{}",
                part.strip_prefix('%').expect("table stage marker")
            )
        };
        if !valid_stage_name(&table) {
            return Err("invalid table stage".into());
        }
        let location = match table.rsplit_once('.') {
            Some((namespace, table)) => format!(
                "{}.%{}",
                quote_name(namespace),
                crate::replace::quote_ident(table)
            ),
            None => format!("%{}", crate::replace::quote_ident(&table)),
        };
        format!("@{location}")
    } else {
        if !valid_stage_name(name) {
            return Err("invalid stage name".into());
        }
        format!("@{}", quote_name(name))
    };
    Ok(if path.is_empty() {
        location
    } else {
        format!("{location}/{path}")
    })
}

#[derive(Debug)]
pub struct HeaderCheckError {
    pub status: &'static str,
    pub message: String,
}

impl std::fmt::Display for HeaderCheckError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for HeaderCheckError {}

/// Read the first record from one exact staged CSV file using a named format
/// that reads the header as data. Copy options still use PARSE_HEADER = TRUE.
pub async fn check_csv_header(
    session: &mut crate::SnowflakeSession,
    stage: &str,
    file: &str,
    header_format: &str,
    columns: &[String],
) -> Result<(), HeaderCheckError> {
    use hoppin_core::data::{DataError, RecordSink, Row, Schema, Value};

    use crate::Executor;
    let error = |status, message: String| HeaderCheckError {
        status,
        message: format!("{file}: {message}"),
    };

    if columns.is_empty()
        || columns.len() >= 16000
        || !valid_stage_name(header_format)
        || file.is_empty()
        || file == "."
        || file == ".."
        || !file
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
    {
        return Err(error("invalid_header_configuration", "header validation needs a named file format, declared columns and a simple file basename".into()));
    }
    let location = format!(
        "{}/{}",
        stage_path(stage)
            .map_err(|reason| error("invalid_header_configuration", reason))?
            .trim_end_matches('/'),
        file
    );
    let sizes = session
        .query_strings(&format!(
            "LIST {location} ->> SELECT \"size\"::VARCHAR FROM $1 \
         WHERE SPLIT_PART(\"name\", '/', -1) = {}",
            quote_str(file)
        ))
        .await
        .map_err(|e| error("stage_check_failed", e.to_string()))?
        .unwrap_or_default();
    match sizes.as_slice() {
        [] => return Err(error("file_missing", "the file is not in the stage".into())),
        [size] if size == "0" => return Err(error("empty_file", "the file has no bytes".into())),
        [_] => {}
        _ => {
            return Err(error(
                "ambiguous_file",
                "more than one staged object matches the file".into(),
            ));
        }
    }
    let width = columns.len();
    let columns_sql = (1..=width + 1)
        .map(|n| format!("t.${n}::VARCHAR"))
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!(
        "SELECT {columns_sql} FROM {location} (FILE_FORMAT => {}) t \
         WHERE METADATA$FILE_ROW_NUMBER = 1 AND SPLIT_PART(METADATA$FILENAME, '/', -1) = {} LIMIT 2",
        quote_str(header_format),
        quote_str(file)
    );
    #[derive(Default)]
    struct Header(Vec<Row>);
    impl RecordSink for Header {
        fn begin(&mut self, _: &Schema) -> Result<(), DataError> {
            Ok(())
        }
        fn write(&mut self, row: &Row) -> Result<Option<String>, DataError> {
            self.0.push(row.clone());
            Ok(None)
        }
        fn finish(&mut self) -> Result<(), DataError> {
            Ok(())
        }
    }
    let mut result = Header::default();
    session
        .copy_query(&sql, &mut result)
        .await
        .map_err(|e| error("header_check_failed", e.to_string()))?;
    let [row] = result.0.as_slice() else {
        return Err(error(
            "invalid_header",
            format!("expected one header row, found {}", result.0.len()),
        ));
    };
    let expected = columns
        .iter()
        .map(|name| name.to_uppercase())
        .collect::<std::collections::BTreeSet<_>>();
    let actual = row
        .values
        .iter()
        .take(width)
        .filter_map(|value| match value {
            Value::Text(s) if !s.is_empty() => Some(s.to_uppercase()),
            _ => None,
        })
        .collect::<std::collections::BTreeSet<_>>();
    if expected.len() != width
        || row.values.len() != width + 1
        || !row.values[width].is_null()
        || actual != expected
    {
        return Err(error(
            "invalid_header",
            format!(
                "CSV header has missing, extra or duplicate columns (expected {expected:?}, got {actual:?})"
            ),
        ));
    }
    Ok(())
}

/// Metadata returned by one COPY result set.
#[derive(Debug, Default)]
pub struct CopyReport {
    fields: Vec<String>,
    pub files: Vec<FileResult>,
    pub message: Option<String>,
}

#[derive(Debug)]
pub struct FileResult {
    pub file: String,
    pub status: String,
    pub rows_parsed: u64,
    pub rows_loaded: u64,
    pub errors_seen: u64,
    pub first_error: Option<String>,
}

impl FileResult {
    pub fn loaded(&self) -> bool {
        self.status.eq_ignore_ascii_case("LOADED")
            && self.errors_seen == 0
            && self.rows_parsed == self.rows_loaded
            && self.first_error.as_deref().is_none_or(str::is_empty)
    }
}

impl hoppin_core::data::RecordSink for CopyReport {
    fn begin(
        &mut self,
        schema: &hoppin_core::data::Schema,
    ) -> Result<(), hoppin_core::data::DataError> {
        self.fields = schema.names().map(str::to_ascii_lowercase).collect();
        self.files.clear();
        self.message = None;
        let unique: std::collections::BTreeSet<_> = self.fields.iter().collect();
        if unique.len() != self.fields.len() {
            return Err(hoppin_core::data::DataError::new(
                hoppin_core::data::Location::default(),
                "Snowflake COPY returned duplicate result columns",
            ));
        }
        if self.fields.as_slice() != ["status"]
            && [
                "file",
                "status",
                "rows_parsed",
                "rows_loaded",
                "errors_seen",
            ]
            .iter()
            .any(|name| !self.fields.iter().any(|field| field == name))
        {
            return Err(hoppin_core::data::DataError::new(
                hoppin_core::data::Location::default(),
                "Snowflake COPY did not return required result columns",
            ));
        }
        Ok(())
    }

    fn write(
        &mut self,
        row: &hoppin_core::data::Row,
    ) -> Result<Option<String>, hoppin_core::data::DataError> {
        let field = |name: &str| {
            self.fields
                .iter()
                .position(|field| field == name)
                .and_then(|index| row.values.get(index))
                .filter(|value| !value.is_null())
                .map(ToString::to_string)
        };
        let (Some(file), Some(status)) = (field("file"), field("status")) else {
            if self.fields.as_slice() == ["status"] {
                self.message = field("status");
                return Ok(None);
            }
            return Ok(Some("unexpected Snowflake COPY result columns".into()));
        };
        if file.is_empty() || status.trim().is_empty() {
            return Ok(Some(
                "Snowflake COPY returned an empty file or status".into(),
            ));
        }
        let number = |name| field(name).and_then(|value| value.parse().ok());
        let (Some(rows_parsed), Some(rows_loaded), Some(errors_seen)) = (
            number("rows_parsed"),
            number("rows_loaded"),
            number("errors_seen"),
        ) else {
            return Ok(Some(format!(
                "Snowflake COPY did not return numeric counts for {file}"
            )));
        };
        self.files.push(FileResult {
            file,
            status,
            rows_parsed,
            rows_loaded,
            errors_seen,
            first_error: field("first_error"),
        });
        Ok(None)
    }

    fn finish(&mut self) -> Result<(), hoppin_core::data::DataError> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn copy_report_rejects_duplicate_or_missing_result_columns() {
        use hoppin_core::data::{DataType, Field, RecordSink, Schema};
        let schema = |names: &[&str]| {
            Schema::new(
                names
                    .iter()
                    .map(|name| Field::new(*name, DataType::String))
                    .collect(),
            )
        };
        let mut report = CopyReport::default();
        assert!(report.begin(&schema(&["status"])).is_ok());
        assert!(
            report
                .begin(&schema(&[
                    "FILE",
                    "STATUS",
                    "ROWS_PARSED",
                    "ROWS_LOADED",
                    "ERRORS_SEEN",
                    "FIRST_ERROR"
                ]))
                .is_ok()
        );
        assert!(
            report
                .begin(&schema(&["FILE", "STATUS", "ROWS_PARSED", "ROWS_LOADED"]))
                .is_err()
        );
        assert!(
            report
                .begin(&schema(&[
                    "FILE",
                    "file",
                    "STATUS",
                    "ROWS_PARSED",
                    "ROWS_LOADED",
                    "ERRORS_SEEN"
                ]))
                .is_err()
        );
        assert!(report.begin(&schema(&["STATUS", "status"])).is_err());
    }

    #[test]
    fn copy_report_rejects_invalid_rows_and_partial_success() {
        use hoppin_core::data::{DataType, Field, RecordSink, Row, Schema, Value};
        let mut report = CopyReport::default();
        let fields = [
            "file",
            "status",
            "rows_parsed",
            "rows_loaded",
            "errors_seen",
            "first_error",
        ];
        report
            .begin(&Schema::new(
                fields
                    .iter()
                    .map(|name| Field::new(*name, DataType::String))
                    .collect(),
            ))
            .unwrap();
        let row = |values: [&str; 6]| Row {
            row: 1,
            values: values
                .into_iter()
                .map(|value| Value::Text(value.into()))
                .collect(),
        };
        assert!(
            report
                .write(&row(["", "LOADED", "1", "1", "0", ""]))
                .unwrap()
                .is_some()
        );
        assert!(
            report
                .write(&row(["a", " ", "1", "1", "0", ""]))
                .unwrap()
                .is_some()
        );
        assert!(
            report
                .write(&row(["a", "LOADED", "1", "x", "0", ""]))
                .unwrap()
                .is_some()
        );
        report
            .write(&row(["a", "LOADED", "2", "1", "0", ""]))
            .unwrap();
        report
            .write(&row(["b", "LOADED", "1", "1", "0", "error"]))
            .unwrap();
        report
            .write(&row(["c", "LOADED", "1", "1", "0", ""]))
            .unwrap();
        assert!(!report.files[0].loaded());
        assert!(!report.files[1].loaded());
        assert!(report.files[2].loaded());
    }

    #[test]
    fn copy_error_options_are_checked() {
        assert_eq!(
            OnError::parse("skip-file-15%").unwrap(),
            OnError::SkipPercent(15)
        );
        assert_eq!(
            OnError::parse("skip-file-12").unwrap(),
            OnError::SkipCount(12)
        );
        assert!(OnError::parse("skip-file-101%").is_err());
        assert!(OnError::parse("skip-file-0").is_err());
        assert!(OnError::parse("skip-file-1;DROP").is_err());
        let sql = copy_sql_with_options(
            "T",
            "@S",
            &[],
            FileFormat::Csv,
            OnError::SkipPercent(15),
            false,
        )
        .unwrap();
        assert!(sql.contains("ON_ERROR = 'SKIP_FILE_15%' PURGE = FALSE FORCE = FALSE"));
        let sql =
            copy_sql_with_options("T", "@S", &[], FileFormat::Csv, OnError::Abort, true).unwrap();
        assert!(sql.contains("VALIDATION_MODE = RETURN_ALL_ERRORS"));
        assert!(!sql.contains("ON_ERROR"));
    }

    #[test]
    fn quotes_names_and_files_and_rejects_invalid_paths() {
        let sql = copy_sql(
            "DB.PUBLIC.売上",
            "@DB.PUBLIC.STAGE/sub-dir/",
            &["a'b.csv".into()],
            FileFormat::Csv,
        )
        .unwrap();
        assert!(sql.contains(
            "COPY INTO \"DB\".\"PUBLIC\".\"売上\" FROM @\"DB\".\"PUBLIC\".\"STAGE\"/sub-dir/"
        ));
        assert!(sql.contains("FILES = ('a''b.csv')"));
        assert!(sql.contains("PURGE = FALSE FORCE = FALSE"));
        assert!(copy_sql("T", "@STAGE/a;DROP", &[], FileFormat::Json).is_err());
        assert!(copy_sql("T", "stage", &[], FileFormat::Json).is_err());
        assert!(
            copy_sql("T", "@~", &[], FileFormat::Parquet)
                .unwrap()
                .contains("FROM @~")
        );
        assert!(
            copy_sql("T", "@DB.S.%T/path", &[], FileFormat::Csv)
                .unwrap()
                .contains("@\"DB\".\"S\".%\"T\"/path")
        );
        assert!(
            copy_sql("T", "@%S.T", &[], FileFormat::Avro)
                .unwrap()
                .contains("@\"S\".%\"T\"")
        );
    }
}
