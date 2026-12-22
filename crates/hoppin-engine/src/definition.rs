//! Pipeline definition files (`*.hoppin.toml`): the one format that
//! pipelines imported from Apache Hop, built in the web UI or written by
//! hand all share, and that `hoppin run` executes.
//!
//! ```toml
//! name = "売上明細の取込"
//!
//! [parameters]
//! YM = "202611"
//!
//! [[steps]]
//! name = "売上明細"
//! type = "excel-input"
//! file = "data/売上明細表_${YM}.xlsx"
//! sheet = "明細"
//!
//! [[steps]]
//! name = "マイナス除外"
//! type = "filter"
//! condition = "金額 >= 0"
//!
//! [[steps]]
//! name = "出力"
//! type = "csv-output"
//! file = "out/売上_${YM}.csv"
//! ```
//!
//! Steps run in the order written unless `[[hops]]` (`from` / `to`) say
//! otherwise. Relative file paths are relative to the definition file.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use hoppin_core::data::DataType;
pub use hoppin_core::sql::MergeMode;
pub use hoppin_csv::RecordWindow;
use toml::{Table, Value};

use crate::suggest::closest;

/// A pipeline definition.
#[derive(Debug, Clone, PartialEq)]
pub struct PipelineDef {
    pub name: String,
    pub description: Option<String>,
    /// Roll back outputs if any row is rejected.
    pub fail_on_rejected: bool,
    /// Parameters and their default values, in file order.
    pub parameters: Vec<(String, String)>,
    pub steps: Vec<StepDef>,
    /// Links between steps; empty means "in the order written".
    pub hops: Vec<HopDef>,
    /// Steps that deal their rows out over their next steps in turn
    /// (`send = "distribute"`) instead of sending every row to each
    /// (`send = "copy"`, the default).
    pub distribute: BTreeSet<String>,
    /// Where each step is drawn in the web UI's editor (`[layout]`,
    /// `step name = [x, y]`). Not used when running.
    pub layout: Layout,
    /// Annotations on the editor canvas; they do not affect execution.
    pub canvas_notes: Vec<CanvasNote>,
    /// Descriptions of individual settings; not used when running.
    pub setting_notes: Vec<SettingNote>,
    /// Comments from an imported XML source; not used when running.
    pub source_comments: Vec<SourceComment>,
}

/// A canvas annotation. The original Hop element is retained as JSON so
/// display settings Hoppin does not yet render are not discarded.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CanvasNote {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    /// Snapshot of the imported Hop element. `text` and geometry above are
    /// authoritative after editing; this retains otherwise unsupported settings.
    pub hop_source: Option<String>,
}

/// Parse notes strictly so malformed annotations cannot be silently lost.
pub fn parse_canvas_notes(value: &Value) -> Result<Vec<CanvasNote>, String> {
    value
        .clone()
        .try_into()
        .map_err(|e| format!("canvas_notes: {e}"))
}

/// Write notes outside the preceding TOML table.
pub fn write_canvas_notes(out: &mut String, notes: &[CanvasNote]) {
    for note in notes {
        let _ = writeln!(out, "\n[[canvas_notes]]");
        let _ = writeln!(out, "text = {}", q(&note.text));
        for (key, value) in [
            ("x", note.x),
            ("y", note.y),
            ("width", note.width),
            ("height", note.height),
        ] {
            if let Some(value) = value {
                let _ = writeln!(out, "{key} = {value}");
            }
        }
        if let Some(source) = &note.hop_source {
            let _ = writeln!(out, "hop_source = {}", q(source));
        }
    }
}

/// A description attached to a step or action setting.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SettingNote {
    pub step: String,
    pub key: String,
    pub text: String,
}

pub fn parse_setting_notes(value: &Value) -> Result<Vec<SettingNote>, String> {
    let notes: Vec<SettingNote> = value
        .clone()
        .try_into()
        .map_err(|e| format!("setting_notes: {e}"))?;
    let mut seen = BTreeSet::new();
    for note in &notes {
        if note.step.is_empty() || note.key.is_empty() {
            return Err("setting_notes: step and key must not be empty".into());
        }
        if !seen.insert((&note.step, &note.key)) {
            return Err(format!(
                "setting_notes: duplicate description for `{}` / `{}`",
                note.step, note.key
            ));
        }
    }
    Ok(notes)
}

pub fn write_setting_notes(out: &mut String, notes: &[SettingNote]) {
    for note in notes {
        let _ = writeln!(
            out,
            "\n[[setting_notes]]\nstep = {}\nkey = {}\ntext = {}",
            q(&note.step),
            q(&note.key),
            q(&note.text)
        );
    }
}

/// An XML source comment and its approximate position in the original tree.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceComment {
    pub parent: String,
    pub before_child: usize,
    pub text_offset: usize,
    pub text: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub generated_header: bool,
}

pub fn parse_source_comments(value: &Value) -> Result<Vec<SourceComment>, String> {
    value
        .clone()
        .try_into()
        .map_err(|e| format!("source_comments: {e}"))
}

pub fn write_source_comments(out: &mut String, comments: &[SourceComment]) {
    for comment in comments {
        let _ = writeln!(
            out,
            "\n[[source_comments]]\nparent = {}\nbefore_child = {}\ntext_offset = {}\ntext = {}",
            q(&comment.parent),
            comment.before_child,
            comment.text_offset,
            serde_json::to_string(&comment.text)
                .expect("strings are JSON serializable")
                .replace('\u{7f}', "\\u007f")
        );
        if comment.generated_header {
            out.push_str("generated_header = true\n");
        }
    }
}

/// Step name and `(x, y)` on the editor's canvas, in file order.
pub type Layout = Vec<(String, (i64, i64))>;

/// A link between two steps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HopDef {
    pub from: String,
    pub to: String,
    pub when: Route,
}

/// Which rows a hop carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Route {
    /// The step's rows (for a filter: the rows that match).
    #[default]
    Rows,
    /// A filter's rows that match (same as `Rows`).
    True,
    /// A filter's rows that do not match (otherwise left out).
    False,
    /// Rows the step rejects (otherwise reported and left out), with
    /// `error_step`, `error_column` and `error_reason` added.
    Error,
}

impl Route {
    pub fn name(self) -> &'static str {
        match self {
            Route::Rows => "rows",
            Route::True => "true",
            Route::False => "false",
            Route::Error => "error",
        }
    }
}

/// Columns added to rows on an error route.
pub const ERROR_COLUMNS: [&str; 3] = ["error_step", "error_column", "error_reason"];

#[derive(Debug, Clone, PartialEq)]
pub struct StepDef {
    pub name: String,
    pub kind: StepKind,
    /// Free text, e.g. what an import could not carry over.
    pub note: Option<String>,
}

/// What a step does. Every text setting may use `${PARAMETER}`.
#[derive(Debug, Clone, PartialEq)]
pub enum StepKind {
    CsvInput {
        file: String,
        /// `None`: detect.
        encoding: Option<String>,
        /// `None`: detect.
        delimiter: Option<String>,
        /// `None`: double quote; empty: quoting disabled; otherwise one ASCII byte.
        enclosure: Option<String>,
        null_values: Option<Vec<String>>,
        /// Empty source schema when an optional local file is absent.
        missing_columns: Option<Vec<String>>,
        /// Keep empty lines as rows of this many NULLs.
        blank_row_columns: Option<u64>,
        /// Read `""` as this text, apart from an empty unquoted value.
        quoted_empty: Option<String>,
        /// Add a row number column that starts again in every file.
        file_row_number: Option<String>,
        /// Minimum parsed data rows required in each input file.
        min_file_rows: u64,
        /// Exact parsed data row count for each required basename.
        expected_files: Option<Vec<(String, u64)>>,
        /// SHA-256 digests of the exact file bytes, keyed by expected basename.
        expected_sha256: Option<Vec<(String, String)>>,
        /// Optional exact byte counts of file bytes.
        expected_bytes: Option<Vec<(String, u64)>>,
        /// Earliest acceptable modification time as Unix seconds.
        min_modified_unix: Option<String>,
        /// `None`: detect.
        header: Option<bool>,
        window: RecordWindow,
        /// Request headers when `file` is an https:// URL.
        headers: Vec<(String, String)>,
    },
    ExcelInput {
        file: String,
        /// Select Calamine for XLSX; false uses the default row reader.
        xlsx_calamine: bool,
        /// Sheet name (`None`: the first sheet).
        sheet: Option<String>,
        /// 1-based header row (`None`: detect; 0: no header).
        header_row: Option<u32>,
        /// Cells to read, `B3:F200` (`None`: the whole sheet).
        range: Option<String>,
        /// Request headers when `file` is an https:// URL.
        headers: Vec<(String, String)>,
    },
    CsvOutput {
        file: String,
        header: bool,
        footer: bool,
        line_ending: Option<String>,
        ending_line: Option<String>,
        enclosure: Option<String>,
        trim_columns: Vec<(String, String)>,
        null_tokens: Vec<(String, String)>,
        hop_compat: bool,
        hop_enclosure_fix_disabled: bool,
        validate_csv: bool,
        quote_all: bool,
        min_rows: u64,
        null_token: Option<String>,
        /// Default UTF-8.
        encoding: Option<String>,
        /// Default `,`.
        delimiter: Option<String>,
    },
    ExcelOutput {
        file: String,
    },
    /// JSON Lines (one object per line) or a JSON array of objects.
    JsonInput {
        file: String,
        /// `lines` or `array` (`None`: detect).
        format: Option<String>,
        /// Dotted path to the array inside the document (`data.items`).
        path: Option<String>,
        /// Columns to read, in this order (empty: every key, in order of
        /// first appearance).
        columns: Vec<String>,
        /// Arrays inside each record made into rows.
        explode: crate::json::Explode,
        /// Request headers when `file` is an https:// URL.
        headers: Vec<(String, String)>,
    },
    JsonOutput {
        file: String,
        /// `lines` (default) or `array`.
        format: Option<String>,
    },
    /// Hop Enhanced JSON file output.
    JsonGroupFile {
        file: String,
        config: Box<crate::json_group::JsonGroupConfig>,
        key_elements: Vec<String>,
        newline: bool,
        create_empty: bool,
    },
    /// An XML document shaped by a template (see [`crate::xml_out`]).
    XmlOutput {
        file: String,
        template: String,
        /// No line breaks or indentation.
        compact: bool,
        /// Write `<x/>` for a NULL value (`true`, the default) or leave the
        /// element out.
        empty_elements: bool,
    },
    /// One row per element that `loop` finds (see [`crate::xml`]).
    XmlInput {
        file: String,
        /// `/orders/order`.
        r#loop: String,
        /// Column name and path relative to the loop element.
        fields: Vec<(String, String)>,
        /// Request headers when `file` is an https:// URL.
        headers: Vec<(String, String)>,
    },
    /// An Apache Parquet file (see [`crate::parquet`]).
    ParquetInput {
        file: String,
        /// Columns to read, in this order (empty: all).
        columns: Vec<String>,
        /// Request headers when `file` is an https:// URL.
        headers: Vec<(String, String)>,
    },
    ParquetOutput {
        file: String,
        /// `snappy` (default), `zstd` or `none`.
        compression: Option<String>,
    },
    /// Rows from a JSON web API, page by page (see [`crate::rest`]).
    RestInput {
        url: String,
        /// `GET` (default) or `POST`.
        method: Option<String>,
        /// Request headers, usually `{ Authorization = "Bearer ${API_TOKEN}" }`.
        headers: Vec<(String, String)>,
        /// Request body for POST.
        body: Option<String>,
        /// Dotted path to the rows in each response.
        path: Option<String>,
        columns: Vec<String>,
        /// Arrays inside each row made into rows.
        explode: crate::json::Explode,
        /// Dotted path to the next page's URL (or cursor) in the response.
        next: Option<String>,
        /// Send the value at `next` as this query parameter.
        cursor_param: Option<String>,
        /// Page number query parameter (stops at a page with no rows).
        page_param: Option<String>,
        /// First page number (default 1).
        page_start: Option<i64>,
        /// Stop with an error past this many pages (default 1000).
        max_pages: Option<u64>,
    },
    /// Read a table or the result of a query (PostgreSQL, MySQL, MariaDB,
    /// SQLite).
    DbInput {
        /// Connection URL, usually `${DWH_URL}` so that the password stays
        /// out of the file.
        url: String,
        /// `SELECT ...`; or
        query: Option<String>,
        /// a table (`schema.table`) to read whole.
        table: Option<String>,
        /// Read only rows after the last row of the last successful run
        /// (saved in the state file), by this column.
        incremental: Option<String>,
        /// `incremental-key`: columns that tell rows with the same
        /// `incremental` value apart (empty: the primary key of `table`).
        incremental_key: Vec<String>,
        /// `lookback`: read this much before the last value again
        /// (`"30m"`, `"2d"`, or a number).
        lookback: Option<String>,
        /// `incremental-nulls = "every-run"`: read rows with NULL in the
        /// column on every run (default: the first run only).
        nulls_every_run: bool,
    },
    /// Add the rows to a table, in one transaction: all rows or none.
    DbOutput {
        url: String,
        table: String,
        /// Delete the table's rows first (in the same transaction).
        truncate: bool,
        /// Minimum accepted rows for a full replacement.
        min_rows: u64,
        work_table: Option<String>,
        /// `None`: add the rows; otherwise upsert / update / delete by `keys`.
        mode: Option<MergeMode>,
        /// Columns that identify a row (for `mode`).
        keys: Vec<String>,
        /// Columns to overwrite on a match (empty: all but the keys).
        update: Vec<String>,
        /// External Snowflake stage and matching S3 folder for bulk COPY.
        stage: Option<String>,
        stage_url: Option<String>,
    },
    /// Applies the rows of a `diff` to a table by their flag: inserts the
    /// new ones, updates the changed ones and deletes the deleted ones (as
    /// Apache Hop's Synchronize after merge). Rows with another flag
    /// (`identical`) are left out.
    DbSync {
        url: String,
        table: String,
        /// Columns that identify a row (default: the table's primary key).
        keys: Vec<String>,
        /// Columns to overwrite on an update (empty: all but the keys).
        update: Vec<String>,
        /// The column with the flag (default `flag`).
        flag: String,
        /// Flag values (defaults `new`, `changed`, `deleted`).
        insert_when: String,
        update_when: String,
        delete_when: String,
    },
    /// Keep these columns, in this order.
    Select {
        columns: Vec<String>,
        keep_unspecified: bool,
    },
    /// Drop these columns.
    Remove {
        columns: Vec<String>,
    },
    /// Copy one existing field to another, keeping the schema.
    CopyField {
        from: String,
        to: String,
    },
    /// Set an existing column from text, retaining its type.
    SetConstant {
        column: String,
        value: Option<String>,
        resolve: bool,
    },
    /// Rename columns (old → new).
    Rename {
        columns: Vec<(String, String)>,
    },
    /// Add columns with a fixed text value.
    Constant {
        columns: Vec<(String, String)>,
    },
    /// Convert columns to types (`integer`, `decimal(12,2)`, `date`, ...).
    Cast {
        columns: Vec<(String, DataType)>,
    },
    /// Keep the rows matching the condition (see [`crate::expr`]).
    Filter {
        condition: String,
    },
    /// Ordered Apache Hop JavaScript status decisions.
    HopRowStatus {
        cases: Vec<(String, String)>,
        otherwise: String,
        string_fields: Vec<String>,
    },
    /// Validate a required ISO-style date and retain only the configured year.
    HopYearGuard {
        field: String,
        year: String,
        footer_values: Vec<String>,
    },
    /// Set columns from expressions (see [`crate::expr`]); new columns are
    /// added at the end.
    Calc {
        columns: Vec<(String, String)>,
    },
    /// Replace values by a table (`"A" = "法人"`); `""` stands for empty.
    Map {
        column: String,
        /// Write to this column instead of replacing `column`.
        to: Option<String>,
        values: Vec<(String, String)>,
        /// For values not in the table (default: keep them; with `to`: empty).
        default: Option<String>,
    },
    /// Replace empty values (per column, or `all` columns).
    IfNull {
        columns: Vec<(String, String)>,
        all: Option<String>,
    },
    /// Sort rows: `"列"`, `"列 desc"`, `"列 ignore-case"`.
    Sort {
        columns: Vec<String>,
        /// Memory before using temporary files (`512MB`).
        memory: Option<String>,
    },
    /// One row per group with aggregates (`"合計" = "sum(金額)"`).
    GroupBy {
        group: Vec<String>,
        aggregates: Vec<(String, String)>,
        memory: Option<String>,
        ignore_field: Option<String>,
    },
    /// Attach aggregates to every row of each consecutive group.
    GroupByAll {
        group: Vec<String>,
        aggregates: Vec<(String, String)>,
        memory: Option<String>,
        line_number: Option<String>,
        ignore_field: Option<String>,
    },
    /// Keep the first row of each combination of `columns` (all columns
    /// when empty).
    Unique {
        columns: Vec<String>,
    },
    /// Keep one row per consecutive group, optionally adding its size.
    UniqueConsecutive {
        columns: Vec<String>,
        count: Option<String>,
        ignore_case: Vec<String>,
    },
    /// Joins the rows of two steps on key columns.
    Join {
        /// The step whose rows come first in each output row.
        left: String,
        right: String,
        /// Key columns of the left rows.
        keys: Vec<String>,
        /// Key columns of the right rows (the same names when empty).
        right_keys: Vec<String>,
        /// `inner`, `left`, `right`, `full` or `cross` (every pair, no keys).
        how: String,
        memory: Option<String>,
    },
    /// Adds columns from the rows of another step (a lookup table).
    Lookup {
        /// The step with the lookup table.
        from: String,
        /// Main column, lookup column.
        keys: Vec<(String, String)>,
        /// Lookup column, new column.
        values: Vec<(String, String)>,
        /// New column, value when no row matches.
        defaults: Vec<(String, String)>,
        /// A key found more than once takes its first row (default: last).
        first: bool,
        memory: Option<String>,
    },
    /// Sends each row to one next step, chosen by the value of a column.
    Switch {
        column: String,
        /// Value, next step. The value `""` matches empty values.
        cases: Vec<(String, String)>,
        /// The next step for other values (left out when not given).
        default: Option<String>,
        /// Match when the value contains the case text.
        contains: bool,
    },
    /// All rows of `head`, then all rows of `tail`.
    Append {
        head: String,
        tail: String,
        memory: Option<String>,
    },
    /// Rejects rows that break the rules of their columns.
    Validate {
        rules: Vec<crate::validate::Rule>,
        /// Report every broken rule of a row.
        all: bool,
    },
    /// Adds columns from a database table (read once, like a `lookup`
    /// whose table is a `db-input`).
    DbLookup {
        url: String,
        table: Option<String>,
        query: Option<String>,
        keys: Vec<(String, String)>,
        values: Vec<(String, String)>,
        defaults: Vec<(String, String)>,
        memory: Option<String>,
    },
    /// Replaces personal data with made-up values (Hop's Mask fields).
    Mask(Box<Vec<crate::mask::MaskColumn>>),
    /// Adds a column with a running number.
    Sequence {
        column: String,
        start: i64,
        increment: i64,
        /// After this, start over.
        max: Option<i64>,
        /// Start over when these columns change from the row before.
        reset: Vec<String>,
    },
    /// Splits a column into several columns.
    Split {
        column: String,
        /// The separator text, or a regular expression with `regex`.
        separator: String,
        regex: bool,
        into: Vec<String>,
        keep: bool,
        /// Append the split fields at the end when keeping the source.
        append: bool,
    },
    /// Put consecutive rows into columns using the last row as a base.
    Flatten {
        column: String,
        into: Vec<String>,
    },
    /// One row per part of a column.
    SplitRows {
        column: String,
        separator: String,
        regex: bool,
        to: Option<String>,
        number: Option<String>,
        /// Parts may be enclosed in this character (`"`): a separator
        /// inside is part of the value, the enclosure is removed and a
        /// doubled one is one character.
        enclosure: Option<String>,
    },
    /// Marks the last row of an input stream.
    DetectLastRow {
        column: Option<String>,
    },
    /// Check a local path in each input row.
    FileExists {
        column: String,
        result: String,
        file_type: Option<String>,
    },
    /// The input row and a configured number of copies.
    CloneRows {
        count: i64,
        count_column: Option<String>,
        flag: Option<String>,
        number: Option<String>,
    },
    /// One row per element of a JSON array held as text in a column (see
    /// [`crate::json::JsonExplode`]).
    JsonExplode {
        column: String,
        /// Path to the array inside the JSON (`items`, `$.data.items`).
        path: Option<String>,
        /// Column name and path inside each element (empty: the element
        /// replaces the column).
        fields: Vec<(String, String)>,
        /// Column for the element's position (1, 2, ...).
        number: Option<String>,
        /// Keep a row whose array is empty or missing (default true).
        keep_empty: bool,
        /// Keep the JSON column (with `fields`).
        keep: bool,
    },
    /// Extract fields from YAML text, appending one or more rows.
    YamlFields {
        column: String,
        fields: Vec<(String, String)>,
    },
    /// Hop Field Splitter with an enclosure, retaining the enclosure.
    HopFieldSplit {
        column: String,
        separator: String,
        enclosure: String,
        escape: Option<String>,
        into: Vec<String>,
        keep: bool,
    },
    /// Map CSV columns as declared by Apache Hop.
    CsvFields {
        columns: Vec<String>,
        header: bool,
    },
    /// Generate a JSON value per group of consecutive rows.
    JsonGroup(Box<crate::json_group::JsonGroupConfig>),
    /// Rows to columns: one row per group, a column per key value.
    Pivot {
        /// The column whose value picks the new column.
        key: String,
        /// Group columns (all columns but the key and values when empty).
        group: Vec<String>,
        columns: Vec<PivotColumn>,
        memory: Option<String>,
    },
    /// Hop-style pivot: groups consecutive rows.
    HopPivot {
        key: String,
        group: Vec<String>,
        columns: Vec<PivotColumn>,
        memory: Option<String>,
    },
    /// Columns to rows: one row per label.
    Unpivot {
        /// New column with the label.
        key: String,
        /// Source column, label, target column.
        columns: Vec<(String, String, String)>,
    },
    /// Values from earlier or later rows of the same group
    /// (`"前月" = "lag(金額)"`).
    Window {
        group: Vec<String>,
        /// New column, function.
        columns: Vec<(String, String)>,
    },
    /// A query or statement run once per row (`?` from columns).
    DbQuery(Box<crate::db_query::DbQueryOptions>),
    /// Replace null values according to each field's type.
    IfNullType {
        values: Vec<(String, String)>,
    },
    /// Carries values down to the next rows (fill down).
    Repeat {
        group: Vec<String>,
        columns: Vec<crate::repeat::RepeatColumn>,
    },
    /// Compares the rows of two steps on key columns and flags each row
    /// `identical`, `changed`, `new` or `deleted`.
    Diff {
        /// The old version (the main input).
        reference: String,
        /// The new version.
        compare: String,
        keys: Vec<String>,
        /// Columns compared (all but the keys when empty).
        values: Vec<String>,
        flag: String,
        /// A column with the changed values as JSON
        /// (`{"changes":[{"name":{"from":"a","to":"b"}}]}`).
        changes: Option<String>,
        /// Columns copied from either version: new name → `reference.col`
        /// or `compare.col` (empty when that version has no row).
        keep: Vec<(String, String)>,
        /// Inputs may have different columns (output: the reference's
        /// columns, then the compared rows' others; missing ones NULL).
        align: bool,
        memory: Option<String>,
    },
    /// A slowly changing dimension (type 2) in a database table.
    Dimension(Box<crate::dimension::DimensionSpec>),
    /// Wait for a fixed number of milliseconds before forwarding each row.
    Delay {
        millis: u64,
    },
    /// Delay rows using values from input fields.
    DynamicDelay {
        amount: u64,
        scale: u64,
        timeout_field: Option<String>,
        scale_field: Option<String>,
    },
    /// Passes rows through unchanged.
    Pass,
    /// Rows written in the definition (Hop's Data grid and Generate rows).
    DataGrid {
        columns: Vec<String>,
        /// Values as text; an empty value is NULL.
        rows: Vec<Vec<String>>,
        /// How many times the rows are sent (default 1).
        repeat: u64,
    },
    /// Stops the run (nothing is written) when more than `threshold` rows
    /// reach it.
    Abort {
        threshold: u64,
        message: Option<String>,
    },
    /// Passes rows through and prints them to the log (standard error).
    Log {
        /// Columns printed (all when empty).
        columns: Vec<String>,
        /// Print at most this many rows.
        limit: Option<u64>,
        message: Option<String>,
    },
    /// Sends one row of NULLs when its input has no rows, nothing otherwise.
    DetectEmpty,
    /// Passes rows through and keeps the values of its one row as variables
    /// (`column`, `VARIABLE`) for the actions after the pipeline in a
    /// workflow, as Apache Hop's Set variables. More than one row stops the
    /// run.
    SetVariables {
        columns: Vec<(String, String)>,
        /// (variable, value) used when no row arrives or the value is empty.
        defaults: Vec<(String, String)>,
    },
    /// Passes rows through and hands them to the workflow, which gives them
    /// to the next pipeline's `from-result` step (Hop's Copy rows to
    /// result).
    ToResult,
    /// Reads the rows the previous pipeline in the workflow handed on with
    /// `to-result` (Hop's Get rows from result); values are text, a missing
    /// column is NULL. Without `columns`, the columns handed on. No rows
    /// when run on its own.
    FromResult {
        columns: Vec<String>,
    },
    /// One web request per row; the response is added as columns (see
    /// [`crate::http`]).
    Http(Box<crate::http::HttpOptions>),
    /// Runs a pipeline or workflow once per row (see [`crate::run_each`]).
    RunEach(Box<crate::run_each::RunEachOptions>),
    /// Reads the records of a Kafka topic (see [`crate::kafka`]).
    KafkaInput(Box<crate::kafka::KafkaInputOptions>),
    /// Sends rows to a Kafka topic and passes them on.
    KafkaOutput(Box<crate::kafka::KafkaOutputOptions>),
    /// One row per file in a folder (Hop's Get file names).
    FileList {
        folder: String,
        /// `*` and `?` wildcards (default `*`).
        pattern: String,
        /// A regular expression for the whole name, instead of `pattern`.
        regex: Option<String>,
        /// Exclude names matching this whole-name regular expression.
        exclude_regex: Option<String>,
        subfolders: bool,
        types: crate::flow::ListTypes,
        /// Stop when nothing matches (default: no rows).
        fail_if_none: bool,
        /// Add a `content` column with each file's text (UTF-8).
        content: bool,
    },
    /// One row per entry of a Java `.properties` file: `key`, `value`.
    PropertiesInput {
        file: String,
        /// Stop when the file is missing (default); otherwise no rows.
        required: bool,
    },
}

