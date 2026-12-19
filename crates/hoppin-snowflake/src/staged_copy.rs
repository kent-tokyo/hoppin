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

/// Build a COPY statement, optionally validating files without loading them.
pub fn copy_sql_with_options(
    table: &str,
    stage: &str,
    files: &[String],
    format: FileFormat,
    on_error: OnError,
    validate: bool,
) -> Result<String, String> {
    if validate && on_error != OnError::Abort {
        return Err("validation cannot use a non-default on-error option".into());
    }
    if matches!(
        on_error,
        OnError::SkipCount(0) | OnError::SkipPercent(101..=u8::MAX)
    ) {
        return Err("invalid skip-file error threshold".into());
    }
    let valid_name = |name: &str| {
        !name.is_empty()
            && name.split('.').count() <= 3
            && name
                .split('.')
                .all(|p| !p.is_empty() && !p.chars().any(char::is_control))
    };
    if !valid_name(table) {
        return Err("invalid target table name".into());
    }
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
        if !valid_name(&table) {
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
        if !valid_name(name) {
            return Err("invalid stage name".into());
        }
        format!("@{}", quote_name(name))
    };
    if files.len() > 1000 {
        return Err("at most 1000 files can be specified".into());
    }
    if files
        .iter()
        .any(|f| f.is_empty() || f.chars().any(char::is_control))
    {
        return Err("file names must not be empty or contain control characters".into());
    }
    let path = if path.is_empty() {
        String::new()
    } else {
        format!("/{path}")
    };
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
        format!("ON_ERROR = {} PURGE = FALSE FORCE = FALSE", on_error.sql())
    };
    Ok(format!(
        "COPY INTO {} FROM {location}{path}{file_clause} FILE_FORMAT = (TYPE = {}) {options}",
        quote_name(table),
        format.sql()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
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