/// One new column of a `pivot` step.
#[derive(Debug, Clone, PartialEq)]
pub struct PivotColumn {
    pub name: String,
    /// The key value whose rows fill the column.
    pub key: String,
    /// The column with the values.
    pub value: String,
    /// How several values combine (`last`, `sum`, ...).
    pub aggregate: String,
}

/// Step types, as written in the file.
pub const STEP_TYPES: &[&str] = &[
    "csv-input",
    "excel-input",
    "csv-output",
    "excel-output",
    "json-input",
    "json-output",
    "json-group-output",
    "xml-output",
    "xml-input",
    "parquet-input",
    "parquet-output",
    "rest-input",
    "db-input",
    "db-output",
    "db-sync",
    "select",
    "remove",
    "copy-field",
    "set-constant",
    "rename",
    "constant",
    "cast",
    "filter",
    "calc",
    "map",
    "if-null",
    "sort",
    "group-by",
    "group-by-all",
    "unique",
    "unique-consecutive",
    "join",
    "lookup",
    "switch",
    "append",
    "validate",
    "db-lookup",
    "sequence",
    "mask",
    "split",
    "split-rows",
    "flatten",
    "clone-rows",
    "file-exists",
    "detect-last-row",
    "json-explode",
    "yaml-fields",
    "csv-fields",
    "hop-field-split",
    "json-group",
    "pivot",
    "hop-pivot",
    "unpivot",
    "window",
    "repeat",
    "if-null-type",
    "db-query",
    "diff",
    "dimension",
    "pass",
    "delay",
    "delay-fields",
    "data-grid",
    "abort",
    "log",
    "detect-empty",
    "set-variables",
    "to-result",
    "from-result",
    "file-list",
    "properties-input",
    "http",
    "run-each",
    "kafka-input",
    "kafka-output",
];

impl StepKind {
    /// Whether the step changes something outside the run while it runs
    /// (a database, a message topic, a web service, child runs), so that a
    /// preview must not run it. Database outputs count; file outputs do
    /// not (they write only when the run commits, to the files named).
    pub fn writes(&self) -> bool {
        match self {
            StepKind::DbOutput { .. }
            | StepKind::DbSync { .. }
            | StepKind::Dimension(_)
            | StepKind::KafkaOutput(_)
            | StepKind::RunEach(_) => true,
            StepKind::DbQuery(d) => d.may_write(),
            StepKind::Http(h) => {
                h.method_column.is_some()
                    || h.method.as_deref().is_some_and(|m| {
                        !["GET", "HEAD", "OPTIONS"].contains(&m.to_ascii_uppercase().as_str())
                    })
            }
            _ => false,
        }
    }

    pub fn type_name(&self) -> &'static str {
        match self {
            StepKind::CsvInput { .. } => "csv-input",
            StepKind::ExcelInput { .. } => "excel-input",
            StepKind::CsvOutput { .. } => "csv-output",
            StepKind::ExcelOutput { .. } => "excel-output",
            StepKind::JsonInput { .. } => "json-input",
            StepKind::RestInput { .. } => "rest-input",
            StepKind::JsonOutput { .. } => "json-output",
            StepKind::JsonGroupFile { .. } => "json-group-output",
            StepKind::XmlOutput { .. } => "xml-output",
            StepKind::XmlInput { .. } => "xml-input",
            StepKind::ParquetInput { .. } => "parquet-input",
            StepKind::ParquetOutput { .. } => "parquet-output",
            StepKind::DbInput { .. } => "db-input",
            StepKind::DbOutput { .. } => "db-output",
            StepKind::DbSync { .. } => "db-sync",
            StepKind::Select { .. } => "select",
            StepKind::Remove { .. } => "remove",
            StepKind::CopyField { .. } => "copy-field",
            StepKind::SetConstant { .. } => "set-constant",
            StepKind::Rename { .. } => "rename",
            StepKind::Constant { .. } => "constant",
            StepKind::Cast { .. } => "cast",
            StepKind::Filter { .. } => "filter",
            StepKind::HopRowStatus { .. } => "hop-row-status",
            StepKind::HopYearGuard { .. } => "hop-year-guard",
            StepKind::Calc { .. } => "calc",
            StepKind::Map { .. } => "map",
            StepKind::IfNull { .. } => "if-null",
            StepKind::Sort { .. } => "sort",
            StepKind::GroupBy { .. } => "group-by",
            StepKind::GroupByAll { .. } => "group-by-all",
            StepKind::Unique { .. } => "unique",
            StepKind::UniqueConsecutive { .. } => "unique-consecutive",
            StepKind::Join { .. } => "join",
            StepKind::Lookup { .. } => "lookup",
            StepKind::Switch { .. } => "switch",
            StepKind::Append { .. } => "append",
            StepKind::Validate { .. } => "validate",
            StepKind::DbLookup { .. } => "db-lookup",
            StepKind::Sequence { .. } => "sequence",
            StepKind::Mask(_) => "mask",
            StepKind::Split { .. } => "split",
            StepKind::SplitRows { .. } => "split-rows",
            StepKind::Flatten { .. } => "flatten",
            StepKind::DetectLastRow { .. } => "detect-last-row",
            StepKind::CloneRows { .. } => "clone-rows",
            StepKind::FileExists { .. } => "file-exists",
            StepKind::JsonExplode { .. } => "json-explode",
            StepKind::YamlFields { .. } => "yaml-fields",
            StepKind::CsvFields { .. } => "csv-fields",
            StepKind::HopFieldSplit { .. } => "hop-field-split",
            StepKind::JsonGroup(_) => "json-group",
            StepKind::Pivot { .. } => "pivot",
            StepKind::HopPivot { .. } => "hop-pivot",
            StepKind::Unpivot { .. } => "unpivot",
            StepKind::Window { .. } => "window",
            StepKind::Repeat { .. } => "repeat",
            StepKind::IfNullType { .. } => "if-null-type",
            StepKind::DbQuery(_) => "db-query",
            StepKind::Diff { .. } => "diff",
            StepKind::Dimension(_) => "dimension",
            StepKind::Pass => "pass",
            StepKind::Delay { .. } => "delay",
            StepKind::DynamicDelay { .. } => "delay-fields",
            StepKind::DataGrid { .. } => "data-grid",
            StepKind::Abort { .. } => "abort",
            StepKind::Log { .. } => "log",
            StepKind::SetVariables { .. } => "set-variables",
            StepKind::ToResult => "to-result",
            StepKind::FromResult { .. } => "from-result",
            StepKind::DetectEmpty => "detect-empty",
            StepKind::FileList { .. } => "file-list",
            StepKind::PropertiesInput { .. } => "properties-input",
            StepKind::KafkaInput(_) => "kafka-input",
            StepKind::KafkaOutput(_) => "kafka-output",
            StepKind::Http(_) => "http",
            StepKind::RunEach(_) => "run-each",
        }
    }

    /// For steps with two inputs: the step that feeds the second input.
    pub fn second_input(&self) -> Option<&str> {
        match self {
            StepKind::Join { right, .. } => Some(right),
            StepKind::Lookup { from, .. } => Some(from),
            StepKind::Append { tail, .. } => Some(tail),
            StepKind::Diff { compare, .. } => Some(compare),
            _ => None,
        }
    }

    /// Request headers of a file input (for a file at an https:// URL).
    pub fn file_headers(&self) -> &[(String, String)] {
        match self {
            StepKind::CsvInput { headers, .. }
            | StepKind::ExcelInput { headers, .. }
            | StepKind::JsonInput { headers, .. }
            | StepKind::XmlInput { headers, .. }
            | StepKind::ParquetInput { headers, .. } => headers,
            _ => &[],
        }
    }

    /// A `rest-input` step's settings.
    pub fn rest_options(&self) -> Option<crate::rest::RestOptions> {
        match self {
            StepKind::RestInput {
                url,
                method,
                headers,
                body,
                path,
                next,
                cursor_param,
                page_param,
                page_start,
                max_pages,
                ..
            } => Some(crate::rest::RestOptions {
                url: url.clone(),
                method: method.clone(),
                headers: headers.clone(),
                body: body.clone(),
                path: path.clone(),
                next: next.clone(),
                cursor_param: cursor_param.clone(),
                page_param: page_param.clone(),
                page_start: *page_start,
                max_pages: *max_pages,
            }),
            _ => None,
        }
    }

    pub fn is_input(&self) -> bool {
        matches!(
            self,
            StepKind::CsvInput { .. }
                | StepKind::ExcelInput { .. }
                | StepKind::JsonInput { .. }
                | StepKind::ParquetInput { .. }
                | StepKind::XmlInput { .. }
                | StepKind::RestInput { .. }
                | StepKind::DbInput { .. }
                | StepKind::DataGrid { .. }
                | StepKind::FromResult { .. }
                | StepKind::FileList { .. }
                | StepKind::PropertiesInput { .. }
                | StepKind::KafkaInput(_)
        )
    }

    /// Steps that may end a branch without an output: `pass`, `abort`,
    /// `log`, `set-variables`, `to-result`, `filter`, `http`, `run-each`,
    /// `kafka-output` and a `db-query` with `execute` (whose requests or
    /// runs may be the point). Their rows are dropped, as at the end of a
    /// branch in Apache Hop.
    pub fn may_end_branch(&self) -> bool {
        matches!(
            self,
            StepKind::Pass
                | StepKind::Delay { .. }
                | StepKind::DynamicDelay { .. }
                | StepKind::Abort { .. }
                | StepKind::Log { .. }
                | StepKind::SetVariables { .. }
                | StepKind::ToResult
                | StepKind::Filter { .. }
                | StepKind::HopRowStatus { .. }
                | StepKind::HopYearGuard { .. }
                | StepKind::Http(_)
                | StepKind::RunEach(_)
                | StepKind::KafkaOutput(_)
        ) || matches!(self, StepKind::DbQuery(d) if d.execute)
    }

    pub fn is_output(&self) -> bool {
        matches!(
            self,
            StepKind::CsvOutput { .. }
                | StepKind::ExcelOutput { .. }
                | StepKind::JsonOutput { .. }
                | StepKind::JsonGroupFile { .. }
                | StepKind::XmlOutput { .. }
                | StepKind::ParquetOutput { .. }
                | StepKind::DbOutput { .. }
                | StepKind::DbSync { .. }
        )
    }
}

/// Parses a data type: `string`, `integer`, `decimal(12,2)`, `float`,
/// `boolean`, `date`, `timestamp` (any case; `text`, `int`, `number`, `bool`
/// also accepted).
pub fn parse_type(s: &str) -> Result<DataType, String> {
    let t = s.trim().to_ascii_lowercase().replace(' ', "");
    Ok(match t.as_str() {
        "string" | "text" | "varchar" => DataType::String,
        "integer" | "int" | "bigint" => DataType::Integer,
        "float" | "double" => DataType::Float,
        "boolean" | "bool" => DataType::Boolean,
        "date" => DataType::Date,
        "timestamp" | "datetime" => DataType::Timestamp,
        "decimal" | "number" | "numeric" => DataType::Decimal {
            precision: 38,
            scale: 10,
        },
        _ => {
            let inner = t
                .strip_prefix("decimal(")
                .or_else(|| t.strip_prefix("number("))
                .or_else(|| t.strip_prefix("numeric("))
                .and_then(|r| r.strip_suffix(')'));
            let parsed = inner.and_then(|r| {
                let (p, s) = r.split_once(',').unwrap_or((r, "0"));
                Some((p.parse::<u8>().ok()?, s.parse::<u8>().ok()?))
            });
            match parsed {
                Some((precision, scale)) if (1..=38).contains(&precision) && scale <= precision => {
                    DataType::Decimal { precision, scale }
                }
                _ => {
                    return Err(format!(
                        "unknown type `{s}` (types: string, integer, decimal(12,2), float, boolean, date, timestamp)"
                    ));
                }
            }
        }
    })
}

pub(crate) fn type_text(t: DataType) -> String {
    t.to_string()
}

/// Reads a definition file.
pub fn read(path: &Path) -> Result<PipelineDef, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("{}: cannot read the file: {e}", path.display()))?;
    parse(&text).map_err(|e| format!("{}: {e}", path.display()))
}

fn unknown_key(key: &str, allowed: &[&str], what: &str) -> String {
    match closest(key, allowed.iter().copied()) {
        Some(c) => format!("unknown setting `{key}` in {what} (did you mean `{c}`?)"),
        None => format!(
            "unknown setting `{key}` in {what} (settings: {})",
            allowed.join(", ")
        ),
    }
}

fn text(v: &Value, what: &str) -> Result<String, String> {
    match v {
        Value::String(s) => Ok(s.clone()),
        Value::Integer(i) => Ok(i.to_string()),
        Value::Float(f) => Ok(f.to_string()),
        Value::Boolean(b) => Ok(b.to_string()),
        _ => Err(format!("{what} must be text, for example \"value\"")),
    }
}

pub(crate) fn list(v: &Value, what: &str) -> Result<Vec<String>, String> {
    match v {
        Value::Array(a) => a.iter().map(|x| text(x, what)).collect(),
        Value::String(s) => Ok(vec![s.clone()]),
        _ => Err(format!("{what} must be a list, for example [\"a\", \"b\"]")),
    }
}

/// `["a", "b"]` (the same name on both sides) or `{ "a" = "x" }`.
fn list_or_pairs(v: &Value, what: &str) -> Result<Vec<(String, String)>, String> {
    match v {
        Value::Table(_) => pairs(v, what),
        _ => Ok(list(v, what)?.into_iter().map(|c| (c.clone(), c)).collect()),
    }
}

fn pairs(v: &Value, what: &str) -> Result<Vec<(String, String)>, String> {
    match v {
        Value::Table(t) => t
            .iter()
            .map(|(k, v)| Ok((k.clone(), text(v, &format!("{what}.{k}"))?)))
            .collect(),
        _ => Err(format!(
            "{what} must be a table, for example {{ \"old\" = \"new\" }}"
        )),
    }
}

/// Parses definition text.
pub fn parse(src: &str) -> Result<PipelineDef, String> {
    let root: Table = src.parse().map_err(|e: toml::de::Error| {
        let msg = e.to_string();
        let hint = if msg.contains("invalid unquoted key") {
            "\n(names with characters other than A-Z, 0-9, `-` and `_` need quotes: { \"金額\" = \"数量 * 単価\" })"
        } else {
            ""
        };
        format!("not a valid definition file: {}{hint}", msg.trim())
    })?;
    const TOP: &[&str] = &[
        "format",
        "name",
        "description",
        "fail-on-rejected",
        "parameters",
        "steps",
        "hops",
        "layout",
        "canvas_notes",
        "setting_notes",
        "source_comments",
    ];
    for k in root.keys() {
        if !TOP.contains(&k.as_str()) {
            return Err(unknown_key(k, TOP, "the file"));
        }
    }
    if let Some(f) = root.get("format")
        && f.as_integer() != Some(1)
    {
        return Err("this file needs a newer Hoppin (`format` is not 1)".into());
    }
    let name = root
        .get("name")
        .map(|v| text(v, "name"))
        .transpose()?
        .unwrap_or_default();
    let description = root
        .get("description")
        .map(|v| text(v, "description"))
        .transpose()?;
    let parameters = root
        .get("parameters")
        .map(|v| pairs(v, "parameters"))
        .transpose()?
        .unwrap_or_default();

    let steps_v = root.get("steps").ok_or(
        "no steps: add a [[steps]] section for each step (an input, transforms, an output)",
    )?;
    let Value::Array(steps_a) = steps_v else {
        return Err("`steps` must be [[steps]] sections".into());
    };
    let mut steps = Vec::new();
    let mut names = BTreeSet::new();
    let mut distribute = BTreeSet::new();
    for (i, s) in steps_a.iter().enumerate() {
        let Value::Table(t) = s else {
            return Err(format!("step {} is not a [[steps]] section", i + 1));
        };
        let step = parse_step(t, i + 1)?;
        match t
            .get("send")
            .map(|v| text(v, "send"))
            .transpose()?
            .as_deref()
        {
            None | Some("copy") => {}
            Some("distribute") => {
                distribute.insert(step.name.clone());
            }
            Some(other) => {
                return Err(format!(
                    "step {} (`{}`): unknown `send = \"{other}\"` (copy: every next step gets every row; distribute: the rows are dealt out in turn)",
                    i + 1,
                    step.name
                ));
            }
        }
        if !names.insert(step.name.clone()) {
            return Err(format!(
                "step {} (`{}`): another step has the same name; step names must be unique",
                i + 1,
                step.name
            ));
        }
        steps.push(step);
    }
    let mut hops = Vec::new();
    if let Some(h) = root.get("hops") {
        let Value::Array(a) = h else {
            return Err("`hops` must be [[hops]] sections with `from` and `to`".into());
        };
        for (i, h) in a.iter().enumerate() {
            let t = h
                .as_table()
                .ok_or_else(|| format!("hop {} is not a [[hops]] section", i + 1))?;
            for k in t.keys() {
                if !["from", "to", "when"].contains(&k.as_str()) {
                    return Err(unknown_key(
                        k,
                        &["from", "to", "when"],
                        &format!("hop {}", i + 1),
                    ));
                }
            }
            let get = |k: &str| -> Result<String, String> {
                let v = t
                    .get(k)
                    .ok_or_else(|| format!("hop {} needs `{k}`", i + 1))?;
                let v = text(v, k)?;
                if !names.contains(&v) {
                    let hint = closest(&v, names.iter().map(String::as_str))
                        .map(|c| format!(" (did you mean `{c}`?)"))
                        .unwrap_or_default();
                    return Err(format!("hop {}: no step named `{v}`{hint}", i + 1));
                }
                Ok(v)
            };
            let when = match t.get("when").map(|v| text(v, "when")).transpose()? {
                None => Route::Rows,
                Some(w) => match w.to_ascii_lowercase().as_str() {
                    "rows" | "" => Route::Rows,
                    "true" => Route::True,
                    "false" => Route::False,
                    "error" | "errors" => Route::Error,
                    other => {
                        return Err(format!(
                            "hop {}: unknown `when = \"{other}\"` (rows, true, false or error)",
                            i + 1
                        ));
                    }
                },
            };
            hops.push(HopDef {
                from: get("from")?,
                to: get("to")?,
                when,
            });
        }
    }
    let layout = match root.get("layout") {
        None => Vec::new(),
        Some(v) => parse_layout(v)?,
    };
    Ok(PipelineDef {
        name,
        description,
        fail_on_rejected: root
            .get("fail-on-rejected")
            .map(|v| v.as_bool().ok_or("fail-on-rejected must be true or false"))
            .transpose()?
            .unwrap_or(false),
        parameters,
        steps,
        hops,
        distribute,
        layout,
        canvas_notes: root
            .get("canvas_notes")
            .map(parse_canvas_notes)
            .transpose()?
            .unwrap_or_default(),
        setting_notes: root
            .get("setting_notes")
            .map(parse_setting_notes)
            .transpose()?
            .unwrap_or_default(),
        source_comments: root
            .get("source_comments")
            .map(parse_source_comments)
            .transpose()?
            .unwrap_or_default(),
    })
}

/// `[layout]`: `step name = [x, y]`. Names of steps that are gone are
/// kept but not written back.
pub(crate) fn parse_layout(v: &Value) -> Result<Layout, String> {
    let t = v
        .as_table()
        .ok_or("`layout` must be a [layout] section: step name = [x, y]")?;
    let num = |v: &Value| {
        v.as_integer()
            .or_else(|| v.as_float().map(|f| f.round() as i64))
    };
    t.iter()
        .map(|(k, v)| match v.as_array().map(|a| a.as_slice()) {
            Some([x, y]) => match (num(x), num(y)) {
                (Some(x), Some(y)) => Ok((k.clone(), (x, y))),
                _ => Err(format!("layout of `{k}`: [x, y] must be numbers")),
            },
            _ => Err(format!("layout of `{k}` must be [x, y]")),
        })
        .collect()
}

/// Expected file names are literal basenames, resolved within the input directory.
pub fn validate_expected_file_name(name: &str) -> Result<(), String> {
    if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\\', '*', '?', '\0'])
    {
        return Err("expected file name must be a literal basename".into());
    }
    Ok(())
}

/// Parse a SHA-256 digest without including its value in diagnostics.
pub fn parse_sha256(value: &str) -> Result<[u8; 32], String> {
    if value.len() != 64 || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("expected SHA-256 digest must be 64 hexadecimal characters".into());
    }
    let mut bytes = [0u8; 32];
    for (i, pair) in value.as_bytes().as_chunks::<2>().0.iter().enumerate() {
        let digit = |b: u8| (b as char).to_digit(16).unwrap_or_default() as u8;
        bytes[i] = digit(pair[0]) * 16 + digit(pair[1]);
    }
    Ok(bytes)
}

/// CSV quote byte; zero disables quoting. Input is decoded as UTF-8 first.
pub fn csv_enclosure(value: Option<&str>) -> Result<u8, String> {
    match value {
        None => Ok(b'"'),
        Some("") => Ok(0),
        Some(s) if s.len() == 1 && s.is_ascii() && s.as_bytes()[0] != 0 => Ok(s.as_bytes()[0]),
        Some(_) => Err("`enclosure` must be empty or one non-NUL ASCII character".into()),
    }
}

/// Checks a `memory` setting (`512MB`); `${...}` is checked when it runs.
const RULE_KEYS: &[&str] = &[
    "column",
    "required",
    "only-null",
    "type",
    "min",
    "max",
    "min-length",
    "max-length",
    "pattern",
    "not-starts-with",
    "not-ends-with",
    "allowed",
    "message",
];

fn rule(v: &Value, what: &str) -> Result<crate::validate::Rule, String> {
    let Value::Table(t) = v else {
        return Err(format!(
            "{what} must be a table, for example {{ column = \"金額\", min = \"0\" }}"
        ));
    };
    for k in t.keys() {
        if !RULE_KEYS.contains(&k.replace('_', "-").as_str()) {
            return Err(format!("{what}: {}", unknown_key(k, RULE_KEYS, "a rule")));
        }
    }
    let get = |k: &str| t.get(k).or_else(|| t.get(&k.replace('-', "_")));
    let s = |k: &str| -> Result<Option<String>, String> {
        get(k)
            .map(|v| text(v, k))
            .transpose()
            .map_err(|e| format!("{what}: {e}"))
    };
    let n = |k: &str| -> Result<Option<usize>, String> {
        match get(k) {
            None => Ok(None),
            Some(Value::Integer(i)) if *i >= 0 => Ok(Some(*i as usize)),
            Some(_) => Err(format!(
                "{what}: `{k}` is a number of characters, for example {k} = 10"
            )),
        }
    };
    let column = s("column")?.ok_or_else(|| format!("{what} needs a `column`"))?;
    let ty = match s("type")? {
        Some(x) if !x.contains("${") => Some(parse_type(&x).map_err(|e| format!("{what}: {e}"))?),
        _ => None,
    };
    let required = match get("required") {
        None => false,
        Some(Value::Boolean(b)) => *b,
        Some(_) => return Err(format!("{what}: `required` is true or false")),
    };
    let only_null = match get("only-null") {
        None => false,
        Some(Value::Boolean(b)) => *b,
        Some(_) => return Err(format!("{what}: `only-null` is true or false")),
    };
    if let Some(p) = s("pattern")?
        && !p.contains("${")
    {
        regex::Regex::new(&p).map_err(|e| format!("{what}: pattern `{p}`: {e}"))?;
    }
    let r = crate::validate::Rule {
        column,
        required,
        only_null,
        ty,
        min: s("min")?,
        max: s("max")?,
        min_length: n("min-length")?,
        max_length: n("max-length")?,
        pattern: s("pattern")?,
        not_starts_with: s("not-starts-with")?.filter(|x| !x.is_empty()),
        not_ends_with: s("not-ends-with")?.filter(|x| !x.is_empty()),
        allowed: match get("allowed") {
            Some(v) => list(v, "allowed").map_err(|e| format!("{what}: {e}"))?,
            None => Vec::new(),
        },
        message: s("message")?,
    };
    if r == (crate::validate::Rule {
        column: r.column.clone(),
        message: r.message.clone(),
        ..Default::default()
    }) {
        return Err(format!(
            "{what}: no rule for `{}` (required, only-null, type, min, max, min-length, max-length, pattern, not-starts-with, not-ends-with, allowed)",
            r.column
        ));
    }
    Ok(r)
}

fn memory(m: Option<String>) -> Result<Option<String>, String> {
    if let Some(v) = &m
        && !v.contains("${")
    {
        crate::spill::parse_memory(v)?;
    }
    Ok(m)
}

/// The settings a step type takes, besides `name`, `type`, `note` and
/// `send`; `None` for an unknown type.
pub fn step_keys(ty: &str) -> Option<&'static [&'static str]> {
    Some(match ty {
        "csv-input" => &[
            "file",
            "encoding",
            "delimiter",
            "enclosure",
            "null-values",
            "missing-columns",
            "min-file-rows",
            "blank-row-columns",
            "file-row-number",
            "quoted-empty",
            "expected-files",
            "expected-sha256",
            "expected-bytes",
            "min-modified-unix",
            "header",
            "skip-leading",
            "skip-trailing",
            "headers",
        ],
        "excel-input" => &[
            "file",
            "sheet",
            "header-row",
            "range",
            "headers",
            "xlsx-reader",
        ],
        "csv-output" => &[
            "file",
            "encoding",
            "delimiter",
            "quote-all",
            "header",
            "footer",
            "line-ending",
            "ending-line",
            "enclosure",
            "trim-columns",
            "null-tokens",
            "hop-compat",
            "hop-enclosure-fix-disabled",
            "validate-csv",
            "null-token",
            "min-rows",
        ],
        "excel-output" => &["file"],
        "json-input" => &[
            "file",
            "format",
            "path",
            "columns",
            "explode",
            "explode-index",
            "explode-empty",
            "headers",
        ],
        "json-output" => &["file", "format"],
        "json-group-output" => &["file", "config", "key-elements", "newline", "create-empty"],
        "xml-output" => &["file", "template", "compact", "empty-elements"],
        "xml-input" => &["file", "loop", "fields", "headers"],
        "parquet-input" => &["file", "columns", "headers"],
        "parquet-output" => &["file", "compression"],
        "rest-input" => &[
            "url",
            "method",
            "headers",
            "body",
            "path",
            "columns",
            "explode",
            "explode-index",
            "explode-empty",
            "next",
            "cursor-param",
            "page-param",
            "page-start",
            "max-pages",
        ],
        "db-input" => &[
            "url",
            "query",
            "table",
            "incremental",
            "incremental-key",
            "lookback",
            "incremental-nulls",
        ],
        "db-output" => &[
            "url",
            "table",
            "truncate",
            "min-rows",
            "work-table",
            "mode",
            "keys",
            "update",
            "stage",
            "stage-url",
        ],
        "db-sync" => &[
            "url",
            "table",
            "keys",
            "update",
            "flag",
            "insert-when",
            "update-when",
            "delete-when",
        ],
        "select" => &["columns", "keep-unspecified"],
        "remove" | "rename" | "constant" | "cast" => &["columns"],
        "copy-field" => &["from", "to"],
        "set-constant" => &["column", "value", "resolve"],
        "csv-fields" => &["columns", "header"],
        "hop-field-split" => &["column", "separator", "enclosure", "escape", "into", "keep"],
        "filter" => &["condition"],
        "hop-row-status" => &["cases", "otherwise", "string-fields"],
        "hop-year-guard" => &["field", "year", "footer-values"],
        "calc" => &["columns"],
        "map" => &["column", "to", "values", "default"],
        "if-null" => &["columns", "all"],
        "sort" => &["columns", "memory"],
        "group-by" => &["group", "aggregates", "memory", "ignore-field"],
        "group-by-all" => &[
            "group",
            "aggregates",
            "memory",
            "line-number",
            "ignore-field",
        ],
        "unique" => &["columns"],
        "unique-consecutive" => &["columns", "count", "ignore-case"],
        "join" => &["left", "right", "keys", "right-keys", "how", "memory"],
        "lookup" => &["from", "keys", "values", "defaults", "keep", "memory"],
        "switch" => &["column", "cases", "default", "contains"],
        "append" => &["head", "tail", "memory"],
        "validate" => &["rules", "all"],
        "sequence" => &["column", "start", "increment", "max", "reset"],
        "mask" => &["columns"],
        "split" => &["column", "separator", "pattern", "into", "keep", "append"],
        "flatten" => &["column", "into"],
        "split-rows" => &[
            "column",
            "separator",
            "pattern",
            "to",
            "number",
            "enclosure",
        ],
        "detect-last-row" => &["column"],
        "clone-rows" => &["count", "count-column", "flag", "number"],
        "file-exists" => &["column", "result", "file-type"],
        "json-explode" => &["column", "path", "fields", "number", "keep-empty", "keep"],
        "yaml-fields" => &["column", "fields"],
        "json-group" => &["config"],
        "pivot" | "hop-pivot" => &["key", "value", "aggregate", "columns", "group", "memory"],
        "unpivot" => &["key", "value", "columns"],
        "window" => &["group", "columns"],
        "repeat" => &["group", "columns"],
        "if-null-type" => &["values"],
        "db-query" => &[
            "single-statement",
            "literal-sql",
            "copy-expected-rows",
            "url",
            "query",
            "query-column",
            "params",
            "outer",
            "execute",
            "keep-input",
            "inserted",
            "updated",
            "deleted",
            "read",
        ],
        "kafka-input" => &["servers", "topic", "from", "idle-ms", "max-ms", "max-rows"],
        "kafka-output" => &["servers", "topic", "topic-column", "key", "message"],
        "diff" => &[
            "reference",
            "compare",
            "keys",
            "values",
            "flag",
            "changes",
            "keep",
            "align",
            "memory",
        ],
        "dimension" => &[
            "url",
            "table",
            "keys",
            "fields",
            "update",
            "update-all",
            "key",
            "output",
            "version",
            "valid-from",
            "valid-to",
            "date",
            "start",
            "end",
        ],
        "db-lookup" => &[
            "url", "table", "query", "keys", "values", "defaults", "memory",
        ],
        "delay" => &["millis"],
        "delay-fields" => &["amount", "scale", "timeout-field", "scale-field"],
        "pass" | "detect-empty" | "to-result" => &[],
        "from-result" => &["columns"],
        "data-grid" => &["columns", "rows", "repeat"],
        "abort" => &["threshold", "message"],
        "log" => &["columns", "limit", "message"],
        "set-variables" => &["columns", "defaults"],
        "http" => &[
            "url",
            "url-column",
            "method",
            "method-column",
            "headers",
            "header-columns",
            "params",
            "body-column",
            "content-type",
            "result",
            "status",
            "time",
            "response-headers",
            "connect-timeout-ms",
            "read-timeout-ms",
            "no-retry",
            "hide-endpoint",
            "fail-on-error",
            "require-body",
        ],
        "properties-input" => &["file", "required"],
        "file-list" => &[
            "folder",
            "pattern",
            "subfolders",
            "types",
            "fail-if-none",
            "content",
            "regex",
            "exclude-regex",
        ],
        "run-each" => &[
            "file",
            "file-column",
            "params",
            "values",
            "result",
            "errors",
            "message",
            "group",
            "group-size",
            "results",
        ],
        _ => return None,
    })
}

fn parse_step(t: &Table, n: usize) -> Result<StepDef, String> {
    let name = match t.get("name") {
        Some(v) => text(v, "name")?,
        None => return Err(format!("step {n} needs a `name`")),
    };
    let what = format!("step {n} (`{name}`)");
    let ty = match t.get("type") {
        Some(v) => text(v, "type")?.replace('_', "-").to_ascii_lowercase(),
        None => {
            return Err(format!("{what} needs a `type` ({})", STEP_TYPES.join(", ")));
        }
    };
    let Some(allowed) = step_keys(&ty) else {
        let hint = closest(&ty, STEP_TYPES.iter().copied())
            .map(|c| format!("did you mean `{c}`? "))
            .unwrap_or_default();
        return Err(format!(
            "{what}: unknown type `{ty}` ({hint}types: {})",
            STEP_TYPES.join(", ")
        ));
    };
    for k in t.keys() {
        let k2 = k.replace('_', "-");
        if !["name", "type", "note", "send"].contains(&k.as_str())
            && !allowed.contains(&k2.as_str())
        {
            return Err(format!(
                "{what}: {}",
                unknown_key(k, allowed, &format!("a {ty} step"))
            ));
        }
    }
    let get = |k: &str| t.get(k).or_else(|| t.get(&k.replace('-', "_")));
    let req = |k: &str| -> Result<&Value, String> {
        get(k).ok_or_else(|| format!("{what}: a {ty} step needs `{k}`"))
    };
    let opt = |k: &str| -> Result<Option<String>, String> {
        get(k)
            .map(|v| text(v, k))
            .transpose()
            .map_err(|e| format!("{what}: {e}"))
    };
    let file = || -> Result<String, String> {
        text(req("file")?, "file").map_err(|e| format!("{what}: {e}"))
    };
    // Request headers for a file at an https:// URL.
    let file_headers = || -> Result<Vec<(String, String)>, String> {
        match get("headers") {
            None => Ok(Vec::new()),
            Some(v) => pairs(v, "headers").map_err(|e| {
                format!("{what}: {e}; for example headers = {{ Authorization = \"Bearer ${{API_TOKEN}}\" }}")
            }),
        }
    };
    let columns_list = || -> Result<Vec<String>, String> {
        let v = list(req("columns")?, "columns").map_err(|e| format!("{what}: {e}"))?;
        if v.is_empty() {
            return Err(format!("{what}: `columns` is empty"));
        }
        Ok(v)
    };
    let explode = || -> Result<crate::json::Explode, String> {
        let names = |k: &str| -> Result<Vec<String>, String> {
            match get(k) {
                None => Ok(Vec::new()),
                Some(v) => list(v, k).map_err(|e| format!("{what}: {e}")),
            }
        };
        let paths = names("explode")?;
        let index = names("explode-index")?;
        let keep_empty = match opt("explode-empty")?.as_deref().map(str::trim) {
            None | Some("keep") => true,
            Some("drop") => false,
            Some(other) => {
                return Err(format!(
                    "{what}: explode-empty = \"{other}\" is not known; write \"keep\" (a record with an empty array stays as one row) or \"drop\""
                ));
            }
        };
        if paths.is_empty() && (!index.is_empty() || get("explode-empty").is_some()) {
            return Err(format!(
                "{what}: `explode-index` and `explode-empty` go with `explode`, the array to make into rows, for example explode = \"lines\""
            ));
        }
        let e = crate::json::Explode {
            paths,
            index,
            keep_empty,
        };
        e.check().map_err(|m| format!("{what}: {m}"))?;
        Ok(e)
    };
    let columns_pairs = || -> Result<Vec<(String, String)>, String> {
        let v = pairs(req("columns")?, "columns").map_err(|e| format!("{what}: {e}"))?;
        if v.is_empty() {
            return Err(format!("{what}: `columns` is empty"));
        }
        Ok(v)
    };
    let kind = match ty.as_str() {
        "csv-input" => {
            let enclosure = opt("enclosure")?;
            if !enclosure.as_deref().is_some_and(|s| s.contains("${")) {
                csv_enclosure(enclosure.as_deref()).map_err(|e| format!("{what}: {e}"))?;
            }
            let skip_records = |key: &str| -> Result<usize, String> {
                match get(key) {
                    None => Ok(0),
                    Some(Value::Integer(n)) => usize::try_from(*n)
                        .map_err(|_| format!("{what}: `{key}` must be a nonnegative integer")),
                    Some(_) => Err(format!("{what}: `{key}` must be a nonnegative integer")),
                }
            };
            let missing_columns = get("missing-columns").map(|v| list(v, "missing-columns")).transpose()?;
            if let Some(columns) = &missing_columns {
                let unique: std::collections::BTreeSet<_> = columns.iter().collect();
                if columns.is_empty() || columns.iter().any(String::is_empty) || unique.len() != columns.len() {
                    return Err(format!("{what}: `missing-columns` must contain distinct nonempty names"));
                }
            }
            StepKind::CsvInput {
                window: RecordWindow {
                    skip_leading: skip_records("skip-leading")?,
                    skip_trailing: skip_records("skip-trailing")?,
                },
                file: file()?,
                encoding: opt("encoding")?,
                delimiter: opt("delimiter")?,
                enclosure,
                null_values: get("null-values").map(|v| list(v, "null-values")).transpose()?,
                missing_columns,
                blank_row_columns: match get("blank-row-columns") {
                    None => None,
                    Some(Value::Integer(n)) if *n > 0 => Some(*n as u64),
                    _ => return Err(format!("{what}: `blank-row-columns` must be a positive integer")),
                },
                file_row_number: opt("file-row-number")?,
                quoted_empty: opt("quoted-empty")?,
                min_modified_unix: opt("min-modified-unix")?,
                expected_sha256: get("expected-sha256").map(|v| {
                    let table = v.as_table().ok_or("`expected-sha256` must be a table")?;
                    table.iter().map(|(name, value)| {
                        validate_expected_file_name(name)?;
                        let digest = value.as_str().ok_or("expected-sha256 values must be strings")?;
                        if !digest.contains("${") { parse_sha256(digest)?; }
                        Ok((name.clone(), digest.to_string()))
                    }).collect::<Result<Vec<_>, String>>()
                }).transpose()?,
                expected_bytes: get("expected-bytes").map(|v| {
                    let table = v.as_table().ok_or("`expected-bytes` must be a table")?;
                    table.iter().map(|(name, value)| {
                        validate_expected_file_name(name)?;
                        let n = value.as_integer().filter(|n| *n >= 0).ok_or("expected-bytes values must be nonnegative integers")?;
                        Ok((name.clone(), n as u64))
                    }).collect::<Result<Vec<_>, String>>()
                }).transpose()?,
                expected_files: get("expected-files").map(|v| {
                    let table = v.as_table().ok_or("`expected-files` must be a table of file names and positive row counts")?;
                    if table.is_empty() { return Err("`expected-files` must not be empty".to_string()); }
                    table.iter().map(|(name, value)| {
                        validate_expected_file_name(name)?;
                        match value.as_integer() {
                            Some(n) if n > 0 => Ok((name.clone(), n as u64)),
                            _ => Err(format!("`expected-files` count for {name:?} must be a positive integer")),
                        }
                    }).collect::<Result<Vec<_>, String>>()
                }).transpose()?,
                min_file_rows: match get("min-file-rows") {
                    None => 0,
                    Some(Value::Integer(n)) if *n >= 0 => *n as u64,
                    _ => return Err(format!("{what}: `min-file-rows` must be a nonnegative integer")),
                },
                header: match get("header") {
                    None => None,
                    Some(Value::Boolean(b)) => Some(*b),
                    Some(_) => return Err(format!("{what}: `header` must be true or false")),
                },
                headers: file_headers()?,
            }
        }
        "excel-input" => StepKind::ExcelInput {
            file: file()?,
            xlsx_calamine: match opt("xlsx-reader")?.as_deref() {
                None | Some("auto") => false,
                Some("calamine") => true,
                Some(_) => return Err(format!("{what}: xlsx-reader must be auto or calamine")),
            },
            sheet: opt("sheet")?,
            header_row: match get("header-row") {
                None => None,
                Some(Value::Integer(i)) if *i >= 0 => Some(*i as u32),
                Some(_) => {
                    return Err(format!(
                        "{what}: `header-row` must be a row number (0: no header)"
                    ));
                }
            },
            range: opt("range")?,
            headers: file_headers()?,
        },
        "csv-output" => StepKind::CsvOutput {
            file: file()?,
            header: match get("header") { None => true, Some(Value::Boolean(b)) => *b, Some(_) => return Err(format!("{what}: `header` must be true or false")) },
            footer: match get("footer") { None => false, Some(Value::Boolean(b)) => *b, Some(_) => return Err(format!("{what}: `footer` must be true or false")) },
            line_ending: opt("line-ending")?.map(|v| { if matches!(v.as_str(), "lf" | "crlf" | "cr" | "none" | "native") { Ok(v) } else { Err(format!("{what}: `line-ending` must be lf, crlf, cr, none or native")) } }).transpose()?,
            ending_line: opt("ending-line")?,
            enclosure: { let value = opt("enclosure")?; if !value.as_deref().is_some_and(|s| s.contains("${")) { let quote = csv_enclosure(value.as_deref()).map_err(|e| format!("{what}: {e}"))?; if quote == b'\r' || quote == b'\n' { return Err(format!("{what}: enclosure cannot be a newline")); } } value },
            trim_columns: match get("trim-columns") {
                None => Vec::new(),
                Some(value) => {
                    let entries = pairs(value, "trim-columns").map_err(|e| format!("{what}: {e}"))?;
                    if entries.iter().any(|(column, mode)| column.is_empty() || !matches!(mode.as_str(), "left" | "right" | "both")) {
                        return Err(format!("{what}: trim-columns needs named columns with left, right or both"));
                    }
                    entries
                }
            },
            null_tokens: match get("null-tokens") {
                None => Vec::new(),
                Some(value) => {
                    if get("null-token").is_some() { return Err(format!("{what}: use null-token or null-tokens, not both")); }
                    let entries = pairs(value, "null-tokens").map_err(|e| format!("{what}: {e}"))?;
                    if entries.iter().any(|(column, token)| column.is_empty() || token.is_empty()) { return Err(format!("{what}: null-tokens needs named columns and nonempty tokens")); }
                    entries
                }
            },
            hop_compat: match get("hop-compat") { None => false, Some(Value::Boolean(b)) => *b, Some(_) => return Err(format!("{what}: `hop-compat` must be true or false")) },
            hop_enclosure_fix_disabled: match get("hop-enclosure-fix-disabled") { None => false, Some(Value::Boolean(b)) => *b, Some(_) => return Err(format!("{what}: `hop-enclosure-fix-disabled` must be true or false")) },
            validate_csv: match get("validate-csv") { None => false, Some(Value::Boolean(b)) => *b, Some(_) => return Err(format!("{what}: `validate-csv` must be true or false")) },
            min_rows: match get("min-rows") {
                None => 0,
                Some(v) => v.as_integer().and_then(|n| u64::try_from(n).ok())
                    .ok_or_else(|| format!("{what}: `min-rows` must be a non-negative integer"))?,
            },
            quote_all: match get("quote-all") {
                None => false,
                Some(Value::Boolean(b)) => *b,
                Some(_) => return Err(format!("{what}: `quote-all` must be true or false")),
            },
            null_token: opt("null-token")?
                .map(|v| {
                    if v.is_empty() || v.trim() != v {
                        Err(format!("{what}: `null-token` must be nonempty and have no surrounding whitespace"))
                    } else {
                        Ok(v)
                    }
                }).transpose()?,
            encoding: opt("encoding")?,
            delimiter: opt("delimiter")?,
        },
        "excel-output" => StepKind::ExcelOutput { file: file()? },
        "json-input" => {
            let format = opt("format")?;
            crate::json::JsonFormat::parse(format.as_deref())
                .map_err(|e| format!("{what}: {e}"))?;
            StepKind::JsonInput {
                file: file()?,
                format,
                path: opt("path")?,
                columns: match get("columns") {
                    None => Vec::new(),
                    Some(v) => list(v, "columns").map_err(|e| format!("{what}: {e}"))?,
                },
                explode: explode()?,
                headers: file_headers()?,
            }
        }
        "json-output" => {
            let format = opt("format")?;
            if matches!(
                crate::json::JsonFormat::parse(format.as_deref())
                    .map_err(|e| format!("{what}: {e}"))?,
                Some(crate::json::JsonFormat::Yaml | crate::json::JsonFormat::HopYaml)
            ) {
                return Err(format!(
                    "{what}: json-output writes JSON; format is \"lines\" or \"array\""
                ));
            }
            StepKind::JsonOutput {
                file: file()?,
                format,
            }
        }
        "json-group-output" => {
            let config: crate::json_group::JsonGroupConfig = req("config")?
                .clone()
                .try_into()
                .map_err(|e| format!("{what}: invalid JSON group config: {e}"))?;
            let key_elements = match get("key-elements") {
                Some(v) => list(v, "key-elements").map_err(|e| format!("{what}: {e}"))?,
                None => config.keys.clone(),
            };
            let newline = match get("newline") {
                None => false,
                Some(Value::Boolean(v)) => *v,
                _ => return Err(format!("{what}: newline must be true or false")),
            };
            let create_empty = match get("create-empty") {
                None => false,
                Some(Value::Boolean(v)) => *v,
                _ => return Err(format!("{what}: create-empty must be true or false")),
            };
            if key_elements.len() != config.keys.len() {
                return Err(format!("{what}: key-elements must match the group keys"));
            }
            StepKind::JsonGroupFile {
                file: file()?,
                config: Box::new(config),
                key_elements,
                newline,
                create_empty,
            }
        }
        "xml-output" => {
            let flag = |k: &str, default: bool| -> Result<bool, String> {
                match get(k) {
                    None => Ok(default),
                    Some(Value::Boolean(b)) => Ok(*b),
                    Some(_) => Err(format!("{what}: `{k}` must be true or false")),
                }
            };
            let Some(template) = opt("template")? else {
                return Err(format!(
                    "{what}: `template` is missing: the XML to write, with {{column}} for values and hoppin:each=\"row\" on the element made for each row, for example template = '<orders><order hoppin:each=\"row\" id=\"{{id}}\"/></orders>'"
                ));
            };
            crate::xml_out::Template::parse(&template)
                .map_err(|e| format!("{what}: `template`: {e}"))?;
            StepKind::XmlOutput {
                file: file()?,
                template,
                compact: flag("compact", false)?,
                empty_elements: flag("empty-elements", true)?,
            }
        }
        "xml-input" => {
            let Some(lp) = opt("loop")? else {
                return Err(format!(
                    "{what}: `loop` is missing: the path of the element that makes one row, for example loop = \"/orders/order\""
                ));
            };
            let fields = match get("fields") {
                None => Vec::new(),
                Some(v) => pairs(v, "fields").map_err(|e| format!("{what}: {e}"))?,
            };
            crate::xml::check(&lp, &fields).map_err(|e| format!("{what}: {e}"))?;
            StepKind::XmlInput {
                file: file()?,
                r#loop: lp,
                fields,
                headers: file_headers()?,
            }
        }
        "parquet-input" => StepKind::ParquetInput {
            file: file()?,
            columns: match get("columns") {
                None => Vec::new(),
                Some(v) => list(v, "columns").map_err(|e| format!("{what}: {e}"))?,
            },
            headers: file_headers()?,
        },
        "parquet-output" => {
            let compression = opt("compression")?;
            crate::parquet::ParquetCompression::parse(compression.as_deref())
                .map_err(|e| format!("{what}: {e}"))?;
            StepKind::ParquetOutput {
                file: file()?,
                compression,
            }
        }
        "rest-input" => {
            let int = |k: &str| -> Result<Option<i64>, String> {
                match get(k) {
                    None => Ok(None),
                    Some(Value::Integer(i)) => Ok(Some(*i)),
                    Some(_) => Err(format!(
                        "{what}: `{k}` must be a whole number, for example {k} = 1"
                    )),
                }
            };
            let kind = StepKind::RestInput {
                url: text(req("url")?, "url").map_err(|e| format!("{what}: {e}"))?,
                method: opt("method")?,
                headers: match get("headers") {
                    None => Vec::new(),
                    Some(v) => pairs(v, "headers").map_err(|e| {
                        format!("{what}: {e}; for example headers = {{ Authorization = \"Bearer ${{API_TOKEN}}\" }}")
                    })?,
                },
                body: opt("body")?,
                path: opt("path")?,
                columns: match get("columns") {
                    None => Vec::new(),
                    Some(v) => list(v, "columns").map_err(|e| format!("{what}: {e}"))?,
                },
                explode: explode()?,
                next: opt("next")?,
                cursor_param: opt("cursor-param")?,
                page_param: opt("page-param")?,
                page_start: int("page-start")?,
                max_pages: match int("max-pages")? {
                    None => None,
                    Some(n) if n >= 1 => Some(n as u64),
                    Some(_) => return Err(format!("{what}: `max-pages` must be 1 or more")),
                },
            };
            if let Some(o) = kind.rest_options() {
                // `${...}` is filled in at run time; check the rest now.
                let o = crate::rest::RestOptions {
                    url: if o.url.contains("${") {
                        "https://x".into()
                    } else {
                        o.url
                    },
                    ..o
                };
                crate::rest::check(&o).map_err(|e| format!("{what}: {e}"))?;
            }
            kind
        }
        "db-input" => {
            let url = text(req("url")?, "url").map_err(|e| format!("{what}: {e}"))?;
            let query = opt("query")?;
            let table = opt("table")?;
            if query.is_some() == table.is_some() {
                return Err(format!(
                    "{what}: a db-input step needs either `query` (query = \"SELECT ...\") or `table` (table = \"sales\"), not both"
                ));
            }
            let incremental = opt("incremental")?;
            let incremental_key = match get("incremental-key") {
                Some(v) => list(v, "incremental-key").map_err(|e| format!("{what}: {e}"))?,
                None => Vec::new(),
            };
            let lookback = opt("lookback")?;
            let nulls_every_run = match opt("incremental-nulls")?.as_deref() {
                None | Some("first-run") => false,
                Some("every-run") => true,
                Some(other) => {
                    return Err(format!(
                        "{what}: incremental-nulls = \"{other}\" is not known; use \"first-run\" \
                         (rows with no value are read by the first run only, the default) or \
                         \"every-run\" (read again on every run; use an upsert output)"
                    ));
                }
            };
            if incremental.is_none()
                && (!incremental_key.is_empty() || lookback.is_some() || nulls_every_run)
            {
                return Err(format!(
                    "{what}: `incremental-key`, `lookback` and `incremental-nulls` go with \
                     `incremental` (incremental = \"updated_at\")"
                ));
            }
            if let Some(lb) = &lookback
                && !lb.contains("${")
            {
                crate::checkpoint::Lookback::parse(lb).map_err(|e| format!("{what}: {e}"))?;
            }
            StepKind::DbInput {
                url,
                query,
                table,
                incremental,
                incremental_key,
                lookback,
                nulls_every_run,
            }
        }
        "db-output" => {
            let truncate = match get("truncate") {
                None => false,
                Some(Value::Boolean(b)) => *b,
                Some(_) => return Err(format!("{what}: `truncate` must be true or false")),
            };
            let min_rows = match get("min-rows") {
                None => 0,
                Some(v) => v.as_integer().and_then(|n| u64::try_from(n).ok())
                    .ok_or_else(|| format!("{what}: `min-rows` must be a non-negative integer"))?,
            };
            if min_rows > 0 && !truncate {
                return Err(format!("{what}: `min-rows` requires `truncate = true`"));
            }
            let mode = match opt("mode")?.as_deref() {
                None | Some("insert") => None,
                Some("upsert") => Some(MergeMode::Upsert),
                Some("update") => Some(MergeMode::Update),
                Some("delete") => Some(MergeMode::Delete),
                Some("insert-new") => Some(MergeMode::InsertNew),
                Some(other) => {
                    const MODES: [&str; 5] = ["insert", "insert-new", "upsert", "update", "delete"];
                    let hint = closest(other, MODES.iter().copied())
                        .map(|c| format!("did you mean `{c}`? "))
                        .unwrap_or_default();
                    return Err(format!(
                        "{what}: unknown mode `{other}` ({hint}modes: {})",
                        MODES.join(", ")
                    ));
                }
            };
            let names = |k: &str| -> Result<Vec<String>, String> {
                match get(k) {
                    Some(v) => list(v, k).map_err(|e| format!("{what}: {e}")),
                    None => Ok(Vec::new()),
                }
            };
            let (keys, update) = (names("keys")?, names("update")?);
            // No `keys`: the table's primary key, looked up when the step runs.
            match mode {
                Some(m) if truncate => {
                    return Err(format!(
                        "{what}: `truncate` deletes every row first, so mode = \"{}\" has nothing \
                         to match; remove one of them",
                        m.name()
                    ));
                }
                Some(m @ (MergeMode::Delete | MergeMode::InsertNew)) if !update.is_empty() => {
                    return Err(format!(
                        "{what}: mode = \"{}\" does not use `update`",
                        m.name()
                    ));
                }
                None if !keys.is_empty() || !update.is_empty() => {
                    return Err(format!(
                        "{what}: `keys` and `update` are for mode = \"upsert\", \"update\", \"delete\" or \"insert-new\""
                    ));
                }
                _ => {}
            }
            let stage = opt("stage")?;
            let stage_url = opt("stage-url")?;
            if stage.is_some() != stage_url.is_some() {
                return Err(format!(
                    "{what}: `stage` and `stage-url` must be specified together"
                ));
            }
            StepKind::DbOutput {
                url: text(req("url")?, "url").map_err(|e| format!("{what}: {e}"))?,
                table: text(req("table")?, "table").map_err(|e| format!("{what}: {e}"))?,
                truncate,
                min_rows,
                work_table: opt("work-table")?,
                mode,
                keys,
                update,
                stage,
                stage_url,
            }
        }
        "db-sync" => {
            let names = |k: &str| -> Result<Vec<String>, String> {
                match get(k) {
                    Some(v) => list(v, k).map_err(|e| format!("{what}: {e}")),
                    None => Ok(Vec::new()),
                }
            };
            let kind = StepKind::DbSync {
                url: text(req("url")?, "url").map_err(|e| format!("{what}: {e}"))?,
                table: text(req("table")?, "table").map_err(|e| format!("{what}: {e}"))?,
                keys: names("keys")?,
                update: names("update")?,
                flag: opt("flag")?.unwrap_or_else(|| "flag".into()),
                insert_when: opt("insert-when")?.unwrap_or_else(|| "new".into()),
                update_when: opt("update-when")?.unwrap_or_else(|| "changed".into()),
                delete_when: opt("delete-when")?.unwrap_or_else(|| "deleted".into()),
            };
            if let StepKind::DbSync {
                insert_when,
                update_when,
                delete_when,
                ..
            } = &kind
                && (insert_when == update_when
                    || insert_when == delete_when
                    || update_when == delete_when)
            {
                return Err(format!(
                    "{what}: `insert-when`, `update-when` and `delete-when` must be different values"
                ));
            }
            kind
        }
        "select" => StepKind::Select {
            keep_unspecified: match get("keep-unspecified") {
                None => false,
                Some(Value::Boolean(b)) => *b,
                Some(_) => return Err(format!("{what}: `keep-unspecified` must be true or false")),
            },
            columns: columns_list()?,
        },
        "remove" => StepKind::Remove {
            columns: columns_list()?,
        },
        "copy-field" => StepKind::CopyField {
            from: text(req("from")?, "from").map_err(|e| format!("{what}: {e}"))?,
            to: text(req("to")?, "to").map_err(|e| format!("{what}: {e}"))?,
        },
        "set-constant" => StepKind::SetConstant {
            column: text(req("column")?, "column").map_err(|e| format!("{what}: {e}"))?,
            value: opt("value")?,
            resolve: match get("resolve") {
                None => false,
                Some(Value::Boolean(b)) => *b,
                Some(_) => return Err(format!("{what}: `resolve` must be true or false")),
            },
        },
        "rename" => StepKind::Rename {
            columns: columns_pairs()?,
        },
        "constant" => StepKind::Constant {
            columns: columns_pairs()?,
        },
        "cast" => StepKind::Cast {
            columns: columns_pairs()?
                .into_iter()
                .map(|(c, ty)| {
                    parse_type(&ty)
                        .map(|t| (c.clone(), t))
                        .map_err(|e| format!("{what}: column `{c}`: {e}"))
                })
                .collect::<Result<_, _>>()?,
        },
        "filter" => {
            let condition =
                text(req("condition")?, "condition").map_err(|e| format!("{what}: {e}"))?;
            crate::expr::parse(&condition).map_err(|e| format!("{what}: condition: {e}"))?;
            StepKind::Filter { condition }
        }
        "hop-row-status" => {
            let allowed = |value: &str| matches!(value, "continue" | "skip" | "error");
            let otherwise = text(req("otherwise")?, "otherwise")?;
            if !allowed(&otherwise) { return Err(format!("{what}: otherwise must be continue, skip, or error")); }
            let rows = req("cases")?.as_array().ok_or_else(|| format!("{what}: cases must be an array"))?;
            if rows.is_empty() || rows.len() > 64 { return Err(format!("{what}: cases must contain 1 to 64 decisions")); }
            let mut cases = Vec::new();
            for row in rows {
                let table = row.as_table().ok_or_else(|| format!("{what}: each case must be a table"))?;
                if table.keys().any(|k| !matches!(k.as_str(), "condition" | "status")) { return Err(format!("{what}: unknown case field")); }
                let condition = text(table.get("condition").ok_or("case needs condition")?, "condition")?;
                let status = text(table.get("status").ok_or("case needs status")?, "status")?;
                if !allowed(&status) { return Err(format!("{what}: invalid case status")); }
                crate::expr::parse(&condition).map_err(|e| format!("{what}: condition: {e}"))?;
                cases.push((condition, status));
            }
            let string_fields = get("string-fields").map(|v| list(v, "string-fields")).transpose()?.unwrap_or_default();
            let unique: std::collections::BTreeSet<_> = string_fields.iter().collect();
            if unique.len() != string_fields.len() || string_fields.iter().any(String::is_empty) { return Err(format!("{what}: string-fields must have distinct nonempty names")); }
            StepKind::HopRowStatus { cases, otherwise, string_fields }
        }
        "hop-year-guard" => {
            let field = text(req("field")?, "field")?;
            let year = text(req("year")?, "year")?;
            if field.is_empty() { return Err(format!("{what}: field must not be empty")); }
            if !year.contains("${") { crate::hop_year_guard::parse_year(&year)?; }
            let footer_values = get("footer-values").map(|v| list(v, "footer-values")).transpose()?.unwrap_or_default();
            let unique: std::collections::BTreeSet<_> = footer_values.iter().collect();
            if unique.len() != footer_values.len() || footer_values.iter().any(String::is_empty) {
                return Err(format!("{what}: footer-values must be distinct nonempty strings"));
            }
            StepKind::HopYearGuard { field, year, footer_values }
        }
        "calc" => {
            let columns = columns_pairs()?;
            for (c, e) in &columns {
                crate::expr::parse(e).map_err(|err| format!("{what}: column `{c}`: {err}"))?;
            }
            StepKind::Calc { columns }
        }
        "map" => StepKind::Map {
            column: text(req("column")?, "column").map_err(|e| format!("{what}: {e}"))?,
            to: opt("to")?,
            values: {
                let v = pairs(req("values")?, "values").map_err(|e| format!("{what}: {e}"))?;
                if v.is_empty() {
                    return Err(format!("{what}: `values` is empty"));
                }
                v
            },
            default: opt("default")?,
        },
        "if-null" => {
            let columns = match get("columns") {
                Some(v) => pairs(v, "columns").map_err(|e| format!("{what}: {e}"))?,
                None => Vec::new(),
            };
            let all = opt("all")?;
            if columns.is_empty() && all.is_none() {
                return Err(format!(
                    "{what}: an if-null step needs `columns` (columns = {{ \"備考\" = \"なし\" }}) or `all` (all = \"0\")"
                ));
            }
            StepKind::IfNull { columns, all }
        }
        "sort" => StepKind::Sort {
            columns: columns_list()?,
            memory: memory(opt("memory")?)?,
        },
        "group-by" | "group-by-all" => {
            let group = match get("group") {
                Some(v) => list(v, "group").map_err(|e| format!("{what}: {e}"))?,
                None => Vec::new(),
            };
            let aggregates = match get("aggregates") {
                Some(v) => pairs(v, "aggregates").map_err(|e| format!("{what}: {e}"))?,
                None => Vec::new(),
            };
            if group.is_empty() && aggregates.is_empty() {
                return Err(format!(
                    "{what}: a group-by step needs `group` (group = [\"区分\"]) and / or `aggregates` (aggregates = {{ \"合計\" = \"sum(金額)\" }})"
                ));
            }
            for (c, a) in &aggregates {
                crate::blocking::Aggregate::parse(a)
                    .map_err(|e| format!("{what}: aggregates.{c}: {e}"))?;
            }
            let memory = memory(opt("memory")?)?;
            if ty == "group-by-all" {
                StepKind::GroupByAll {
                    group,
                    aggregates,
                    memory,
                    line_number: opt("line-number")?,
                    ignore_field: opt("ignore-field")?,
                }
            } else {
                StepKind::GroupBy {
                    group,
                    aggregates,
                    memory,
                    ignore_field: opt("ignore-field")?,
                }
            }
        }
        "unique" => StepKind::Unique {
            columns: match get("columns") {
                Some(v) => list(v, "columns").map_err(|e| format!("{what}: {e}"))?,
                None => Vec::new(),
            },
        },
        "unique-consecutive" => StepKind::UniqueConsecutive {
            columns: match get("columns") {
                Some(v) => list(v, "columns").map_err(|e| format!("{what}: {e}"))?,
                None => Vec::new(),
            },
            count: opt("count")?,
            ignore_case: match get("ignore-case") {
                Some(v) => list(v, "ignore-case").map_err(|e| format!("{what}: {e}"))?,
                None => Vec::new(),
            },
        },
        "join" => {
            let names = |k: &str| -> Result<Vec<String>, String> {
                let v = list(req(k)?, k).map_err(|e| format!("{what}: {e}"))?;
                if v.is_empty() {
                    return Err(format!("{what}: `{k}` is empty"));
                }
                Ok(v)
            };
            let left = text(req("left")?, "left").map_err(|e| format!("{what}: {e}"))?;
            let right = text(req("right")?, "right").map_err(|e| format!("{what}: {e}"))?;
            if left == right {
                return Err(format!(
                    "{what}: `left` and `right` are both `{left}`; a join needs two different steps"
                ));
            }
            let how = opt("how")?.unwrap_or_else(|| "inner".to_string());
            let cross = how.trim().eq_ignore_ascii_case("cross");
            let keys = if cross {
                if get("keys").is_some() || get("right-keys").is_some() {
                    return Err(format!(
                        "{what}: a cross join pairs every row with every row, so it takes no `keys`"
                    ));
                }
                Vec::new()
            } else {
                names("keys")?
            };
            let right_keys = match get("right-keys") {
                Some(_) => names("right-keys")?,
                None => Vec::new(),
            };
            if !right_keys.is_empty() && right_keys.len() != keys.len() {
                return Err(format!(
                    "{what}: {} `keys` but {} `right-keys`; give one right key for each key",
                    keys.len(),
                    right_keys.len()
                ));
            }
            if !how.contains("${") {
                crate::join::JoinType::parse(&how).map_err(|e| format!("{what}: how: {e}"))?;
            }
            StepKind::Join {
                left,
                right,
                keys,
                right_keys,
                how,
                memory: memory(opt("memory")?)?,
            }
        }
        "lookup" | "db-lookup" => {
            let from = if ty == "lookup" {
                text(req("from")?, "from").map_err(|e| format!("{what}: {e}"))?
            } else {
                String::new()
            };
            let keys = list_or_pairs(req("keys")?, "keys").map_err(|e| format!("{what}: {e}"))?;
            let values =
                list_or_pairs(req("values")?, "values").map_err(|e| format!("{what}: {e}"))?;
            if keys.is_empty() || values.is_empty() {
                return Err(format!(
                    "{what}: a lookup step needs `keys` (keys = {{ \"商品コード\" = \"コード\" }}) and `values` (values = [\"商品名\"])"
                ));
            }
            let defaults = match get("defaults") {
                Some(v) => pairs(v, "defaults").map_err(|e| format!("{what}: {e}"))?,
                None => Vec::new(),
            };
            if ty == "lookup" {
                let first = match opt("keep")?.as_deref() {
                    None | Some("last") => false,
                    Some("first") => true,
                    Some(other) => {
                        return Err(format!(
                            "{what}: keep = \"{other}\": write \"first\" or \"last\" (which row a key found more than once takes)"
                        ));
                    }
                };
                StepKind::Lookup {
                    from,
                    keys,
                    values,
                    defaults,
                    first,
                    memory: memory(opt("memory")?)?,
                }
            } else {
                let url = text(req("url")?, "url").map_err(|e| format!("{what}: {e}"))?;
                let (query, table) = (opt("query")?, opt("table")?);
                if query.is_some() == table.is_some() {
                    return Err(format!(
                        "{what}: a db-lookup step needs either `table` (table = \"products\") or `query` (query = \"SELECT ...\"), not both"
                    ));
                }
                StepKind::DbLookup {
                    url,
                    table,
                    query,
                    keys,
                    values,
                    defaults,
                    memory: memory(opt("memory")?)?,
                }
            }
        }
        "switch" => {
            let column = text(req("column")?, "column").map_err(|e| format!("{what}: {e}"))?;
            let cases = pairs(req("cases")?, "cases").map_err(|e| format!("{what}: {e}"))?;
            if cases.is_empty() {
                return Err(format!(
                    "{what}: `cases` is empty; for example cases = {{ \"通常\" = \"通常処理\", \"返品\" = \"返品処理\" }}"
                ));
            }
            let contains = match get("contains") {
                None => false,
                Some(Value::Boolean(b)) => *b,
                Some(_) => return Err(format!("{what}: `contains` is true or false")),
            };
            StepKind::Switch {
                column,
                cases,
                default: opt("default")?,
                contains,
            }
        }
        "append" => {
            let head = text(req("head")?, "head").map_err(|e| format!("{what}: {e}"))?;
            let tail = text(req("tail")?, "tail").map_err(|e| format!("{what}: {e}"))?;
            if head == tail {
                return Err(format!(
                    "{what}: `head` and `tail` are both `{head}`; an append needs two different steps"
                ));
            }
            StepKind::Append {
                head,
                tail,
                memory: memory(opt("memory")?)?,
            }
        }
        "flatten" => {
            let column = text(req("column")?, "column").map_err(|e| format!("{what}: {e}"))?;
            let into = list(req("into")?, "into").map_err(|e| format!("{what}: {e}"))?;
            if into.is_empty() {
                return Err(format!("{what}: flatten needs at least one target"));
            }
            StepKind::Flatten { column, into }
        }
        "split" | "split-rows" => {
            let column = text(req("column")?, "column").map_err(|e| format!("{what}: {e}"))?;
            let (separator, regex) = match (opt("separator")?, opt("pattern")?) {
                (Some(s), None) if !s.is_empty() => (s, false),
                (None, Some(p)) => {
                    if !p.contains("${") {
                        regex::Regex::new(&p).map_err(|e| format!("{what}: pattern `{p}`: {e}"))?;
                    }
                    (p, true)
                }
                _ => {
                    return Err(format!(
                        "{what}: a {ty} step needs `separator` (separator = \",\") or `pattern` (a regular expression, pattern = \"[,、]\"), not both"
                    ));
                }
            };
            if ty == "split" {
                let into = list(req("into")?, "into").map_err(|e| format!("{what}: {e}"))?;
                if into.is_empty() {
                    return Err(format!("{what}: `into` is empty"));
                }
                let keep = match get("keep") {
                    None => false,
                    Some(Value::Boolean(b)) => *b,
                    Some(_) => return Err(format!("{what}: `keep` is true or false")),
                };
                let append = match get("append") {
                    None => false,
                    Some(Value::Boolean(b)) => *b,
                    Some(_) => return Err(format!("{what}: `append` is true or false")),
                };
                if append && !keep {
                    return Err(format!("{what}: `append` requires `keep = true`"));
                }
                StepKind::Split {
                    column,
                    separator,
                    regex,
                    into,
                    keep,
                    append,
                }
            } else {
                let enclosure = opt("enclosure")?.filter(|e| !e.is_empty());
                if let Some(e) = &enclosure {
                    if e.chars().count() != 1 {
                        return Err(format!(
                            "{what}: `enclosure` is one character (enclosure = '\"'), not `{e}`"
                        ));
                    }
                    if regex {
                        return Err(format!(
                            "{what}: `enclosure` works with `separator`, not with `pattern`"
                        ));
                    }
                }
                StepKind::SplitRows {
                    column,
                    separator,
                    regex,
                    to: opt("to")?,
                    number: opt("number")?,
                    enclosure,
                }
            }
        }
        "detect-last-row" => StepKind::DetectLastRow {
            column: opt("column")?,
        },
        "file-exists" => StepKind::FileExists {
            column: text(req("column")?, "column")?,
            result: text(req("result")?, "result")?,
            file_type: opt("file-type")?,
        },
        "clone-rows" => {
            let count_column = opt("count-column")?;
            let count = match get("count") {
                Some(Value::Integer(n)) => *n,
                None if count_column.is_some() => 0,
                _ => return Err(format!("{what}: specify an integer count or count-column")),
            };
            if count_column.is_some() && get("count").is_some() {
                return Err(format!("{what}: specify count or count-column, not both"));
            }
            StepKind::CloneRows {
                count,
                count_column,
                flag: opt("flag")?,
                number: opt("number")?,
            }
        }
        "json-explode" => {
            let column = text(req("column")?, "column").map_err(|e| format!("{what}: {e}"))?;
            let fields = match get("fields") {
                None => Vec::new(),
                Some(v) => pairs(v, "fields").map_err(|e| {
                    format!("{what}: {e}; for example fields = {{ sku = \"sku\", \"品名\" = \"product.name\" }}")
                })?,
            };
            let keep_empty = match get("keep-empty") {
                None => true,
                Some(Value::Boolean(b)) => *b,
                Some(_) => {
                    return Err(format!(
                        "{what}: `keep-empty` is true (a row with an empty array stays, default) or false"
                    ));
                }
            };
            let keep = match get("keep") {
                None => false,
                Some(Value::Boolean(b)) => *b,
                Some(_) => return Err(format!("{what}: `keep` is true or false")),
            };
            let path = opt("path")?;
            if !path.as_deref().unwrap_or("").contains("${")
                && !fields.iter().any(|(_, p)| p.contains("${"))
            {
                crate::json::JsonExplode::new(
                    column.clone(),
                    path.as_deref(),
                    &fields,
                    None,
                    keep_empty,
                    keep,
                )
                .map_err(|e| format!("{what}: {e}"))?;
            }
            StepKind::JsonExplode {
                column,
                path,
                fields,
                number: opt("number")?,
                keep_empty,
                keep,
            }
        }
        "yaml-fields" => {
            let column = text(req("column")?, "column").map_err(|e| format!("{what}: {e}"))?;
            let fields = pairs(req("fields")?, "fields").map_err(|e| format!("{what}: {e}"))?;
            crate::json::YamlFields::new(column.clone(), fields.clone())
                .map_err(|e| format!("{what}: {e}"))?;
            StepKind::YamlFields { column, fields }
        }
        "hop-field-split" => {
            let column = text(req("column")?, "column")?;
            let separator = text(req("separator")?, "separator")?;
            let enclosure = opt("enclosure")?.unwrap_or_default();
            let escape = opt("escape")?.filter(|v| !v.is_empty());
            let into = list(req("into")?, "into")?;
            let keep = match get("keep") {
                None => false,
                Some(Value::Boolean(v)) => *v,
                _ => return Err(format!("{what}: keep must be true or false")),
            };
            if separator.is_empty() || into.is_empty() || (enclosure.is_empty() && escape.is_none())
            {
                return Err(format!(
                    "{what}: separator and output fields are required, and at least one of enclosure or escape"
                ));
            }
            StepKind::HopFieldSplit {
                column,
                separator,
                enclosure,
                escape,
                into,
                keep,
            }
        }
        "csv-fields" => {
            let columns = list(req("columns")?, "columns").map_err(|e| format!("{what}: {e}"))?;
            if columns.is_empty() || columns.iter().collect::<BTreeSet<_>>().len() != columns.len()
            {
                return Err(format!("{what}: columns must be nonempty and unique"));
            }
            let header = match get("header") {
                None => true,
                Some(Value::Boolean(v)) => *v,
                _ => return Err(format!("{what}: header must be true or false")),
            };
            StepKind::CsvFields { columns, header }
        }
        "json-group" => {
            let config: crate::json_group::JsonGroupConfig = req("config")?
                .clone()
                .try_into()
                .map_err(|e| format!("{what}: invalid JSON group config: {e}"))?;
            if config.output.trim().is_empty() {
                return Err(format!("{what}: JSON output column is empty"));
            }
            StepKind::JsonGroup(Box::new(config))
        }
        "mask" => StepKind::Mask(Box::new(crate::mask::parse(req("columns")?, &what)?)),
        "sequence" => {
            let int = |k: &str| -> Result<Option<i64>, String> {
                match get(k) {
                    None => Ok(None),
                    Some(Value::Integer(i)) => Ok(Some(*i)),
                    Some(_) => Err(format!(
                        "{what}: `{k}` is a whole number, for example {k} = 1"
                    )),
                }
            };
            let increment = int("increment")?.unwrap_or(1);
            if increment == 0 {
                return Err(format!("{what}: `increment` cannot be 0"));
            }
            StepKind::Sequence {
                column: text(req("column")?, "column").map_err(|e| format!("{what}: {e}"))?,
                start: int("start")?.unwrap_or(1),
                increment,
                max: int("max")?,
                reset: match get("reset") {
                    Some(v) => list(v, "reset").map_err(|e| format!("{what}: {e}"))?,
                    None => Vec::new(),
                },
            }
        }
        "dimension" => {
            let s = |k: &str| text(req(k)?, k).map_err(|e| format!("{what}: {e}"));
            let cols = |k: &str| -> Result<Vec<(String, String)>, String> {
                match get(k) {
                    Some(v) => list_or_pairs(v, k).map_err(|e| format!("{what}: {e}")),
                    None => Ok(Vec::new()),
                }
            };
            let keys = cols("keys")?;
            if keys.is_empty() {
                return Err(format!(
                    "{what}: a dimension step needs `keys`, the natural key (keys = {{ \"顧客コード\" = \"customer_code\" }} or keys = [\"customer_code\"])"
                ));
            }
            StepKind::Dimension(Box::new(crate::dimension::DimensionSpec {
                url: s("url")?,
                table: s("table")?,
                keys,
                fields: cols("fields")?,
                update: cols("update")?,
                update_all: cols("update-all")?,
                key: s("key")?,
                output: opt("output")?,
                version: opt("version")?,
                valid_from: opt("valid-from")?.unwrap_or_else(|| "date_from".into()),
                valid_to: opt("valid-to")?.unwrap_or_else(|| "date_to".into()),
                date: opt("date")?,
                start: opt("start")?.unwrap_or_else(|| crate::dimension::START.into()),
                end: opt("end")?.unwrap_or_else(|| crate::dimension::END.into()),
            }))
        }
        "diff" => {
            let step = |k: &str| text(req(k)?, k).map_err(|e| format!("{what}: {e}"));
            let keys = list(req("keys")?, "keys").map_err(|e| format!("{what}: {e}"))?;
            if keys.is_empty() {
                return Err(format!("{what}: `keys` is empty"));
            }
            StepKind::Diff {
                reference: step("reference")?,
                compare: step("compare")?,
                keys,
                values: match get("values") {
                    Some(v) => list(v, "values").map_err(|e| format!("{what}: {e}"))?,
                    None => Vec::new(),
                },
                flag: opt("flag")?.unwrap_or_else(|| "flag".into()),
                changes: opt("changes")?,
                keep: match get("keep") {
                    Some(v) => {
                        let keep = pairs(v, "keep").map_err(|e| format!("{what}: {e}"))?;
                        for (to, from) in &keep {
                            let ok = from.split_once('.').is_some_and(|(s, c)| {
                                matches!(s, "reference" | "compare") && !c.is_empty()
                            });
                            if !ok {
                                return Err(format!(
                                    "{what}: keep.{to} is `{from}`; write `reference.<column>` or `compare.<column>` (keep = {{ \"old_name\" = \"reference.name\" }})"
                                ));
                            }
                        }
                        keep
                    }
                    None => Vec::new(),
                },
                align: match get("align") {
                    None => false,
                    Some(Value::Boolean(b)) => *b,
                    Some(_) => return Err(format!("{what}: `align` must be true or false")),
                },
                memory: memory(opt("memory")?)?,
            }
        }
        "window" => {
            let columns = columns_pairs()?;
            for (c, f) in &columns {
                crate::window::WindowFn::parse(c, f)
                    .map_err(|e| format!("{what}: columns.{c}: {e}"))?;
            }
            StepKind::Window {
                group: match get("group") {
                    Some(v) => list(v, "group").map_err(|e| format!("{what}: {e}"))?,
                    None => Vec::new(),
                },
                columns,
            }
        }
        "kafka-input" => {
            let num = |k: &str| -> Result<Option<u64>, String> {
                match get(k) {
                    None => Ok(None),
                    Some(Value::Integer(n)) if *n >= 0 => Ok(Some(*n as u64)),
                    Some(_) => Err(format!(
                        "{what}: `{k}` is a whole number, for example {k} = 5000"
                    )),
                }
            };
            let latest = match opt("from")?.as_deref() {
                None | Some("earliest") => false,
                Some("latest") => true,
                Some(o) => {
                    return Err(format!(
                        "{what}: `from` is \"earliest\" or \"latest\", not \"{o}\""
                    ));
                }
            };
            StepKind::KafkaInput(Box::new(crate::kafka::KafkaInputOptions {
                servers: text(req("servers")?, "servers").map_err(|e| format!("{what}: {e}"))?,
                topic: text(req("topic")?, "topic").map_err(|e| format!("{what}: {e}"))?,
                latest,
                idle_ms: num("idle-ms")?.unwrap_or(5_000),
                max_ms: num("max-ms")?,
                max_rows: num("max-rows")?,
            }))
        }
        "kafka-output" => StepKind::KafkaOutput(Box::new(crate::kafka::KafkaOutputOptions {
            servers: text(req("servers")?, "servers").map_err(|e| format!("{what}: {e}"))?,
            topic_column: opt("topic-column")?,
            topic: match (opt("topic")?, opt("topic-column")?) {
                (Some(t), None) => t,
                (None, Some(_)) => String::new(),
                (Some(_), Some(_)) => {
                    return Err(format!("{what}: give `topic` or `topic-column`, not both"));
                }
                (None, None) => {
                    return Err(format!(
                        "{what}: a kafka-output step needs `topic` (or `topic-column`)"
                    ));
                }
            },
            key: opt("key")?,
            message: text(req("message")?, "message").map_err(|e| format!("{what}: {e}"))?,
        })),
        "db-query" => {
            let flag = |k: &str| -> Result<bool, String> {
                match get(k) {
                    None => Ok(false),
                    Some(Value::Boolean(b)) => Ok(*b),
                    Some(_) => Err(format!("{what}: `{k}` must be true or false")),
                }
            };
            let execute = flag("execute")?;
            let query_column = opt("query-column")?;
            let query = match (get("query"), &query_column) {
                (None, Some(_)) if execute => String::new(),
                (Some(_), Some(_)) => {
                    return Err(format!("{what}: give `query` or `query-column`, not both"));
                }
                (None, Some(_)) => {
                    return Err(format!(
                        "{what}: `query-column` (SQL from each row) only goes with execute = true"
                    ));
                }
                _ => text(req("query")?, "query").map_err(|e| format!("{what}: {e}"))?,
            };
            if query.trim().is_empty() && query_column.is_none() {
                return Err(format!("{what}: `query` is empty"));
            }
            let mut counts = Vec::new();
            for k in ["inserted", "updated", "deleted", "read"] {
                let c = opt(k)?;
                if c.is_some() && !execute {
                    return Err(format!(
                        "{what}: `{k}` (a row count) only goes with execute = true"
                    ));
                }
                counts.push(c);
            }
            let [inserted, updated, deleted, read]: [Option<String>; 4] =
                counts.try_into().unwrap_or_default();
            StepKind::DbQuery(Box::new(crate::db_query::DbQueryOptions {
                url: text(req("url")?, "url").map_err(|e| format!("{what}: {e}"))?,
                query,
                query_column,
                inserted,
                updated,
                deleted,
                read,
                params: match get("params") {
                    Some(v) => list(v, "params").map_err(|e| format!("{what}: {e}"))?,
                    None => Vec::new(),
                },
                outer: flag("outer")?,
                execute,
                single_statement: flag("single-statement")?,
                literal_sql: flag("literal-sql")?,
                copy_expected_rows: opt("copy-expected-rows")?,
                drop_input: match get("keep-input") {
                    None => false,
                    Some(Value::Boolean(b)) => !*b,
                    Some(_) => return Err(format!("{what}: `keep-input` must be true or false")),
                },
            }))
        }
        "if-null-type" => {
            let values = pairs(req("values")?, "values").map_err(|e| format!("{what}: {e}"))?;
            if values.is_empty() {
                return Err(format!("{what}: at least one type is required"));
            }
            for (kind, _) in &values {
                if ![
                    "String",
                    "Integer",
                    "Number",
                    "BigNumber",
                    "Boolean",
                    "Date",
                    "Timestamp",
                ]
                .contains(&kind.as_str())
                {
                    return Err(format!("{what}: unsupported value type `{kind}`"));
                }
            }
            StepKind::IfNullType { values }
        }
        "repeat" => {
            let example = r#"columns = [{ to = "店舗", from = "店舗", when = "not-null" }]"#;
            let Some(Value::Array(items)) = get("columns") else {
                return Err(format!(
                    "{what}: `columns` is a list of {{ to, from, when }}, for example {example}"
                ));
            };
            let mut columns = Vec::new();
            for (n, it) in items.iter().enumerate() {
                let Value::Table(t) = it else {
                    return Err(format!(
                        "{what}: columns[{n}] must be {{ to, from, when }}, for example {example}"
                    ));
                };
                let s = |k: &str| -> Result<Option<String>, String> {
                    match t.get(k) {
                        None => Ok(None),
                        Some(Value::String(v)) => Ok(Some(v.clone())),
                        Some(_) => Err(format!("{what}: columns[{n}].{k} must be text")),
                    }
                };
                for k in t.keys() {
                    if !matches!(
                        k.as_str(),
                        "to" | "from" | "when" | "hop-indicator" | "hop-value"
                    ) {
                        return Err(format!(
                            "{what}: columns[{n}] has an unknown key `{k}` (keys: to, from, when, hop-indicator, hop-value)"
                        ));
                    }
                }
                let from = s("from")?.ok_or_else(|| {
                    format!("{what}: columns[{n}] needs `from` (the column to repeat)")
                })?;
                let indicator = s("hop-indicator")?;
                let indicator_value = s("hop-value")?;
                let when = s("when")?;
                let take = match (indicator, indicator_value, when) {
                    (Some(indicator), Some(value), None) if !indicator.is_empty() => {
                        crate::repeat::Take::HopWhen { indicator, value }
                    }
                    (None, None, when) => crate::repeat::Take::parse(&when.unwrap_or_default()),
                    _ => {
                        return Err(format!(
                            "{what}: columns[{n}] needs both `hop-indicator` and `hop-value`, without `when`"
                        ));
                    }
                };
                columns.push(crate::repeat::RepeatColumn {
                    to: s("to")?.unwrap_or_else(|| from.clone()),
                    from,
                    take,
                });
            }
            if columns.is_empty() {
                return Err(format!("{what}: `columns` is empty"));
            }
            StepKind::Repeat {
                group: match get("group") {
                    Some(v) => list(v, "group").map_err(|e| format!("{what}: {e}"))?,
                    None => Vec::new(),
                },
                columns,
            }
        }
        "pivot" | "hop-pivot" | "unpivot" => {
            let key = text(req("key")?, "key").map_err(|e| format!("{what}: {e}"))?;
            let value = opt("value")?;
            let aggregate = opt("aggregate")?.unwrap_or_else(|| "last".into());
            let example = if ty != "unpivot" {
                "columns = [\"4月\", \"5月\"] with value = \"金額\", or columns = [{ key = \"4月\", name = \"4月売上\", value = \"金額\", aggregate = \"sum\" }]"
            } else {
                "columns = [\"4月\", \"5月\"] with value = \"金額\", or columns = [{ column = \"4月売上\", key = \"4月\", value = \"売上\" }]"
            };
            let Some(Value::Array(items)) = get("columns") else {
                return Err(format!(
                    "{what}: a {ty} step needs `columns`, for example {example}"
                ));
            };
            if items.is_empty() {
                return Err(format!("{what}: `columns` is empty"));
            }
            let no_value = |w: &str| {
                format!(
                    "{what}: {w} needs a value column; set `value = \"金額\"` on the step or in the entry"
                )
            };
            let mut entries = Vec::new();
            for (k, item) in items.iter().enumerate() {
                let w = format!("columns[{}]", k + 1);
                let (column, label, val, agg, name) = match item {
                    Value::Table(t) => {
                        let allowed: &[&str] = if ty != "unpivot" {
                            &["key", "name", "value", "aggregate"]
                        } else {
                            &["column", "key", "value"]
                        };
                        if let Some(bad) = t.keys().find(|k| !allowed.contains(&k.as_str())) {
                            return Err(format!(
                                "{what}: {w}: {}",
                                unknown_key(bad, allowed, "an entry")
                            ));
                        }
                        let s = |k: &str| -> Result<Option<String>, String> {
                            t.get(k)
                                .map(|v| text(v, &format!("{w}.{k}")))
                                .transpose()
                                .map_err(|e| format!("{what}: {e}"))
                        };
                        let column = s("column")?;
                        let label = match (s("key")?, &column) {
                            (Some(l), _) => l,
                            (None, Some(c)) if ty == "unpivot" => c.clone(),
                            _ => {
                                return Err(format!(
                                    "{what}: {w} needs `key`, for example {example}"
                                ));
                            }
                        };
                        if ty == "unpivot" && column.is_none() {
                            return Err(format!(
                                "{what}: {w} needs `column`, for example {example}"
                            ));
                        }
                        (column, label, s("value")?, s("aggregate")?, s("name")?)
                    }
                    v => {
                        let c = text(v, &w).map_err(|e| format!("{what}: {e}"))?;
                        (Some(c.clone()), c, None, None, None)
                    }
                };
                let val = val.or_else(|| value.clone()).ok_or_else(|| no_value(&w))?;
                entries.push((column, label, val, agg, name));
            }
            if ty != "unpivot" {
                let mut columns = Vec::new();
                for (k, (_, label, val, agg, name)) in entries.into_iter().enumerate() {
                    let agg = agg.unwrap_or_else(|| aggregate.clone());
                    crate::pivot::agg_fn(&agg)
                        .map_err(|e| format!("{what}: columns[{}]: {e}", k + 1))?;
                    columns.push(PivotColumn {
                        name: name.unwrap_or_else(|| label.clone()),
                        key: label,
                        value: val,
                        aggregate: agg,
                    });
                }
                let group = match get("group") {
                    Some(v) => list(v, "group").map_err(|e| format!("{what}: {e}"))?,
                    None => Vec::new(),
                };
                let memory = memory(opt("memory")?)?;
                if ty == "hop-pivot" {
                    StepKind::HopPivot {
                        key,
                        group,
                        columns,
                        memory,
                    }
                } else {
                    StepKind::Pivot {
                        key,
                        group,
                        columns,
                        memory,
                    }
                }
            } else {
                if get("aggregate").is_some() || get("group").is_some() || get("memory").is_some() {
                    return Err(format!(
                        "{what}: `aggregate`, `group` and `memory` belong to pivot steps"
                    ));
                }
                StepKind::Unpivot {
                    key,
                    columns: entries
                        .into_iter()
                        .map(|(c, l, v, _, _)| (c.unwrap_or_default(), l, v))
                        .collect(),
                }
            }
        }
        "validate" => {
            let Some(Value::Array(list)) = get("rules") else {
                return Err(format!(
                    "{what}: a validate step needs `rules`, for example rules = [{{ column = \"金額\", required = true, min = \"0\" }}]"
                ));
            };
            let mut rules = Vec::new();
            for (k, r) in list.iter().enumerate() {
                let w = format!("{what}: rules[{}]", k + 1);
                rules.push(rule(r, &w)?);
            }
            let all = match get("all") {
                None => false,
                Some(Value::Boolean(b)) => *b,
                Some(_) => return Err(format!("{what}: `all` is true or false")),
            };
            StepKind::Validate { rules, all }
        }
        "data-grid" => {
            let columns = columns_list()?;
            let rows = match get("rows") {
                None => Vec::new(),
                Some(Value::Array(rows)) => rows
                    .iter()
                    .enumerate()
                    .map(|(i, r)| {
                        let Value::Array(r) = r else {
                            return Err(format!(
                                "{what}: row {} must be a list of values, for example [\"1\", \"東京\"]",
                                i + 1
                            ));
                        };
                        if r.len() != columns.len() {
                            return Err(format!(
                                "{what}: row {} has {} values, but there are {} columns ({})",
                                i + 1,
                                r.len(),
                                columns.len(),
                                columns.join(", ")
                            ));
                        }
                        r.iter()
                            .map(|v| match v {
                                Value::String(s) => Ok(s.clone()),
                                Value::Integer(n) => Ok(n.to_string()),
                                Value::Float(f) => Ok(f.to_string()),
                                Value::Boolean(b) => Ok(b.to_string()),
                                _ => Err(format!(
                                    "{what}: row {}: values are text, numbers or true / false",
                                    i + 1
                                )),
                            })
                            .collect::<Result<Vec<_>, _>>()
                    })
                    .collect::<Result<_, _>>()?,
                Some(_) => {
                    return Err(format!(
                        "{what}: `rows` is a list of rows, for example rows = [[\"1\", \"東京\"]]"
                    ));
                }
            };
            let repeat = match get("repeat") {
                None => 1,
                Some(Value::Integer(n)) if *n >= 0 => *n as u64,
                Some(_) => {
                    return Err(format!(
                        "{what}: `repeat` must be a whole number, 0 or more"
                    ));
                }
            };
            StepKind::DataGrid {
                columns,
                rows,
                repeat,
            }
        }
        "delay" => StepKind::Delay {
            millis: match get("millis") {
                Some(Value::Integer(n)) if *n >= 0 => *n as u64,
                _ => return Err(format!("{what}: `millis` must be a non-negative integer")),
            },
        },
        "delay-fields" => StepKind::DynamicDelay {
            amount: match get("amount") {
                Some(Value::Integer(n)) if *n >= 0 => *n as u64,
                _ => return Err(format!("{what}: invalid delay amount")),
            },
            scale: match get("scale") {
                Some(Value::Integer(n)) if [1, 1000, 60000, 3600000].contains(n) => *n as u64,
                _ => return Err(format!("{what}: invalid delay scale")),
            },
            timeout_field: opt("timeout-field")?,
            scale_field: opt("scale-field")?,
        },
        "abort" => StepKind::Abort {
            threshold: match get("threshold") {
                None => 0,
                Some(Value::Integer(n)) if *n >= 0 => *n as u64,
                Some(_) => {
                    return Err(format!(
                        "{what}: `threshold` must be a whole number (0: stop at the first row)"
                    ));
                }
            },
            message: opt("message")?,
        },
        "log" => StepKind::Log {
            columns: match get("columns") {
                None => Vec::new(),
                Some(v) => list(v, "columns").map_err(|e| format!("{what}: {e}"))?,
            },
            limit: match get("limit") {
                None => None,
                Some(Value::Integer(n)) if *n >= 0 => Some(*n as u64),
                Some(_) => return Err(format!("{what}: `limit` must be a whole number")),
            },
            message: opt("message")?,
        },
        "detect-empty" => StepKind::DetectEmpty,
        "to-result" => StepKind::ToResult,
        "from-result" => StepKind::FromResult {
            columns: match get("columns") {
                Some(v) => list(v, "columns").map_err(|e| format!("{what}: {e}"))?,
                None => Vec::new(),
            },
        },
        "set-variables" => StepKind::SetVariables {
            columns: columns_pairs()?,
            defaults: match get("defaults") {
                None => Vec::new(),
                Some(v) => pairs(v, "defaults").map_err(|e| format!("{what}: {e}"))?,
            },
        },
        "http" => {
            let timeout = |key| get(key).map(|value| {
                value.as_integer().and_then(|number| u64::try_from(number).ok())
                    .ok_or_else(|| format!("{what}: {key} must be non-negative milliseconds"))
            }).transpose();
            let flag = |key| get(key).map(|value| value.as_bool()
                .ok_or_else(|| format!("{what}: {key} must be true or false")))
                .transpose().map(|value| value.unwrap_or(false));
            let o = crate::http::HttpOptions {
                connect_timeout_ms: timeout("connect-timeout-ms")?,
                read_timeout_ms: timeout("read-timeout-ms")?,
                no_retry: flag("no-retry")?,
                hide_endpoint: flag("hide-endpoint")?,
                fail_on_error: flag("fail-on-error")?,
                require_body: flag("require-body")?,
                url: opt("url")?,
                url_column: opt("url-column")?,
                method: opt("method")?,
                method_column: opt("method-column")?,
                headers: match get("headers") {
                    None => Vec::new(),
                    Some(v) => pairs(v, "headers").map_err(|e| {
                        format!("{what}: {e}; for example headers = {{ Authorization = \"Bearer ${{API_TOKEN}}\" }}")
                    })?,
                },
                header_columns: match get("header-columns") {
                    None => Vec::new(),
                    Some(v) => pairs(v, "header-columns").map_err(|e| {
                        format!("{what}: {e}; for example header-columns = {{ X-Request-Id = \"id\" }} (header = column)")
                    })?,
                },
                params: match get("params") {
                    None => Vec::new(),
                    Some(v) => pairs(v, "params").map_err(|e| {
                        format!("{what}: {e}; for example params = {{ q = \"商品名\" }} (query parameter = column)")
                    })?,
                },
                body_column: opt("body-column")?,
                content_type: opt("content-type")?,
                result: opt("result")?,
                status: opt("status")?,
                time: opt("time")?,
                response_headers: opt("response-headers")?,
            };
            crate::http::check(&o).map_err(|e| format!("{what}: {e}"))?;
            StepKind::Http(Box::new(o))
        }
        "run-each" => {
            let table = |k: &str, eg: &str| -> Result<Vec<(String, String)>, String> {
                match get(k) {
                    None => Ok(Vec::new()),
                    Some(v) => pairs(v, k).map_err(|e| format!("{what}: {e}; for example {eg}")),
                }
            };
            let file_column = opt("file-column")?;
            let file = match (&file_column, get("file")) {
                (Some(_), None) => String::new(),
                (Some(_), Some(_)) => {
                    return Err(format!("{what}: give `file` or `file-column`, not both"));
                }
                (None, _) => file()?,
            };
            StepKind::RunEach(Box::new(crate::run_each::RunEachOptions {
                file,
                file_column,
                params: table(
                    "params",
                    "params = { YM = \"月\" } (child parameter = column)",
                )?,
                values: table(
                    "values",
                    "values = { MODE = \"daily\" } (child parameter = text)",
                )?,
                result: opt("result")?,
                errors: opt("errors")?,
                message: opt("message")?,
                group: match get("group") {
                    Some(v) => list(v, "group").map_err(|e| format!("{what}: {e}"))?,
                    None => Vec::new(),
                },
                group_size: match get("group-size") {
                    None => None,
                    Some(Value::Integer(n)) if *n >= 1 => Some(*n as usize),
                    Some(_) => {
                        return Err(format!(
                            "{what}: `group-size` is a whole number of rows, at least 1"
                        ));
                    }
                },
                results: table(
                    "results",
                    "results = { total = \"integer\" } (column = type)",
                )?
                .into_iter()
                .map(|(c, t)| {
                    parse_type(&t)
                        .map(|t| (c.clone(), t))
                        .map_err(|e| format!("{what}: results.{c}: {e}"))
                })
                .collect::<Result<_, _>>()?,
                ..Default::default()
            }))
        }
        "properties-input" => StepKind::PropertiesInput {
            file: file()?,
            required: match get("required") {
                None => true,
                Some(Value::Boolean(b)) => *b,
                Some(_) => return Err(format!("{what}: `required` must be true or false")),
            },
        },
        "file-list" => {
            let flag = |k: &str| -> Result<bool, String> {
                match get(k) {
                    None => Ok(false),
                    Some(Value::Boolean(b)) => Ok(*b),
                    Some(_) => Err(format!("{what}: `{k}` must be true or false")),
                }
            };
            StepKind::FileList {
                folder: text(req("folder")?, "folder").map_err(|e| format!("{what}: {e}"))?,
                regex: match opt("regex")? {
                    None => None,
                    Some(r) => {
                        if get("pattern").is_some() {
                            return Err(format!(
                                "{what}: give `pattern` (with * and ?) or `regex`, not both"
                            ));
                        }
                        regex::Regex::new(&r).map_err(|e| {
                            format!("{what}: `regex` is not a valid regular expression: {e}")
                        })?;
                        Some(r)
                    }
                },
                pattern: opt("pattern")?.unwrap_or_else(|| "*".into()),
                exclude_regex: match opt("exclude-regex")? {
                    None => None,
                    Some(r) => {
                        if !r.contains("${") {
                            regex::Regex::new(&format!(r"\A(?:{r})\z")).map_err(|e| {
                                format!(
                                    "{what}: `exclude-regex` is not a valid regular expression: {e}"
                                )
                            })?;
                        }
                        Some(r)
                    }
                },
                subfolders: flag("subfolders")?,
                types: match opt("types")? {
                    None => crate::flow::ListTypes::Files,
                    Some(t) => {
                        crate::flow::ListTypes::parse(&t).map_err(|e| format!("{what}: {e}"))?
                    }
                },
                fail_if_none: flag("fail-if-none")?,
                content: flag("content")?,
            }
        }
        _ => StepKind::Pass,
    };
    Ok(StepDef {
        name,
        kind,
        note: opt("note")?,
    })
}

fn q(s: &str) -> String {
    Value::String(s.to_string()).to_string()
}

/// A TOML string kept readable over several lines: a literal `'''`
/// string when it can be one.
fn multiline(s: &str) -> String {
    if s.contains('\n') && !s.contains("'''") && !s.ends_with('\'') && !s.contains('\r') {
        format!("'''\n{s}'''")
    } else {
        q(s)
    }
}

/// `explode`, `explode-index`, `explode-empty` of a JSON input.
fn write_explode(o: &mut String, e: &crate::json::Explode) {
    let one_or_list = |v: &[String]| -> String {
        match v {
            [one] => q(one),
            _ => format!(
                "[{}]",
                v.iter().map(|a| q(a)).collect::<Vec<_>>().join(", ")
            ),
        }
    };
    if e.is_empty() {
        return;
    }
    let _ = writeln!(o, "explode = {}", one_or_list(&e.paths));
    if !e.index.is_empty() {
        let _ = writeln!(o, "explode-index = {}", one_or_list(&e.index));
    }
    if !e.keep_empty {
        let _ = writeln!(o, "explode-empty = \"drop\"");
    }
}

fn key(s: &str) -> String {
    if !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        s.to_string()
    } else {
        q(s)
    }
}

impl PipelineDef {
    /// The definition as TOML text (the format [`parse`] reads).
    pub fn to_toml(&self) -> String {
        let mut o = String::new();
        let _ = writeln!(
            o,
            "# Hoppin pipeline (run it with `hoppin run <this file>`)"
        );
        let _ = writeln!(o, "format = 1");
        let _ = writeln!(o, "name = {}", q(&self.name));
        if self.fail_on_rejected {
            let _ = writeln!(o, "fail-on-rejected = true");
        }
        if let Some(d) = &self.description {
            let _ = writeln!(o, "description = {}", q(d));
        }
        if !self.parameters.is_empty() {
            let _ = writeln!(o, "\n[parameters]");
            for (k, v) in &self.parameters {
                let _ = writeln!(o, "{} = {}", key(k), q(v));
            }
        }
        for s in &self.steps {
            let _ = writeln!(o, "\n[[steps]]");
            let _ = writeln!(o, "name = {}", q(&s.name));
            let _ = writeln!(o, "type = {}", q(s.kind.type_name()));
            let opt = |o: &mut String, k: &str, v: &Option<String>| {
                if let Some(v) = v {
                    let _ = writeln!(o, "{k} = {}", q(v));
                }
            };
            let table = |o: &mut String, v: &[(String, String)]| {
                let items: Vec<String> = v
                    .iter()
                    .map(|(a, b)| format!("{} = {}", key(a), q(b)))
                    .collect();
                let _ = writeln!(o, "columns = {{ {} }}", items.join(", "));
            };
            let arr = |o: &mut String, v: &[String]| {
                let items: Vec<String> = v.iter().map(|a| q(a)).collect();
                let _ = writeln!(o, "columns = [{}]", items.join(", "));
            };
            let hdrs = |o: &mut String, v: &[(String, String)]| {
                if !v.is_empty() {
                    let items: Vec<String> = v
                        .iter()
                        .map(|(a, b)| format!("{} = {}", key(a), q(b)))
                        .collect();
                    let _ = writeln!(o, "headers = {{ {} }}", items.join(", "));
                }
            };
            match &s.kind {
                StepKind::CsvInput {
                    file,
                    encoding,
                    delimiter,
                    enclosure,
                    null_values,
                    missing_columns,
                    blank_row_columns,
                    file_row_number,
                    quoted_empty,
                    min_file_rows,
                    expected_files,
                    expected_sha256,
                    expected_bytes,
                    min_modified_unix,
                    header,
                    window,
                    headers,
                } => {
                    let _ = writeln!(o, "file = {}", q(file));
                    opt(&mut o, "encoding", encoding);
                    opt(&mut o, "delimiter", delimiter);
                    opt(&mut o, "enclosure", enclosure);
                    if let Some(values) = null_values {
                        let listed = values.iter().map(|s| q(s)).collect::<Vec<_>>().join(", ");
                        let _ = writeln!(o, "null-values = [{listed}]");
                    }
                    if let Some(columns) = missing_columns {
                        let listed = columns.iter().map(|s| q(s)).collect::<Vec<_>>().join(", ");
                        let _ = writeln!(o, "missing-columns = [{listed}]");
                    }
                    if let Some(columns) = blank_row_columns {
                        let _ = writeln!(o, "blank-row-columns = {columns}");
                    }
                    opt(&mut o, "file-row-number", file_row_number);
                    opt(&mut o, "quoted-empty", quoted_empty);
                    opt(&mut o, "min-modified-unix", min_modified_unix);
                    if let Some(files) = expected_sha256 {
                        let entries = files
                            .iter()
                            .map(|(name, value)| format!("{} = {}", key(name), q(value)))
                            .collect::<Vec<_>>()
                            .join(", ");
                        let _ = writeln!(o, "expected-sha256 = {{ {entries} }}");
                    }
                    if let Some(files) = expected_bytes {
                        let entries = files
                            .iter()
                            .map(|(name, value)| format!("{} = {value}", key(name)))
                            .collect::<Vec<_>>()
                            .join(", ");
                        let _ = writeln!(o, "expected-bytes = {{ {entries} }}");
                    }
                    if let Some(files) = expected_files {
                        let entries = files
                            .iter()
                            .map(|(name, count)| format!("{} = {}", key(name), count))
                            .collect::<Vec<_>>()
                            .join(", ");
                        let _ = writeln!(o, "expected-files = {{ {entries} }}");
                    }
                    if *min_file_rows > 0 {
                        let _ = writeln!(o, "min-file-rows = {min_file_rows}");
                    }
                    if let Some(h) = header {
                        let _ = writeln!(o, "header = {h}");
                    }
                    if window.skip_leading != 0 {
                        let _ = writeln!(o, "skip-leading = {}", window.skip_leading);
                    }
                    if window.skip_trailing != 0 {
                        let _ = writeln!(o, "skip-trailing = {}", window.skip_trailing);
                    }
                    hdrs(&mut o, headers);
                }
                StepKind::ExcelInput {
                    file,
                    xlsx_calamine,
                    sheet,
                    header_row,
                    range,
                    headers,
                } => {
                    let _ = writeln!(o, "file = {}", q(file));
                    if *xlsx_calamine {
                        let _ = writeln!(o, "xlsx-reader = \"calamine\"");
                    }
                    opt(&mut o, "sheet", sheet);
                    if let Some(h) = header_row {
                        let _ = writeln!(o, "header-row = {h}");
                    }
                    opt(&mut o, "range", range);
                    hdrs(&mut o, headers);
                }
                StepKind::CsvOutput {
                    file,
                    header,
                    footer,
                    line_ending,
                    ending_line,
                    enclosure,
                    trim_columns,
                    null_tokens,
                    hop_compat,
                    hop_enclosure_fix_disabled,
                    validate_csv,
                    quote_all,
                    min_rows,
                    null_token,
                    encoding,
                    delimiter,
                } => {
                    let _ = writeln!(o, "file = {}", q(file));
                    opt(&mut o, "encoding", encoding);
                    opt(&mut o, "delimiter", delimiter);
                    if !header {
                        let _ = writeln!(o, "header = false");
                    }
                    if *footer {
                        let _ = writeln!(o, "footer = true");
                    }
                    opt(&mut o, "line-ending", line_ending);
                    opt(&mut o, "ending-line", ending_line);
                    opt(&mut o, "enclosure", enclosure);
                    if !trim_columns.is_empty() {
                        let items: Vec<String> = trim_columns
                            .iter()
                            .map(|(column, mode)| format!("{} = {}", key(column), q(mode)))
                            .collect();
                        let _ = writeln!(o, "trim-columns = {{ {} }}", items.join(", "));
                    }
                    if !null_tokens.is_empty() {
                        let items: Vec<String> = null_tokens
                            .iter()
                            .map(|(column, token)| format!("{} = {}", key(column), q(token)))
                            .collect();
                        let _ = writeln!(o, "null-tokens = {{ {} }}", items.join(", "));
                    }
                    if *hop_compat {
                        let _ = writeln!(o, "hop-compat = true");
                    }
                    if *hop_enclosure_fix_disabled {
                        let _ = writeln!(o, "hop-enclosure-fix-disabled = true");
                    }
                    if *validate_csv {
                        let _ = writeln!(o, "validate-csv = true");
                    }
                    opt(&mut o, "null-token", null_token);
                    if *min_rows > 0 {
                        let _ = writeln!(o, "min-rows = {min_rows}");
                    }
                    if *quote_all {
                        let _ = writeln!(o, "quote-all = true");
                    }
                }
                StepKind::ExcelOutput { file } => {
                    let _ = writeln!(o, "file = {}", q(file));
                }
                StepKind::JsonInput {
                    file,
                    format,
                    path,
                    columns,
                    explode,
                    headers,
                } => {
                    let _ = writeln!(o, "file = {}", q(file));
                    opt(&mut o, "format", format);
                    opt(&mut o, "path", path);
                    if !columns.is_empty() {
                        arr(&mut o, columns);
                    }
                    write_explode(&mut o, explode);
                    hdrs(&mut o, headers);
                }
                StepKind::JsonOutput { file, format } => {
                    let _ = writeln!(o, "file = {}", q(file));
                    opt(&mut o, "format", format);
                }
                StepKind::JsonGroupFile {
                    file,
                    config,
                    key_elements,
                    newline,
                    create_empty,
                } => {
                    let _ = writeln!(o, "file = {}", q(file));
                    let config = toml::Value::try_from(config.as_ref())
                        .expect("JSON group config serializes");
                    let _ = writeln!(o, "config = {config}");
                    if !key_elements.is_empty() {
                        let items: Vec<String> = key_elements.iter().map(|v| q(v)).collect();
                        let _ = writeln!(o, "key-elements = [{}]", items.join(", "));
                    }
                    if *newline {
                        let _ = writeln!(o, "newline = true");
                    }
                    if *create_empty {
                        let _ = writeln!(o, "create-empty = true");
                    }
                }
                StepKind::XmlOutput {
                    file,
                    template,
                    compact,
                    empty_elements,
                } => {
                    let _ = writeln!(o, "file = {}", q(file));
                    let _ = writeln!(o, "template = {}", multiline(template));
                    if *compact {
                        o.push_str("compact = true\n");
                    }
                    if !*empty_elements {
                        o.push_str("empty-elements = false\n");
                    }
                }
                StepKind::XmlInput {
                    file,
                    r#loop,
                    fields,
                    headers,
                } => {
                    let _ = writeln!(o, "file = {}", q(file));
                    let _ = writeln!(o, "loop = {}", q(r#loop));
                    let items: Vec<String> = fields
                        .iter()
                        .map(|(a, b)| format!("{} = {}", key(a), q(b)))
                        .collect();
                    let _ = writeln!(o, "fields = {{ {} }}", items.join(", "));
                    hdrs(&mut o, headers);
                }
                StepKind::ParquetInput {
                    file,
                    columns,
                    headers,
                } => {
                    let _ = writeln!(o, "file = {}", q(file));
                    if !columns.is_empty() {
                        arr(&mut o, columns);
                    }
                    hdrs(&mut o, headers);
                }
                StepKind::ParquetOutput { file, compression } => {
                    let _ = writeln!(o, "file = {}", q(file));
                    opt(&mut o, "compression", compression);
                }
                StepKind::RestInput {
                    url,
                    method,
                    headers,
                    body,
                    path,
                    columns,
                    explode,
                    next,
                    cursor_param,
                    page_param,
                    page_start,
                    max_pages,
                } => {
                    let _ = writeln!(o, "url = {}", q(url));
                    opt(&mut o, "method", method);
                    if !headers.is_empty() {
                        let items: Vec<String> = headers
                            .iter()
                            .map(|(a, b)| format!("{} = {}", key(a), q(b)))
                            .collect();
                        let _ = writeln!(o, "headers = {{ {} }}", items.join(", "));
                    }
                    opt(&mut o, "body", body);
                    opt(&mut o, "path", path);
                    if !columns.is_empty() {
                        arr(&mut o, columns);
                    }
                    write_explode(&mut o, explode);
                    opt(&mut o, "next", next);
                    opt(&mut o, "cursor-param", cursor_param);
                    opt(&mut o, "page-param", page_param);
                    if let Some(n) = page_start {
                        let _ = writeln!(o, "page-start = {n}");
                    }
                    if let Some(n) = max_pages {
                        let _ = writeln!(o, "max-pages = {n}");
                    }
                }
                StepKind::DbInput {
                    url,
                    query,
                    table,
                    incremental,
                    incremental_key,
                    lookback,
                    nulls_every_run,
                } => {
                    let _ = writeln!(o, "url = {}", q(url));
                    opt(&mut o, "query", query);
                    opt(&mut o, "table", table);
                    opt(&mut o, "incremental", incremental);
                    if !incremental_key.is_empty() {
                        let keys: Vec<String> = incremental_key.iter().map(|k| q(k)).collect();
                        let _ = writeln!(o, "incremental-key = [{}]", keys.join(", "));
                    }
                    opt(&mut o, "lookback", lookback);
                    if *nulls_every_run {
                        let _ = writeln!(o, "incremental-nulls = \"every-run\"");
                    }
                }
                StepKind::DbOutput {
                    url,
                    table,
                    truncate,
                    min_rows,
                    work_table,
                    mode,
                    keys,
                    update,
                    stage,
                    stage_url,
                } => {
                    let _ = writeln!(o, "url = {}", q(url));
                    let _ = writeln!(o, "table = {}", q(table));
                    opt(&mut o, "stage", stage);
                    opt(&mut o, "stage-url", stage_url);
                    opt(&mut o, "work-table", work_table);
                    if *truncate {
                        let _ = writeln!(o, "truncate = true");
                    }
                    if *min_rows > 0 {
                        let _ = writeln!(o, "min-rows = {min_rows}");
                    }
                    if let Some(m) = mode {
                        let _ = writeln!(o, "mode = {}", q(m.name()));
                        let list = |v: &[String]| -> String {
                            v.iter().map(|a| q(a)).collect::<Vec<_>>().join(", ")
                        };
                        if !keys.is_empty() {
                            let _ = writeln!(o, "keys = [{}]", list(keys));
                        }
                        if !update.is_empty() {
                            let _ = writeln!(o, "update = [{}]", list(update));
                        }
                    }
                }
                StepKind::DbSync {
                    url,
                    table,
                    keys,
                    update,
                    flag,
                    insert_when,
                    update_when,
                    delete_when,
                } => {
                    let list = |v: &[String]| -> String {
                        v.iter().map(|a| q(a)).collect::<Vec<_>>().join(", ")
                    };
                    let _ = writeln!(o, "url = {}", q(url));
                    let _ = writeln!(o, "table = {}", q(table));
                    if !keys.is_empty() {
                        let _ = writeln!(o, "keys = [{}]", list(keys));
                    }
                    if !update.is_empty() {
                        let _ = writeln!(o, "update = [{}]", list(update));
                    }
                    for (k, v, d) in [
                        ("flag", flag, "flag"),
                        ("insert-when", insert_when, "new"),
                        ("update-when", update_when, "changed"),
                        ("delete-when", delete_when, "deleted"),
                    ] {
                        if v != d {
                            let _ = writeln!(o, "{k} = {}", q(v));
                        }
                    }
                }
                StepKind::Select {
                    columns,
                    keep_unspecified,
                } => {
                    arr(&mut o, columns);
                    if *keep_unspecified {
                        let _ = writeln!(o, "keep-unspecified = true");
                    }
                }
                StepKind::Remove { columns } | StepKind::FromResult { columns } => {
                    arr(&mut o, columns)
                }
                StepKind::SetVariables { columns, defaults } => {
                    table(&mut o, columns);
                    if !defaults.is_empty() {
                        let items: Vec<String> = defaults
                            .iter()
                            .map(|(k, v)| format!("{} = {}", q(k), q(v)))
                            .collect();
                        let _ = writeln!(o, "defaults = {{ {} }}", items.join(", "));
                    }
                }
                StepKind::CopyField { from, to } => {
                    let _ = writeln!(o, "from = {}", q(from));
                    let _ = writeln!(o, "to = {}", q(to));
                }
                StepKind::SetConstant {
                    column,
                    value,
                    resolve,
                } => {
                    let _ = writeln!(o, "column = {}", q(column));
                    opt(&mut o, "value", value);
                    if *resolve {
                        let _ = writeln!(o, "resolve = true");
                    }
                }
                StepKind::Rename { columns } | StepKind::Constant { columns } => {
                    table(&mut o, columns)
                }
                StepKind::Cast { columns } => {
                    let v: Vec<(String, String)> = columns
                        .iter()
                        .map(|(c, t)| (c.clone(), type_text(*t)))
                        .collect();
                    table(&mut o, &v);
                }
                StepKind::Filter { condition } => {
                    let _ = writeln!(o, "condition = {}", q(condition));
                }
                StepKind::HopRowStatus {
                    cases,
                    otherwise,
                    string_fields,
                } => {
                    let entries = cases
                        .iter()
                        .map(|(condition, status)| {
                            format!("{{ condition = {}, status = {} }}", q(condition), q(status))
                        })
                        .collect::<Vec<_>>()
                        .join(", ");
                    let _ = writeln!(o, "cases = [{entries}]");
                    let _ = writeln!(o, "otherwise = {}", q(otherwise));
                    if !string_fields.is_empty() {
                        let entries = string_fields
                            .iter()
                            .map(|name| q(name))
                            .collect::<Vec<_>>()
                            .join(", ");
                        let _ = writeln!(o, "string-fields = [{entries}]");
                    }
                }
                StepKind::HopYearGuard {
                    field,
                    year,
                    footer_values,
                } => {
                    let _ = writeln!(o, "field = {}", q(field));
                    let _ = writeln!(o, "year = {}", q(year));
                    if !footer_values.is_empty() {
                        let entries = footer_values
                            .iter()
                            .map(|value| q(value))
                            .collect::<Vec<_>>()
                            .join(", ");
                        let _ = writeln!(o, "footer-values = [{entries}]");
                    }
                }
                StepKind::Calc { columns } => table(&mut o, columns),
                StepKind::Map {
                    column,
                    to,
                    values,
                    default,
                } => {
                    let _ = writeln!(o, "column = {}", q(column));
                    opt(&mut o, "to", to);
                    let items: Vec<String> = values
                        .iter()
                        .map(|(a, b)| format!("{} = {}", key(a), q(b)))
                        .collect();
                    let _ = writeln!(o, "values = {{ {} }}", items.join(", "));
                    opt(&mut o, "default", default);
                }
                StepKind::IfNull { columns, all } => {
                    if !columns.is_empty() {
                        table(&mut o, columns);
                    }
                    opt(&mut o, "all", all);
                }
                StepKind::Sort { columns, memory } => {
                    arr(&mut o, columns);
                    opt(&mut o, "memory", memory);
                }
                StepKind::GroupBy {
                    group,
                    aggregates,
                    memory,
                    ignore_field,
                } => {
                    if !group.is_empty() {
                        let items: Vec<String> = group.iter().map(|a| q(a)).collect();
                        let _ = writeln!(o, "group = [{}]", items.join(", "));
                    }
                    if !aggregates.is_empty() {
                        let items: Vec<String> = aggregates
                            .iter()
                            .map(|(a, b)| format!("{} = {}", key(a), q(b)))
                            .collect();
                        let _ = writeln!(o, "aggregates = {{ {} }}", items.join(", "));
                    }
                    opt(&mut o, "memory", memory);
                    opt(&mut o, "ignore-field", ignore_field);
                }
                StepKind::GroupByAll {
                    group,
                    aggregates,
                    memory,
                    line_number,
                    ignore_field,
                } => {
                    if !group.is_empty() {
                        let items: Vec<String> = group.iter().map(|a| q(a)).collect();
                        let _ = writeln!(o, "group = [{}]", items.join(", "));
                    }
                    if !aggregates.is_empty() {
                        let items: Vec<String> = aggregates
                            .iter()
                            .map(|(a, b)| format!("{} = {}", key(a), q(b)))
                            .collect();
                        let _ = writeln!(o, "aggregates = {{ {} }}", items.join(", "));
                    }
                    opt(&mut o, "memory", memory);
                    opt(&mut o, "line-number", line_number);
                    opt(&mut o, "ignore-field", ignore_field);
                }
                StepKind::Unique { columns } => {
                    if !columns.is_empty() {
                        arr(&mut o, columns);
                    }
                }
                StepKind::UniqueConsecutive {
                    columns,
                    count,
                    ignore_case,
                } => {
                    if !columns.is_empty() {
                        arr(&mut o, columns);
                    }
                    opt(&mut o, "count", count);
                    if !ignore_case.is_empty() {
                        let items: Vec<String> = ignore_case.iter().map(|v| q(v)).collect();
                        let _ = writeln!(o, "ignore-case = [{}]", items.join(", "));
                    }
                }
                StepKind::Join {
                    left,
                    right,
                    keys,
                    right_keys,
                    how,
                    memory,
                } => {
                    let _ = writeln!(o, "left = {}\nright = {}", q(left), q(right));
                    let list = |v: &[String]| -> String {
                        v.iter().map(|a| q(a)).collect::<Vec<_>>().join(", ")
                    };
                    if !keys.is_empty() {
                        let _ = writeln!(o, "keys = [{}]", list(keys));
                    }
                    if !right_keys.is_empty() {
                        let _ = writeln!(o, "right-keys = [{}]", list(right_keys));
                    }
                    if how != "inner" {
                        let _ = writeln!(o, "how = {}", q(how));
                    }
                    opt(&mut o, "memory", memory);
                }
                StepKind::Lookup {
                    from: _,
                    keys,
                    values,
                    defaults,
                    memory,
                    ..
                }
                | StepKind::DbLookup {
                    keys,
                    values,
                    defaults,
                    memory,
                    ..
                } => {
                    match &s.kind {
                        StepKind::Lookup { from, .. } => {
                            let _ = writeln!(o, "from = {}", q(from));
                        }
                        StepKind::DbLookup {
                            url, table, query, ..
                        } => {
                            let _ = writeln!(o, "url = {}", q(url));
                            opt(&mut o, "table", table);
                            opt(&mut o, "query", query);
                        }
                        _ => {}
                    }
                    let mut named = |k: &str, v: &[(String, String)]| {
                        if v.iter().all(|(a, b)| a == b) {
                            let items: Vec<String> = v.iter().map(|(a, _)| q(a)).collect();
                            let _ = writeln!(o, "{k} = [{}]", items.join(", "));
                        } else {
                            let items: Vec<String> = v
                                .iter()
                                .map(|(a, b)| format!("{} = {}", key(a), q(b)))
                                .collect();
                            let _ = writeln!(o, "{k} = {{ {} }}", items.join(", "));
                        }
                    };
                    named("keys", keys);
                    named("values", values);
                    if !defaults.is_empty() {
                        let items: Vec<String> = defaults
                            .iter()
                            .map(|(a, b)| format!("{} = {}", key(a), q(b)))
                            .collect();
                        let _ = writeln!(o, "defaults = {{ {} }}", items.join(", "));
                    }
                    if matches!(s.kind, StepKind::Lookup { first: true, .. }) {
                        let _ = writeln!(o, "keep = \"first\"");
                    }
                    opt(&mut o, "memory", memory);
                }
                StepKind::Switch {
                    column,
                    cases,
                    default,
                    contains,
                } => {
                    let _ = writeln!(o, "column = {}", q(column));
                    let items: Vec<String> = cases
                        .iter()
                        .map(|(a, b)| format!("{} = {}", key(a), q(b)))
                        .collect();
                    let _ = writeln!(o, "cases = {{ {} }}", items.join(", "));
                    opt(&mut o, "default", default);
                    if *contains {
                        let _ = writeln!(o, "contains = true");
                    }
                }
                StepKind::Append { head, tail, memory } => {
                    let _ = writeln!(o, "head = {}\ntail = {}", q(head), q(tail));
                    opt(&mut o, "memory", memory);
                }
                StepKind::Split {
                    column,
                    separator,
                    regex,
                    into,
                    keep,
                    append,
                } => {
                    let _ = writeln!(o, "column = {}", q(column));
                    let k = if *regex { "pattern" } else { "separator" };
                    let _ = writeln!(o, "{k} = {}", q(separator));
                    let items: Vec<String> = into.iter().map(|a| q(a)).collect();
                    let _ = writeln!(o, "into = [{}]", items.join(", "));
                    if *keep {
                        let _ = writeln!(o, "keep = true");
                    }
                    if *append {
                        let _ = writeln!(o, "append = true");
                    }
                }
                StepKind::Flatten { column, into } => {
                    let _ = writeln!(o, "column = {}", q(column));
                    let items: Vec<String> = into.iter().map(|a| q(a)).collect();
                    let _ = writeln!(o, "into = [{}]", items.join(", "));
                }
                StepKind::SplitRows {
                    column,
                    separator,
                    regex,
                    to,
                    number,
                    enclosure,
                } => {
                    let _ = writeln!(o, "column = {}", q(column));
                    let k = if *regex { "pattern" } else { "separator" };
                    let _ = writeln!(o, "{k} = {}", q(separator));
                    opt(&mut o, "to", to);
                    opt(&mut o, "number", number);
                    opt(&mut o, "enclosure", enclosure);
                }
                StepKind::DetectLastRow { column } => opt(&mut o, "column", column),
                StepKind::FileExists {
                    column,
                    result,
                    file_type,
                } => {
                    let _ = writeln!(o, "column = {}\nresult = {}", q(column), q(result));
                    opt(&mut o, "file-type", file_type);
                }
                StepKind::CloneRows {
                    count,
                    count_column,
                    flag,
                    number,
                } => {
                    if count_column.is_none() {
                        let _ = writeln!(o, "count = {count}");
                    }
                    opt(&mut o, "count-column", count_column);
                    opt(&mut o, "flag", flag);
                    opt(&mut o, "number", number);
                }
                StepKind::JsonExplode {
                    column,
                    path,
                    fields,
                    number,
                    keep_empty,
                    keep,
                } => {
                    let _ = writeln!(o, "column = {}", q(column));
                    opt(&mut o, "path", path);
                    if !fields.is_empty() {
                        let items: Vec<String> = fields
                            .iter()
                            .map(|(a, b)| format!("{} = {}", key(a), q(b)))
                            .collect();
                        let _ = writeln!(o, "fields = {{ {} }}", items.join(", "));
                    }
                    opt(&mut o, "number", number);
                    if !*keep_empty {
                        let _ = writeln!(o, "keep-empty = false");
                    }
                    if *keep {
                        let _ = writeln!(o, "keep = true");
                    }
                }
                StepKind::YamlFields { column, fields } => {
                    let _ = writeln!(o, "column = {}", q(column));
                    let items: Vec<String> = fields
                        .iter()
                        .map(|(a, b)| format!("{} = {}", key(a), q(b)))
                        .collect();
                    let _ = writeln!(o, "fields = {{ {} }}", items.join(", "));
                }
                StepKind::HopFieldSplit {
                    column,
                    separator,
                    enclosure,
                    escape,
                    into,
                    keep,
                } => {
                    let _ = writeln!(
                        o,
                        "column = {}\nseparator = {}\nenclosure = {}",
                        q(column),
                        q(separator),
                        q(enclosure)
                    );
                    opt(&mut o, "escape", escape);
                    let items: Vec<String> = into.iter().map(|v| q(v)).collect();
                    let _ = writeln!(o, "into = [{}]", items.join(", "));
                    if *keep {
                        let _ = writeln!(o, "keep = true");
                    }
                }
                StepKind::CsvFields { columns, header } => {
                    arr(&mut o, columns);
                    let _ = writeln!(o, "header = {header}");
                }
                StepKind::JsonGroup(config) => {
                    let config = toml::Value::try_from(config.as_ref())
                        .expect("JSON group config serializes");
                    let _ = writeln!(o, "config = {config}");
                }
                StepKind::Mask(columns) => {
                    o.push_str(&crate::mask::to_toml(columns, q));
                }
                StepKind::Sequence {
                    column,
                    start,
                    increment,
                    max,
                    reset,
                } => {
                    let _ = writeln!(o, "column = {}", q(column));
                    if *start != 1 {
                        let _ = writeln!(o, "start = {start}");
                    }
                    if *increment != 1 {
                        let _ = writeln!(o, "increment = {increment}");
                    }
                    if let Some(m) = max {
                        let _ = writeln!(o, "max = {m}");
                    }
                    if !reset.is_empty() {
                        let items: Vec<String> = reset.iter().map(|a| q(a)).collect();
                        let _ = writeln!(o, "reset = [{}]", items.join(", "));
                    }
                }
                StepKind::Pivot {
                    key: k,
                    group,
                    columns,
                    memory,
                }
                | StepKind::HopPivot {
                    key: k,
                    group,
                    columns,
                    memory,
                } => {
                    let _ = writeln!(o, "key = {}", q(k));
                    let one = |f: fn(&PivotColumn) -> &String| {
                        columns
                            .iter()
                            .all(|c| f(c) == f(&columns[0]))
                            .then(|| f(&columns[0]).clone())
                    };
                    let value = one(|c| &c.value);
                    let aggregate = one(|c| &c.aggregate);
                    opt(&mut o, "value", &value);
                    if let Some(a) = aggregate.as_ref().filter(|a| *a != "last") {
                        let _ = writeln!(o, "aggregate = {}", q(a));
                    }
                    let items: Vec<String> = columns
                        .iter()
                        .map(|c| {
                            let mut parts = vec![format!("key = {}", q(&c.key))];
                            if c.name != c.key {
                                parts.push(format!("name = {}", q(&c.name)));
                            }
                            if value.is_none() {
                                parts.push(format!("value = {}", q(&c.value)));
                            }
                            if aggregate.is_none() {
                                parts.push(format!("aggregate = {}", q(&c.aggregate)));
                            }
                            if parts.len() == 1 {
                                q(&c.key)
                            } else {
                                format!("{{ {} }}", parts.join(", "))
                            }
                        })
                        .collect();
                    let _ = writeln!(o, "columns = [{}]", items.join(", "));
                    if !group.is_empty() {
                        let items: Vec<String> = group.iter().map(|a| q(a)).collect();
                        let _ = writeln!(o, "group = [{}]", items.join(", "));
                    }
                    opt(&mut o, "memory", memory);
                }
                StepKind::Dimension(d) => {
                    let _ = writeln!(o, "url = {}\ntable = {}", q(&d.url), q(&d.table));
                    let mut named = |k: &str, v: &[(String, String)]| {
                        if v.is_empty() {
                            return;
                        }
                        if v.iter().all(|(a, b)| a == b) {
                            let items: Vec<String> = v.iter().map(|(a, _)| q(a)).collect();
                            let _ = writeln!(o, "{k} = [{}]", items.join(", "));
                        } else {
                            let items: Vec<String> = v
                                .iter()
                                .map(|(a, b)| format!("{} = {}", key(a), q(b)))
                                .collect();
                            let _ = writeln!(o, "{k} = {{ {} }}", items.join(", "));
                        }
                    };
                    named("keys", &d.keys);
                    named("fields", &d.fields);
                    named("update", &d.update);
                    named("update-all", &d.update_all);
                    let _ = writeln!(o, "key = {}", q(&d.key));
                    opt(&mut o, "output", &d.output);
                    opt(&mut o, "version", &d.version);
                    if d.valid_from != "date_from" {
                        let _ = writeln!(o, "valid-from = {}", q(&d.valid_from));
                    }
                    if d.valid_to != "date_to" {
                        let _ = writeln!(o, "valid-to = {}", q(&d.valid_to));
                    }
                    opt(&mut o, "date", &d.date);
                    if d.start != crate::dimension::START {
                        let _ = writeln!(o, "start = {}", q(&d.start));
                    }
                    if d.end != crate::dimension::END {
                        let _ = writeln!(o, "end = {}", q(&d.end));
                    }
                }
                StepKind::Diff {
                    reference,
                    compare,
                    keys,
                    values,
                    flag,
                    changes,
                    keep,
                    align,
                    memory,
                } => {
                    let list = |v: &[String]| -> String {
                        v.iter().map(|a| q(a)).collect::<Vec<_>>().join(", ")
                    };
                    let _ = writeln!(o, "reference = {}\ncompare = {}", q(reference), q(compare));
                    let _ = writeln!(o, "keys = [{}]", list(keys));
                    if !values.is_empty() {
                        let _ = writeln!(o, "values = [{}]", list(values));
                    }
                    if flag != "flag" {
                        let _ = writeln!(o, "flag = {}", q(flag));
                    }
                    opt(&mut o, "changes", changes);
                    if !keep.is_empty() {
                        let _ = writeln!(
                            o,
                            "keep = {{ {} }}",
                            keep.iter()
                                .map(|(a, b)| format!("{} = {}", q(a), q(b)))
                                .collect::<Vec<_>>()
                                .join(", ")
                        );
                    }
                    if *align {
                        let _ = writeln!(o, "align = true");
                    }
                    opt(&mut o, "memory", memory);
                }
                StepKind::KafkaInput(k) => {
                    let _ = writeln!(o, "servers = {}\ntopic = {}", q(&k.servers), q(&k.topic));
                    if k.latest {
                        let _ = writeln!(o, "from = \"latest\"");
                    }
                    if k.idle_ms != 5_000 {
                        let _ = writeln!(o, "idle-ms = {}", k.idle_ms);
                    }
                    if let Some(m) = k.max_ms {
                        let _ = writeln!(o, "max-ms = {m}");
                    }
                    if let Some(m) = k.max_rows {
                        let _ = writeln!(o, "max-rows = {m}");
                    }
                }
                StepKind::KafkaOutput(k) => {
                    let _ = writeln!(o, "servers = {}", q(&k.servers));
                    match &k.topic_column {
                        Some(c) => {
                            let _ = writeln!(o, "topic-column = {}", q(c));
                        }
                        None => {
                            let _ = writeln!(o, "topic = {}", q(&k.topic));
                        }
                    }
                    if let Some(key) = &k.key {
                        let _ = writeln!(o, "key = {}", q(key));
                    }
                    let _ = writeln!(o, "message = {}", q(&k.message));
                }
                StepKind::DbQuery(d) => {
                    let _ = writeln!(o, "url = {}", q(&d.url));
                    match &d.query_column {
                        Some(c) => {
                            let _ = writeln!(o, "query-column = {}", q(c));
                        }
                        None => {
                            let _ = writeln!(o, "query = {}", q(&d.query));
                        }
                    }
                    if !d.params.is_empty() {
                        let items: Vec<String> = d.params.iter().map(|a| q(a)).collect();
                        let _ = writeln!(o, "params = [{}]", items.join(", "));
                    }
                    if d.outer {
                        let _ = writeln!(o, "outer = true");
                    }
                    if d.execute {
                        let _ = writeln!(o, "execute = true");
                    }
                    if d.single_statement {
                        let _ = writeln!(o, "single-statement = true");
                    }
                    if d.literal_sql {
                        let _ = writeln!(o, "literal-sql = true");
                    }
                    opt(&mut o, "copy-expected-rows", &d.copy_expected_rows);
                    if d.drop_input {
                        let _ = writeln!(o, "keep-input = false");
                    }
                    for (k, c) in [
                        ("inserted", &d.inserted),
                        ("updated", &d.updated),
                        ("deleted", &d.deleted),
                        ("read", &d.read),
                    ] {
                        if let Some(c) = c {
                            let _ = writeln!(o, "{k} = {}", q(c));
                        }
                    }
                }
                StepKind::IfNullType { values } => {
                    let items: Vec<String> = values
                        .iter()
                        .map(|(a, b)| format!("{} = {}", key(a), q(b)))
                        .collect();
                    let _ = writeln!(o, "values = {{ {} }}", items.join(", "));
                }
                StepKind::Repeat { group, columns } => {
                    if !group.is_empty() {
                        let items: Vec<String> = group.iter().map(|a| q(a)).collect();
                        let _ = writeln!(o, "group = [{}]", items.join(", "));
                    }
                    let items: Vec<String> = columns
                        .iter()
                        .map(|c| match &c.take {
                            crate::repeat::Take::HopWhen { indicator, value } => format!(
                                "  {{ to = {}, from = {}, hop-indicator = {}, hop-value = {} }},",
                                q(&c.to),
                                q(&c.from),
                                q(indicator),
                                q(value)
                            ),
                            _ => format!(
                                "  {{ to = {}, from = {}, when = {} }},",
                                q(&c.to),
                                q(&c.from),
                                q(&c.take.text())
                            ),
                        })
                        .collect();
                    let _ = writeln!(o, "columns = [\n{}\n]", items.join("\n"));
                }
                StepKind::Window { group, columns } => {
                    table(&mut o, columns);
                    if !group.is_empty() {
                        let items: Vec<String> = group.iter().map(|a| q(a)).collect();
                        let _ = writeln!(o, "group = [{}]", items.join(", "));
                    }
                }
                StepKind::Unpivot { key: k, columns } => {
                    let _ = writeln!(o, "key = {}", q(k));
                    let value = columns
                        .iter()
                        .all(|c| c.2 == columns[0].2)
                        .then(|| columns[0].2.clone());
                    opt(&mut o, "value", &value);
                    let items: Vec<String> = columns
                        .iter()
                        .map(|(c, l, v)| {
                            if c == l && value.is_some() {
                                return q(c);
                            }
                            let mut parts = vec![format!("column = {}", q(c))];
                            if c != l {
                                parts.push(format!("key = {}", q(l)));
                            }
                            if value.is_none() {
                                parts.push(format!("value = {}", q(v)));
                            }
                            format!("{{ {} }}", parts.join(", "))
                        })
                        .collect();
                    let _ = writeln!(o, "columns = [{}]", items.join(", "));
                }
                StepKind::Validate { rules, all } => {
                    let _ = writeln!(o, "rules = [");
                    for r in rules {
                        let mut items = vec![format!("column = {}", q(&r.column))];
                        if r.required {
                            items.push("required = true".into());
                        }
                        if r.only_null {
                            items.push("only-null = true".into());
                        }
                        if let Some(t) = r.ty {
                            items.push(format!("type = {}", q(&type_text(t))));
                        }
                        for (k, v) in [
                            ("min", &r.min),
                            ("max", &r.max),
                            ("pattern", &r.pattern),
                            ("not-starts-with", &r.not_starts_with),
                            ("not-ends-with", &r.not_ends_with),
                            ("message", &r.message),
                        ] {
                            if let Some(v) = v {
                                items.push(format!("{k} = {}", q(v)));
                            }
                        }
                        for (k, v) in [("min-length", r.min_length), ("max-length", r.max_length)] {
                            if let Some(v) = v {
                                items.push(format!("{k} = {v}"));
                            }
                        }
                        if !r.allowed.is_empty() {
                            let a: Vec<String> = r.allowed.iter().map(|x| q(x)).collect();
                            items.push(format!("allowed = [{}]", a.join(", ")));
                        }
                        let _ = writeln!(o, "  {{ {} }},", items.join(", "));
                    }
                    let _ = writeln!(o, "]");
                    if *all {
                        let _ = writeln!(o, "all = true");
                    }
                }
                StepKind::DynamicDelay {
                    amount,
                    scale,
                    timeout_field,
                    scale_field,
                } => {
                    let _ = writeln!(o, "amount = {amount}\nscale = {scale}");
                    opt(&mut o, "timeout-field", timeout_field);
                    opt(&mut o, "scale-field", scale_field);
                }
                StepKind::Delay { millis } => {
                    let _ = writeln!(o, "millis = {millis}");
                }
                StepKind::Pass | StepKind::DetectEmpty | StepKind::ToResult => {}
                StepKind::DataGrid {
                    columns,
                    rows,
                    repeat,
                } => {
                    let line = |v: &[String]| -> String {
                        v.iter().map(|a| q(a)).collect::<Vec<_>>().join(", ")
                    };
                    let _ = writeln!(o, "columns = [{}]", line(columns));
                    let _ = writeln!(o, "rows = [");
                    for r in rows {
                        let _ = writeln!(o, "  [{}],", line(r));
                    }
                    let _ = writeln!(o, "]");
                    if *repeat != 1 {
                        let _ = writeln!(o, "repeat = {repeat}");
                    }
                }
                StepKind::RunEach(r) => {
                    match &r.file_column {
                        Some(c) => {
                            let _ = writeln!(o, "file-column = {}", q(c));
                        }
                        None => {
                            let _ = writeln!(o, "file = {}", q(&r.file));
                        }
                    }
                    for (k, v) in [("params", &r.params), ("values", &r.values)] {
                        if !v.is_empty() {
                            let items: Vec<String> = v
                                .iter()
                                .map(|(a, b)| format!("{} = {}", key(a), q(b)))
                                .collect();
                            let _ = writeln!(o, "{k} = {{ {} }}", items.join(", "));
                        }
                    }
                    opt(&mut o, "result", &r.result);
                    opt(&mut o, "errors", &r.errors);
                    opt(&mut o, "message", &r.message);
                    if !r.group.is_empty() {
                        let items: Vec<String> = r.group.iter().map(|a| q(a)).collect();
                        let _ = writeln!(o, "group = [{}]", items.join(", "));
                    }
                    if let Some(n) = r.group_size {
                        let _ = writeln!(o, "group-size = {n}");
                    }
                    if !r.results.is_empty() {
                        let items: Vec<String> = r
                            .results
                            .iter()
                            .map(|(c, t)| format!("{} = {}", key(c), q(&type_text(*t))))
                            .collect();
                        let _ = writeln!(o, "results = {{ {} }}", items.join(", "));
                    }
                }
                StepKind::Http(h) => {
                    let map = |o: &mut String, k: &str, v: &[(String, String)]| {
                        if !v.is_empty() {
                            let items: Vec<String> = v
                                .iter()
                                .map(|(a, b)| format!("{} = {}", key(a), q(b)))
                                .collect();
                            let _ = writeln!(o, "{k} = {{ {} }}", items.join(", "));
                        }
                    };
                    opt(&mut o, "url", &h.url);
                    opt(&mut o, "url-column", &h.url_column);
                    opt(&mut o, "method", &h.method);
                    opt(&mut o, "method-column", &h.method_column);
                    map(&mut o, "headers", &h.headers);
                    map(&mut o, "header-columns", &h.header_columns);
                    map(&mut o, "params", &h.params);
                    opt(&mut o, "body-column", &h.body_column);
                    opt(&mut o, "content-type", &h.content_type);
                    opt(&mut o, "result", &h.result);
                    opt(&mut o, "status", &h.status);
                    opt(&mut o, "time", &h.time);
                    for (key, value) in [
                        ("connect-timeout-ms", h.connect_timeout_ms),
                        ("read-timeout-ms", h.read_timeout_ms),
                    ] {
                        if let Some(value) = value {
                            let _ = writeln!(o, "{key} = {value}");
                        }
                    }
                    if h.no_retry {
                        let _ = writeln!(o, "no-retry = true");
                    }
                    if h.hide_endpoint {
                        let _ = writeln!(o, "hide-endpoint = true");
                    }
                    if h.fail_on_error {
                        let _ = writeln!(o, "fail-on-error = true");
                    }
                    if h.require_body {
                        let _ = writeln!(o, "require-body = true");
                    }
                    opt(&mut o, "response-headers", &h.response_headers);
                }
                StepKind::PropertiesInput { file, required } => {
                    let _ = writeln!(o, "file = {}", q(file));
                    if !*required {
                        o.push_str("required = false\n");
                    }
                }
                StepKind::FileList {
                    folder,
                    pattern,
                    regex,
                    exclude_regex,
                    subfolders,
                    types,
                    fail_if_none,
                    content,
                } => {
                    let _ = writeln!(o, "folder = {}", q(folder));
                    if pattern != "*" {
                        let _ = writeln!(o, "pattern = {}", q(pattern));
                    }
                    if let Some(r) = regex {
                        let _ = writeln!(o, "regex = {}", q(r));
                    }
                    if let Some(r) = exclude_regex {
                        let _ = writeln!(o, "exclude-regex = {}", q(r));
                    }
                    if *subfolders {
                        let _ = writeln!(o, "subfolders = true");
                    }
                    if *types != crate::flow::ListTypes::Files {
                        let _ = writeln!(o, "types = {}", q(types.name()));
                    }
                    if *fail_if_none {
                        let _ = writeln!(o, "fail-if-none = true");
                    }
                    if *content {
                        let _ = writeln!(o, "content = true");
                    }
                }
                StepKind::Abort { threshold, message } => {
                    if *threshold != 0 {
                        let _ = writeln!(o, "threshold = {threshold}");
                    }
                    opt(&mut o, "message", message);
                }
                StepKind::Log {
                    columns,
                    limit,
                    message,
                } => {
                    if !columns.is_empty() {
                        let c: Vec<String> = columns.iter().map(|a| q(a)).collect();
                        let _ = writeln!(o, "columns = [{}]", c.join(", "));
                    }
                    if let Some(n) = limit {
                        let _ = writeln!(o, "limit = {n}");
                    }
                    opt(&mut o, "message", message);
                }
            }
            if self.distribute.contains(&s.name) {
                let _ = writeln!(o, "send = \"distribute\"");
            }
            opt(&mut o, "note", &s.note);
        }
        for h in &self.hops {
            let _ = writeln!(o, "\n[[hops]]\nfrom = {}\nto = {}", q(&h.from), q(&h.to));
            if h.when != Route::Rows {
                let _ = writeln!(o, "when = {}", q(h.when.name()));
            }
        }
        write_canvas_notes(&mut o, &self.canvas_notes);
        write_setting_notes(&mut o, &self.setting_notes);
        write_source_comments(&mut o, &self.source_comments);
        let placed: Vec<_> = self
            .layout
            .iter()
            .filter(|(n, _)| self.steps.iter().any(|s| &s.name == n))
            .collect();
        if !placed.is_empty() {
            let _ = writeln!(o, "\n# Where the web UI's editor draws each step");
            let _ = writeln!(o, "[layout]");
            for (n, (x, y)) in placed {
                let _ = writeln!(o, "{} = [{x}, {y}]", key(n));
            }
        }
        o
    }

    /// The hops, with the order written standing in for missing hops.
    pub fn links(&self) -> Vec<HopDef> {
        if !self.hops.is_empty() {
            return self.hops.clone();
        }
        self.steps
            .windows(2)
            .map(|w| HopDef {
                from: w[0].name.clone(),
                to: w[1].name.clone(),
                when: Route::Rows,
            })
            .collect()
    }

    /// The steps in an order where every step comes after the steps it
    /// gets rows from; checks the shape of the graph: inputs start it,
    /// outputs end it, no loops, every step connected, routes that fit
    /// their step.
    pub fn order(&self) -> Result<Vec<&StepDef>, String> {
        let links = self.links();
        let step = |n: &str| self.steps.iter().find(|s| s.name == n).expect("checked");
        let incoming = |n: &str| links.iter().filter(|h| h.to == n).count();
        let outgoing = |n: &str| {
            links
                .iter()
                .filter(|h| h.from == n && matches!(h.when, Route::Rows | Route::True))
                .count()
        };
        for s in &self.steps {
            let (i, o) = (incoming(&s.name), outgoing(&s.name));
            let ty = s.kind.type_name();
            if s.kind.is_input() && i > 0 {
                return Err(format!(
                    "step `{}` ({ty}) reads data, so no hop can lead to it",
                    s.name
                ));
            }
            if !s.kind.is_input() && i == 0 {
                return Err(format!(
                    "no rows reach step `{}` ({ty}); add a hop from an earlier step, for example\n\n[[hops]]\nfrom = \"...\"\nto = {}",
                    s.name,
                    q(&s.name)
                ));
            }
            if s.kind.is_output() && links.iter().any(|h| h.from == s.name) {
                return Err(format!(
                    "step `{}` ({ty}) writes data, so no hop can start from it",
                    s.name
                ));
            }
            if !s.kind.is_output() && o == 0 && !s.kind.may_end_branch() {
                return Err(format!(
                    "the rows of step `{}` ({ty}) go nowhere; add a hop to an output (or end the branch with a `pass` step to drop them on purpose)",
                    s.name
                ));
            }
        }
        for s in &self.steps {
            let second = match &s.kind {
                StepKind::Join { left, right, .. } => Some((Some(left.as_str()), right.as_str())),
                StepKind::Lookup { from, .. } => Some((None, from.as_str())),
                StepKind::Append { head, tail, .. } => Some((Some(head.as_str()), tail.as_str())),
                StepKind::Diff {
                    reference, compare, ..
                } => Some((Some(reference.as_str()), compare.as_str())),
                _ => None,
            };
            let Some((first, second)) = second else {
                continue;
            };
            let ty = s.kind.type_name();
            let froms: Vec<&str> = links
                .iter()
                .filter(|h| h.to == s.name)
                .map(|h| h.from.as_str())
                .collect();
            let hop = |from: &str| format!("[[hops]]\nfrom = {}\nto = {}", q(from), q(&s.name));
            for need in first.into_iter().chain([second]) {
                if !self.steps.iter().any(|x| x.name == need) {
                    let hint = closest(need, self.steps.iter().map(|x| x.name.as_str()))
                        .map(|c| format!(" (did you mean `{c}`?)"))
                        .unwrap_or_default();
                    return Err(format!(
                        "step `{}` ({ty}) names step `{need}`, which does not exist{hint}",
                        s.name
                    ));
                }
                if froms.iter().filter(|f| **f == need).count() != 1 {
                    return Err(format!(
                        "step `{}` ({ty}) needs one hop from `{need}`:\n\n{}",
                        s.name,
                        hop(need)
                    ));
                }
            }
            match first {
                Some(left) => {
                    if let Some(other) = froms.iter().find(|f| **f != left && **f != second) {
                        return Err(format!(
                            "step `{}` ({ty}) gets rows only from `{left}` and `{second}`, not from `{other}`; put a merge step in front if several steps feed one side",
                            s.name
                        ));
                    }
                }
                None => {
                    if froms.len() < 2 {
                        return Err(format!(
                            "step `{}` (lookup) needs main rows besides the lookup table from `{second}`; add a hop from the main step:\n\n{}",
                            s.name,
                            hop("...")
                        ));
                    }
                }
            }
        }
        for s in &self.steps {
            let StepKind::Switch { cases, default, .. } = &s.kind else {
                continue;
            };
            let targets: Vec<&str> = links
                .iter()
                .filter(|h| h.from == s.name && h.when == Route::Rows)
                .map(|h| h.to.as_str())
                .collect();
            let named: Vec<&str> = cases
                .iter()
                .map(|(_, t)| t.as_str())
                .chain(default.as_deref())
                .collect();
            for t in &named {
                if !targets.contains(t) {
                    let hint = match closest(t, targets.iter().copied()) {
                        Some(c) => format!(" (did you mean `{c}`?)"),
                        None if !targets.is_empty() => {
                            format!(" (its hops lead to: {})", targets.join(", "))
                        }
                        None => String::new(),
                    };
                    return Err(format!(
                        "step `{}` (switch) sends rows to `{t}`, but no hop leads there from it{hint}; add\n\n[[hops]]\nfrom = {}\nto = {}",
                        s.name,
                        q(&s.name),
                        q(t)
                    ));
                }
            }
            if let Some(t) = targets.iter().find(|t| !named.contains(t)) {
                return Err(format!(
                    "step `{}` (switch) has a hop to `{t}`, but no case and not `default` names it",
                    s.name
                ));
            }
        }
        for h in &links {
            let from = step(&h.from);
            match h.when {
                Route::True | Route::False if !matches!(from.kind, StepKind::Filter { .. }) => {
                    return Err(format!(
                        "hop `{}` -> `{}`: `when = \"{}\"` needs a filter step; `{}` is {}",
                        h.from,
                        h.to,
                        h.when.name(),
                        h.from,
                        from.kind.type_name()
                    ));
                }
                Route::Error if from.kind.is_output() => {
                    return Err(format!(
                        "hop `{}` -> `{}`: an output has no error route",
                        h.from, h.to
                    ));
                }
                _ => {}
            }
            if h.from == h.to {
                return Err(format!(
                    "hop `{}` -> `{}` leads back to the same step",
                    h.from, h.to
                ));
            }
        }
        // Kahn's algorithm, keeping the written order among ready steps.
        let mut left: Vec<usize> = self.steps.iter().map(|s| incoming(&s.name)).collect();
        let mut done = vec![false; self.steps.len()];
        let mut order = Vec::new();
        while order.len() < self.steps.len() {
            let Some(i) = (0..self.steps.len()).find(|&i| !done[i] && left[i] == 0) else {
                let names: Vec<&str> = (0..self.steps.len())
                    .filter(|&i| !done[i])
                    .map(|i| self.steps[i].name.as_str())
                    .collect();
                return Err(format!(
                    "the hops form a loop through: {}",
                    names.join(", ")
                ));
            };
            done[i] = true;
            let name = &self.steps[i].name;
            for h in links.iter().filter(|h| h.from == *name) {
                let j = self
                    .steps
                    .iter()
                    .position(|s| s.name == h.to)
                    .expect("checked");
                left[j] -= 1;
            }
            order.push(&self.steps[i]);
        }
        Ok(order)
    }
}

/// Replaces `${NAME}` (and `${NAME:-default}`) with values; errors list
/// every unknown name.
pub fn substitute(s: &str, lookup: &dyn Fn(&str) -> Option<String>) -> Result<String, Vec<String>> {
    substitute_only(s, lookup, |_| true)
}

pub(crate) fn substitute_only(
    s: &str,
    lookup: &dyn Fn(&str) -> Option<String>,
    selected: impl Fn(&str) -> bool,
) -> Result<String, Vec<String>> {
    let mut out = String::new();
    let mut rest = s;
    let mut missing = Vec::new();
    while let Some(i) = rest.find("${") {
        out.push_str(&rest[..i]);
        let after = &rest[i + 2..];
        match after.find('}') {
            Some(j) => {
                let inner = after[..j].trim();
                // `${NAME:-default}`: the default when NAME has no value or
                // an empty one.
                let (name, default) = match inner.split_once(":-") {
                    Some((n, d)) => (n.trim(), Some(d)),
                    None => (inner, None),
                };
                if !selected(name) {
                    out.push_str(&rest[i..i + j + 3]);
                    rest = &after[j + 1..];
                    continue;
                }
                match (lookup(name), default) {
                    (Some(v), Some(d)) if v.is_empty() => out.push_str(d),
                    (Some(v), _) => out.push_str(&v),
                    (None, Some(d)) => out.push_str(d),
                    (None, None) => missing.push(name.to_string()),
                }
                rest = &after[j + 1..];
            }
            None => {
                out.push_str(&rest[i..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    if missing.is_empty() {
        Ok(out)
    } else {
        Err(missing)
    }
}

/// Resolves a relative path against the definition file's folder.
pub fn resolve_path(file: &str, base: &Path) -> PathBuf {
    let p = PathBuf::from(file);
    if p.is_relative() { base.join(p) } else { p }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_append_requires_keep_and_a_boolean() {
        let split = |options: &str| {
            format!(
                "[[steps]]\nname = 'split'\ntype = 'split'\ncolumn = 'x'\nseparator = ','\ninto = ['a']\n{options}\n"
            )
        };
        assert!(
            parse(&split("append = true"))
                .unwrap_err()
                .contains("requires `keep = true`")
        );
        assert!(
            parse(&split("keep = true\nappend = 'yes'"))
                .unwrap_err()
                .contains("`append` is true or false")
        );
        let def = parse(&split("keep = true\nappend = true")).unwrap();
        assert_eq!(parse(&def.to_toml()).unwrap().to_toml(), def.to_toml());
    }

    #[test]
    fn substitute_with_defaults() {
        let lookup = |n: &str| match n {
            "YM" => Some("202611".to_string()),
            "EMPTY" => Some(String::new()),
            _ => None,
        };
        assert_eq!(
            substitute("${YM:-0} ${EMPTY:-x} ${NONE:-out/dir} ${YM}", &lookup).unwrap(),
            "202611 x out/dir 202611"
        );
        assert_eq!(
            substitute("${A} ${B:-1} ${C}", &lookup).unwrap_err(),
            ["A", "C"]
        );
    }

    const SAMPLE: &str = r#"
name = "売上"
[parameters]
YM = "202611"
[[steps]]
name = "読込"
type = "csv_input"
file = "data/売上_${YM}.csv"
encoding = "Shift_JIS"
header = true
[[steps]]
name = "名前"
type = "rename"
columns = { "伝票番号" = "SALES_NO", "金額" = "AMOUNT" }
[[steps]]
name = "型"
type = "cast"
columns = { AMOUNT = "decimal(12,2)" }
[[steps]]
name = "条件"
type = "filter"
condition = "AMOUNT >= 0"
[[steps]]
name = "出力"
type = "excel-output"
file = "out.xlsx"
"#;

    #[test]
    fn flow_steps() {
        let d = parse(
            "[[steps]]\nname='g'\ntype='data-grid'\ncolumns=['a','b']\nrows=[['1','x'],[2,'']]\nrepeat=3\n\
             [[steps]]\nname='l'\ntype='log'\ncolumns=['a']\nlimit=5\nmessage='m'\n\
             [[steps]]\nname='e'\ntype='detect-empty'\n\
             [[steps]]\nname='x'\ntype='abort'\nthreshold=2\nmessage='止める'\n",
        )
        .unwrap();
        assert!(matches!(
            &d.steps[0].kind,
            StepKind::DataGrid { rows, repeat: 3, .. } if rows[1] == ["2", ""]
        ));
        assert_eq!(parse(&d.to_toml()).unwrap(), d);
        let e = parse(
            "[[steps]]\nname='g'\ntype='data-grid'\ncolumns=['a','b']\nrows=[['1']]\n\
             [[steps]]\nname='x'\ntype='abort'\n",
        )
        .unwrap_err();
        assert!(
            e.contains("row 1 has 1 values, but there are 2 columns (a, b)"),
            "{e}"
        );
    }

    #[test]
    fn incremental_options() {
        let input = |extra: &str| {
            parse(&format!(
                "[[steps]]\nname='i'\ntype='db-input'\nurl='x'\ntable='t'\n{extra}\n\
                 [[steps]]\nname='o'\ntype='csv-output'\nfile='o.csv'\n"
            ))
        };
        let d = input(
            "incremental='updated'\nincremental-key=['shop','no']\nlookback='30m'\n\
             incremental-nulls='every-run'",
        )
        .unwrap();
        assert!(matches!(
            &d.steps[0].kind,
            StepKind::DbInput { incremental_key, lookback: Some(l), nulls_every_run: true, .. }
                if incremental_key == &["shop", "no"] && l == "30m"
        ));
        assert_eq!(parse(&d.to_toml()).unwrap(), d);
        for (extra, want) in [
            ("lookback='30m'", "go with `incremental`"),
            ("incremental='u'\nlookback='2 weeks'", "\"30m\""),
            ("incremental='u'\nincremental-nulls='always'", "every-run"),
        ] {
            let e = input(extra).unwrap_err();
            assert!(e.contains(want), "{extra}: {e}");
        }
    }

    #[test]
    fn database_steps() {
        let src = "[[steps]]\nname='a'\ntype='db-input'\nurl='${DWH_URL}'\ntable='public.sales'\n[[steps]]\nname='b'\ntype='db_output'\nurl='${DWH_URL}'\ntable='売上'\ntruncate=true\n";
        let d = parse(src).unwrap();
        assert_eq!(parse(&d.to_toml()).unwrap(), d);
        assert!(d.steps[0].kind.is_input() && d.steps[1].kind.is_output());
        let e = parse("[[steps]]\nname='a'\ntype='db-input'\nurl='x'").unwrap_err();
        assert!(e.contains("either `query`"), "{e}");
        let e = parse("[[steps]]\nname='a'\ntype='db-output'\nurl='x'\ntabel='t'").unwrap_err();
        assert!(e.contains("did you mean `table`?"), "{e}");

        let base = "[[steps]]\nname='i'\ntype='csv-input'\nfile='a.csv'\n[[steps]]\nname='o'\ntype='db-output'\nurl='x'\ntable='t'\n";
        let d = parse(&format!(
            "{base}stage='@DB.PUBLIC.S/prefix'\nstage-url='s3://bucket/prefix'"
        ))
        .unwrap();
        assert_eq!(parse(&d.to_toml()).unwrap(), d);
        assert!(
            parse(&format!("{base}stage='@DB.PUBLIC.S'"))
                .unwrap_err()
                .contains("must be specified together")
        );
        assert!(
            parse(&format!("{base}stage-url='s3://bucket'"))
                .unwrap_err()
                .contains("must be specified together")
        );
        let d = parse(&format!(
            "{base}mode='upsert'\nkeys=['伝票番号']\nupdate=['金額']"
        ))
        .unwrap();
        assert!(matches!(
            &d.steps[1].kind,
            StepKind::DbOutput { mode: Some(MergeMode::Upsert), keys, update, .. }
                if keys == &["伝票番号"] && update == &["金額"]
        ));
        assert_eq!(parse(&d.to_toml()).unwrap(), d);
        // No keys: the table's primary key, found when the step runs.
        let d = parse(&format!("{base}mode='insert-new'")).unwrap();
        assert!(matches!(
            &d.steps[1].kind,
            StepKind::DbOutput { mode: Some(MergeMode::InsertNew), keys, .. } if keys.is_empty()
        ));
        assert_eq!(parse(&d.to_toml()).unwrap(), d);
        for (extra, want) in [
            ("mode='upsret'\nkeys=['k']", "did you mean `upsert`?"),
            (
                "mode='insert-new'\nupdate=['v']",
                "mode = \"insert-new\" does not use `update`",
            ),
            (
                "mode='delete'\nkeys=['k']\ntruncate=true",
                "has nothing to match",
            ),
            ("keys=['k']", "are for mode"),
            (
                "mode='delete'\nkeys=['k']\nupdate=['v']",
                "does not use `update`",
            ),
        ] {
            let e = parse(&format!("{base}{extra}")).unwrap_err();
            assert!(e.contains(want), "{extra}: {e}");
        }
    }

    #[test]
    fn parse_and_round_trip() {
        let d = parse(SAMPLE).unwrap();
        assert_eq!(d.name, "売上");
        assert_eq!(d.parameters, [("YM".to_string(), "202611".to_string())]);
        assert_eq!(d.steps.len(), 5);
        assert!(matches!(
            &d.steps[0].kind,
            StepKind::CsvInput {
                header: Some(true),
                ..
            }
        ));
        assert_eq!(
            d.steps[1].kind,
            StepKind::Rename {
                columns: vec![
                    ("伝票番号".into(), "SALES_NO".into()),
                    ("金額".into(), "AMOUNT".into())
                ]
            }
        );
        let again = parse(&d.to_toml()).unwrap();
        assert_eq!(again, d);
        assert_eq!(d.order().unwrap().len(), 5);
    }

    #[test]
    fn friendly_errors() {
        for (src, msg) in [
            (
                "[[steps]]\nname='a'\ntype='csv-inptu'\nfile='x'",
                "did you mean `csv-input`?",
            ),
            (
                "[[steps]]\nname='a'\ntype='select'\ncolums=['x']",
                "did you mean `columns`?",
            ),
            (
                "[[steps]]\nname='a'\ntype='select'",
                "a select step needs `columns`",
            ),
            ("nmae='x'", "did you mean `name`?"),
            ("name='x'", "no steps"),
            (
                "[[steps]]\nname='a'\ntype='cast'\ncolumns={x='money'}",
                "unknown type `money`",
            ),
            (
                "[[steps]]\nname='a'\ntype='filter'\ncondition='x >'",
                "condition: a column or value is missing",
            ),
            (
                "[[steps]]\nname='a'\ntype='pass'\n[[steps]]\nname='a'\ntype='pass'",
                "same name",
            ),
            (
                "[[steps]]\nname='読込'\ntype='pass'\n[[hops]]\nfrom='読み込み'\nto='読込'",
                "no step named",
            ),
            ("name = ", "not a valid definition file"),
        ] {
            let e = parse(src).unwrap_err();
            assert!(e.contains(msg), "{src}: {e}");
        }
    }

    #[test]
    fn pivot_entries() {
        let d = parse(
            "[[steps]]\nname='p'\ntype='pivot'\nkey='月'\nvalue='金額'\ncolumns=['4月', { key='5月', name='5月計', aggregate='sum' }]\n\
             [[steps]]\nname='u'\ntype='unpivot'\nkey='月'\ncolumns=[{ column='4月', value='金額' }, { column='5月計', key='5月', value='金額' }, { column='件数', key='5月', value='数' }]",
        )
        .unwrap();
        let StepKind::Pivot { columns, .. } = &d.steps[0].kind else {
            panic!("pivot")
        };
        assert_eq!(columns[1].name, "5月計");
        assert_eq!(columns[1].aggregate, "sum");
        assert_eq!(columns[0].aggregate, "last");
        let StepKind::Unpivot { columns, .. } = &d.steps[1].kind else {
            panic!("unpivot")
        };
        assert_eq!(columns[0], ("4月".into(), "4月".into(), "金額".into()));
        assert_eq!(parse(&d.to_toml()).unwrap(), d);
        for (src, msg) in [
            (
                "type='pivot'\nkey='月'\ncolumns=['4月']",
                "needs a value column",
            ),
            (
                "type='pivot'\nkey='月'\nvalue='x'\naggregate='sun'\ncolumns=['4月']",
                "did you mean `sum`",
            ),
            (
                "type='unpivot'\nkey='月'\ncolumns=[{ key='4月' }]",
                "needs `column`",
            ),
        ] {
            let e = parse(&format!("[[steps]]\nname='p'\n{src}")).unwrap_err();
            assert!(e.contains(msg), "{src}: {e}");
        }
    }

    #[test]
    fn layout_round_trip() {
        let src = "[[steps]]\nname='入力'\ntype='csv-input'\nfile='a.csv'\n[[steps]]\nname='out'\ntype='csv-output'\nfile='b.csv'\n[layout]\n'入力' = [40, 120]\nout = [240.4, 120]\ngone = [0, 0]\n";
        let d = parse(src).unwrap();
        assert!(d.layout.contains(&("gone".to_string(), (0, 0))));
        assert!(d.layout.contains(&("入力".to_string(), (40, 120))));
        assert!(d.layout.contains(&("out".to_string(), (240, 120))));
        let text = d.to_toml();
        // Steps that are gone are not written back.
        assert!(!text.contains("gone"), "{text}");
        assert!(text.contains("[layout]\n\"入力\" = [40, 120]"), "{text}");
        let again = parse(&text).unwrap();
        assert_eq!(again.steps, d.steps);
        assert_eq!(again.layout.len(), 2);
        for bad in [
            "[layout]\nout = 3\n",
            "[layout]\nout = ['a', 1]\n",
            "layout = 1\n",
        ] {
            assert!(
                parse(&format!("[[steps]]\nname='out'\ntype='pass'\n{bad}")).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn graphs() {
        let steps = "[[steps]]\nname='in'\ntype='csv-input'\nfile='a.csv'\n[[steps]]\nname='f'\ntype='filter'\ncondition='x > 1'\nsend='distribute'\n[[steps]]\nname='a'\ntype='csv-output'\nfile='a'\n[[steps]]\nname='b'\ntype='csv-output'\nfile='b'\n";
        let d = parse(&format!(
            "{steps}[[hops]]\nfrom='f'\nto='b'\nwhen='false'\n[[hops]]\nfrom='in'\nto='f'\n[[hops]]\nfrom='f'\nto='a'\n"
        ))
        .unwrap();
        let names: Vec<_> = d.order().unwrap().iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["in", "f", "a", "b"]);
        assert_eq!(parse(&d.to_toml()).unwrap(), d);
        assert!(d.distribute.contains("f"));

        let e = parse(&format!(
            "{steps}[[hops]]\nfrom='in'\nto='f'\n[[hops]]\nfrom='f'\nto='a'\n"
        ))
        .unwrap()
        .order()
        .unwrap_err();
        assert!(e.contains("no rows reach step `b`"), "{e}");
        let e = parse(&format!(
            "{steps}[[hops]]\nfrom='in'\nto='f'\n[[hops]]\nfrom='f'\nto='a'\n[[hops]]\nfrom='in'\nto='b'\nwhen='true'\n"
        ))
        .unwrap()
        .order()
        .unwrap_err();
        assert!(e.contains("needs a filter step"), "{e}");
        let loopy = "[[steps]]\nname='in'\ntype='csv-input'\nfile='a'\n[[steps]]\nname='p'\ntype='pass'\n[[steps]]\nname='q'\ntype='pass'\n[[steps]]\nname='o'\ntype='csv-output'\nfile='o'\n[[hops]]\nfrom='in'\nto='p'\n[[hops]]\nfrom='p'\nto='q'\n[[hops]]\nfrom='q'\nto='p'\n[[hops]]\nfrom='q'\nto='o'\n";
        let e = parse(loopy).unwrap().order().unwrap_err();
        assert!(e.contains("loop through: p, q"), "{e}");
        let e = parse("[[steps]]\nname='a'\ntype='pass'\nsend='copies'").unwrap_err();
        assert!(e.contains("unknown `send"), "{e}");
    }

    #[test]
    fn substitution_and_types() {
        let look = |n: &str| (n == "YM").then(|| "202611".to_string());
        assert_eq!(substitute("a_${YM}.csv", &look).unwrap(), "a_202611.csv");
        assert_eq!(substitute("${X}${Y}", &look).unwrap_err(), ["X", "Y"]);
        assert_eq!(
            parse_type("DECIMAL(12, 2)").unwrap(),
            DataType::Decimal {
                precision: 12,
                scale: 2
            }
        );
        assert!(parse_type("decimal(2,5)").is_err());
    }
}
