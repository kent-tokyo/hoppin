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

mod keys;
mod notes;
mod order;
mod parse;
mod subst;
mod write;

pub use keys::step_keys;
pub use notes::*;
pub use parse::{
    csv_enclosure, parse, parse_accept_findings, parse_sha256, parse_tags,
    validate_expected_file_name,
};
pub(crate) use parse::{list, parse_layout};
pub(crate) use subst::substitute_only;
pub use subst::{resolve_path, substitute};
use write::q;
pub use write::{write_accept_findings, write_functions, write_tags};

/// A pipeline definition.
#[derive(Debug, Clone, PartialEq)]
pub struct PipelineDef {
    pub name: String,
    pub description: Option<String>,
    /// Labels to find and group definitions by; not used when running.
    pub tags: Vec<String>,
    /// Design-check findings meant that way: `code@step`.
    pub accept_findings: Vec<String>,
    /// Roll back outputs if any row is rejected.
    pub fail_on_rejected: bool,
    /// Parameters and their default values, in file order.
    pub parameters: Vec<(String, String)>,
    /// `[functions]`: signature (`税込(金額)`) and expression, in file order.
    pub functions: Vec<(String, String)>,
    /// Files with more functions, shared by several pipelines.
    pub function_files: Vec<String>,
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
/// `structure`, `header-join` and `skip-total-rows` of a `csv-input`.
#[derive(Debug, Clone, PartialEq)]
pub struct ReportLayout {
    /// `auto`, or a rules file from `inspect --structure-out`.
    pub structure: String,
    pub header_join: Option<String>,
    pub skip_total_rows: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum StepKind {
    ReferenceInput(Box<crate::reference::Input>),
    ReferenceOutput(Box<crate::reference::Output>),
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
        /// Add a column with the full path of the file each row is from.
        file_name_column: Option<String>,
        /// Stop the run when a value holds this text.
        refuse_text: Option<String>,
        /// Drop the fields of a row beyond the header's columns.
        ignore_extra_fields: bool,
        /// A regular expression: files of a `*` pattern whose whole name
        /// matches are left out.
        exclude_files: Option<String>,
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
        /// Read a report-style file by its layout.
        report: Option<Box<ReportLayout>>,
    },
    ExcelInput {
        file: String,
        /// No longer used (`xlsx-reader = "calamine"`): `.xlsx` is read
        /// with elixcee either way.
        xlsx_calamine: bool,
        /// Sheet name (`None`: the first sheet).
        sheet: Option<String>,
        /// 1-based header row (`None`: detect; 0: no header).
        header_row: Option<u32>,
        /// Column names by position, replacing the sheet's; only these
        /// columns are read. Empty: keep the sheet's names.
        columns: Vec<String>,
        /// Of `columns`, those read as Apache Hop reads a String: a number
        /// cell keeps its decimal point (`5.0`).
        text_columns: Vec<String>,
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
        /// With `hop-compat`: the header is written when there are no rows.
        header_when_empty: bool,
        validate_csv: bool,
        quote_all: bool,
        min_rows: u64,
        null_token: Option<String>,
        /// Default UTF-8.
        encoding: Option<String>,
        /// Default `,`.
        delimiter: Option<String>,
        /// The column that names each row's file: `file` holds `{value}`
        /// where the column's value goes, and the column is not written.
        file_column: Option<String>,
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
    /// Hop JSON Output to a file (see [`crate::reliability::BlockFile`]).
    JsonBlockFile {
        file: String,
        options: Box<crate::reliability::JsonBlockOptions>,
        /// An empty file when there are no rows.
        create_empty: bool,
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
        /// Only the rows whose column is in this range.
        range: Option<crate::parquet::ParquetRange>,
    },
    ParquetOutput {
        file: String,
        /// `snappy` (default), `zstd` or `none`.
        compression: Option<String>,
        /// A new file after this many rows; `file` then holds `{split}`,
        /// which becomes `0001`, `0002`, ...
        rows_per_file: Option<u64>,
    },
    /// A fixed-width, DBF, Avro or Access file (see [`crate::formats`]).
    FormatInput(Box<crate::formats::FormatInput>),
    /// A fixed-width or Avro file.
    FormatOutput(Box<crate::formats::FormatOutput>),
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
        /// Verify exact source totals against staged numeric values before publication.
        sum_columns: Vec<String>,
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
        /// Snowflake: first delete the table's rows that have the same
        /// values in these columns as any new row.
        replace_by: Vec<String>,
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
    /// Dataset quality, analysis and generic extension operations.
    Reliability(Box<crate::reliability::Definition>),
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
        options: crate::join::LookupOptions,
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
    /// The rows as a table, changed with a SQL query.
    Sql(Box<crate::sql_step::SqlOptions>),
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
    /// One row per XML element found in a column, or in the file it names
    /// (see [`crate::xml::XmlExplode`]).
    XmlExplode {
        column: String,
        r#loop: String,
        fields: Vec<(String, String)>,
        from_file: bool,
    },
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
    /// A script run for each row (Hop's Modified JavaScript).
    JavaScript(Box<crate::javascript::JavaScriptConfig>),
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
    /// A Cypher statement on Neo4j per row (Hop's Neo4j Cypher).
    Cypher(Box<crate::neo4j::CypherOptions>),
    /// The entries of an LDAP search (Hop's LDAP Input).
    LdapInput(Box<crate::ldap::LdapInputOptions>),
    /// Rows written to an LDAP directory (Hop's LDAP Output).
    LdapOutput(Box<crate::ldap::LdapOutputOptions>),
    /// CSV files of nodes and relationships for `neo4j-admin import` (Hop's
    /// Neo4j Generate CSV).
    Neo4jCsv(Box<crate::neo4j_csv::Neo4jCsvOptions>),
    /// The documents of a MongoDB query (Hop's MongoDB Input).
    MongoInput(Box<crate::mongo::MongoInputOptions>),
    /// Rows written to a MongoDB collection (Hop's MongoDB Output).
    MongoOutput(Box<crate::mongo::MongoOutputOptions>),
    /// Read a ClickHouse table or query.
    ClickHouseInput(Box<crate::clickhouse::ClickHouseOptions>),
    /// Append rows to a ClickHouse table after the run succeeds.
    ClickHouseOutput(Box<crate::clickhouse::ClickHouseOptions>),
    /// Read a Firebird table or query.
    FirebirdInput(Box<crate::firebird::FirebirdOptions>),
    /// Append rows to a Firebird table after the run succeeds.
    FirebirdOutput(Box<crate::firebird::FirebirdOptions>),
    /// Read a Cassandra table or query.
    CassandraInput(Box<crate::cassandra::CassandraOptions>),
    /// Append rows to a Cassandra table after the run succeeds.
    CassandraOutput(Box<crate::cassandra::CassandraOptions>),
    /// Read a Dynamo table or query.
    DynamoInput(Box<crate::dynamodb::DynamoOptions>),
    /// Append rows to a Dynamo table after the run succeeds.
    DynamoOutput(Box<crate::dynamodb::DynamoOptions>),
    /// Read an Elasticsearch or OpenSearch index.
    ElasticInput(Box<crate::elasticsearch::ElasticOptions>),
    /// Index rows after the run succeeds.
    ElasticOutput(Box<crate::elasticsearch::ElasticOptions>),
    /// Read a Trino table or query.
    TrinoInput(Box<crate::trino::TrinoOptions>),
    /// Documents removed for each row (Hop's MongoDB Delete).
    MongoDelete(Box<crate::mongo::MongoDeleteOptions>),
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
    /// Reads the Parquet file each row names (Hop Parquet file input).
    ParquetRead {
        file_column: String,
        /// Columns of the file and the type each becomes.
        columns: Vec<(String, hoppin_core::data::DataType)>,
        /// Relative names are under this folder (set when the run starts).
        base_dir: std::path::PathBuf,
    },
    /// Send each row's file to an SFTP server.
    SftpUpload(Box<crate::sftp_upload::SftpUploadOptions>),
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
        /// Every column Apache Hop's Get File Names has, in its order.
        hop_columns: bool,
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
    "reference-input",
    "reference-output",
    "csv-output",
    "excel-output",
    "json-input",
    "json-output",
    "json-group-output",
    "json-block-output",
    "xml-output",
    "xml-input",
    "parquet-input",
    "parquet-output",
    "fixed-width-input",
    "fixed-width-output",
    "dbf-input",
    "avro-input",
    "avro-output",
    "arrow-input",
    "arrow-output",
    "regex-input",
    "sas-input",
    "spss-input",
    "stata-input",
    "shapefile-input",
    "geojson-input",
    "geopackage-input",
    "ltsv-input",
    "ltsv-output",
    "dbf-output",
    "ods-output",
    "access-input",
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
    "external-udf",
    "profile",
    "quality-gate",
    "fuzzy-cluster",
    "fuzzy-lookup",
    "text-chunk",
    "json-block",
    "schema-contract",
    "reconcile",
    "unit-convert",
    "hierarchy",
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
    "xml-explode",
    "yaml-fields",
    "csv-fields",
    "hop-field-split",
    "json-group",
    "javascript",
    "pivot",
    "hop-pivot",
    "unpivot",
    "window",
    "sql",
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
    "sftp-upload",
    "kafka-input",
    "kafka-output",
    "neo4j-cypher",
    "ldap-input",
    "ldap-output",
    "mongodb-input",
    "mongodb-output",
    "mongodb-delete",
    "clickhouse-input",
    "clickhouse-output",
    "firebird-input",
    "firebird-output",
    "cassandra-input",
    "cassandra-output",
    "dynamodb-input",
    "dynamodb-output",
    "elasticsearch-input",
    "elasticsearch-output",
    "trino-input",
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
            | StepKind::RunEach(_)
            | StepKind::SftpUpload(_)
            | StepKind::Cypher(_)
            | StepKind::LdapOutput(_)
            | StepKind::Neo4jCsv(_)
            | StepKind::MongoOutput(_)
            | StepKind::MongoDelete(_)
            | StepKind::ClickHouseOutput(_)
            | StepKind::FirebirdOutput(_)
            | StepKind::CassandraOutput(_)
            | StepKind::DynamoOutput(_)
            | StepKind::ElasticOutput(_) => true,
            StepKind::Reliability(c) => {
                matches!(&**c, crate::reliability::Definition::ExternalUdf(u) if u.transport!="wasm")
            }
            StepKind::DbQuery(d) => d.may_write(),
            StepKind::ClickHouseInput(c) => c
                .query
                .as_deref()
                .is_some_and(|q| !crate::clickhouse::reads_only(q)),
            // Trino takes any statement as the query.
            StepKind::TrinoInput(t) => t
                .query
                .as_deref()
                .is_some_and(|q| !crate::clickhouse::reads_only(q)),
            // `$out` and `$merge` stages write; `\u` could spell them.
            StepKind::MongoInput(m) => {
                let q = m.query.to_ascii_lowercase();
                m.pipeline && ["$out", "$merge", "\\u"].iter().any(|w| q.contains(w))
            }
            StepKind::Http(h) => {
                h.method_column.is_some()
                    || h.method.as_deref().is_some_and(|m| {
                        !["GET", "HEAD", "OPTIONS"].contains(&m.to_ascii_uppercase().as_str())
                    })
            }
            _ => false,
        }
    }

    /// The cargo feature this step needs that this build lacks.
    pub fn missing_feature(&self) -> Option<&'static str> {
        match self {
            StepKind::LdapInput(_) | StepKind::LdapOutput(_) if !cfg!(feature = "ldap") => {
                Some("ldap")
            }
            StepKind::MongoInput(_) | StepKind::MongoOutput(_) | StepKind::MongoDelete(_)
                if !cfg!(feature = "mongodb") =>
            {
                Some("mongodb")
            }
            StepKind::JavaScript(_) if !cfg!(feature = "javascript") => Some("javascript"),
            _ => None,
        }
    }

    pub fn type_name(&self) -> &'static str {
        match self {
            StepKind::ReferenceInput(_) => "reference-input",
            StepKind::ReferenceOutput(_) => "reference-output",
            StepKind::CsvInput { .. } => "csv-input",
            StepKind::ExcelInput { .. } => "excel-input",
            StepKind::CsvOutput { .. } => "csv-output",
            StepKind::ExcelOutput { .. } => "excel-output",
            StepKind::JsonInput { .. } => "json-input",
            StepKind::RestInput { .. } => "rest-input",
            StepKind::JsonOutput { .. } => "json-output",
            StepKind::JsonGroupFile { .. } => "json-group-output",
            StepKind::JsonBlockFile { .. } => "json-block-output",
            StepKind::XmlOutput { .. } => "xml-output",
            StepKind::XmlInput { .. } => "xml-input",
            StepKind::ParquetInput { .. } => "parquet-input",
            StepKind::ParquetOutput { .. } => "parquet-output",
            StepKind::FormatInput(i) => i.format.type_name(),
            StepKind::FormatOutput(o) => o.format.type_name(),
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
            StepKind::Reliability(c) => c.type_name(),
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
            StepKind::XmlExplode { .. } => "xml-explode",
            StepKind::YamlFields { .. } => "yaml-fields",
            StepKind::CsvFields { .. } => "csv-fields",
            StepKind::HopFieldSplit { .. } => "hop-field-split",
            StepKind::JsonGroup(_) => "json-group",
            StepKind::JavaScript(_) => "javascript",
            StepKind::Pivot { .. } => "pivot",
            StepKind::HopPivot { .. } => "hop-pivot",
            StepKind::Unpivot { .. } => "unpivot",
            StepKind::Window { .. } => "window",
            StepKind::Sql(_) => "sql",
            StepKind::Repeat { .. } => "repeat",
            StepKind::IfNullType { .. } => "if-null-type",
            StepKind::DbQuery(_) => "db-query",
            StepKind::Cypher(_) => "neo4j-cypher",
            StepKind::LdapInput(_) => "ldap-input",
            StepKind::LdapOutput(_) => "ldap-output",
            StepKind::Neo4jCsv(_) => "neo4j-csv",
            StepKind::MongoInput(_) => "mongodb-input",
            StepKind::MongoOutput(_) => "mongodb-output",
            StepKind::MongoDelete(_) => "mongodb-delete",
            StepKind::ClickHouseInput(_) => "clickhouse-input",
            StepKind::ClickHouseOutput(_) => "clickhouse-output",
            StepKind::FirebirdInput(_) => "firebird-input",
            StepKind::FirebirdOutput(_) => "firebird-output",
            StepKind::CassandraInput(_) => "cassandra-input",
            StepKind::CassandraOutput(_) => "cassandra-output",
            StepKind::DynamoInput(_) => "dynamodb-input",
            StepKind::DynamoOutput(_) => "dynamodb-output",
            StepKind::ElasticInput(_) => "elasticsearch-input",
            StepKind::ElasticOutput(_) => "elasticsearch-output",
            StepKind::TrinoInput(_) => "trino-input",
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
            StepKind::ParquetRead { .. } => "parquet-read",
            StepKind::SftpUpload(_) => "sftp-upload",
        }
    }

    /// For steps with two inputs: the step that feeds the second input.
    pub fn second_input(&self) -> Option<&str> {
        match self {
            StepKind::Join { right, .. } => Some(right),
            StepKind::Lookup { from, .. } => Some(from),
            StepKind::Reliability(c) => c.second_input(),
            StepKind::Append { tail, .. } => Some(tail),
            StepKind::Sql(o) => o.with.as_deref(),
            StepKind::Diff { compare, .. } => Some(compare),
            _ => None,
        }
    }

    /// The data file a step reads or writes, which may be remote.
    pub(crate) fn data_file(&self) -> Option<&str> {
        match self {
            StepKind::CsvInput { file, .. }
            | StepKind::ExcelInput { file, .. }
            | StepKind::CsvOutput { file, .. }
            | StepKind::ExcelOutput { file }
            | StepKind::JsonInput { file, .. }
            | StepKind::JsonOutput { file, .. }
            | StepKind::JsonGroupFile { file, .. }
            | StepKind::JsonBlockFile { file, .. }
            | StepKind::XmlOutput { file, .. }
            | StepKind::ParquetInput { file, .. }
            | StepKind::XmlInput { file, .. }
            | StepKind::ParquetOutput { file, .. } => Some(file),
            StepKind::ReferenceInput(i) => Some(&i.file),
            StepKind::ReferenceOutput(o) => Some(&o.file),
            StepKind::FormatInput(i) => Some(&i.file),
            StepKind::FormatOutput(o) => Some(&o.file),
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
            StepKind::FormatInput(i) => &i.headers,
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
            StepKind::ReferenceInput(_)
                | StepKind::CsvInput { .. }
                | StepKind::ExcelInput { .. }
                | StepKind::JsonInput { .. }
                | StepKind::ParquetInput { .. }
                | StepKind::FormatInput(_)
                | StepKind::XmlInput { .. }
                | StepKind::RestInput { .. }
                | StepKind::DbInput { .. }
                | StepKind::DataGrid { .. }
                | StepKind::FromResult { .. }
                | StepKind::FileList { .. }
                | StepKind::PropertiesInput { .. }
                | StepKind::KafkaInput(_)
                | StepKind::LdapInput(_)
                | StepKind::MongoInput(_)
                | StepKind::ClickHouseInput(_)
                | StepKind::FirebirdInput(_)
                | StepKind::CassandraInput(_)
                | StepKind::DynamoInput(_)
                | StepKind::ElasticInput(_)
                | StepKind::TrinoInput(_)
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
                | StepKind::ParquetRead { .. }
                | StepKind::RunEach(_)
                | StepKind::SftpUpload(_)
                | StepKind::KafkaOutput(_)
                | StepKind::Cypher(_)
                | StepKind::LdapOutput(_)
                | StepKind::Neo4jCsv(_)
                | StepKind::MongoOutput(_)
                | StepKind::MongoDelete(_)
        ) || matches!(self, StepKind::DbQuery(d) if d.execute)
    }

    pub fn is_output(&self) -> bool {
        matches!(
            self,
            StepKind::ReferenceOutput(_)
                | StepKind::CsvOutput { .. }
                | StepKind::ExcelOutput { .. }
                | StepKind::JsonOutput { .. }
                | StepKind::JsonGroupFile { .. }
                | StepKind::JsonBlockFile { .. }
                | StepKind::XmlOutput { .. }
                | StepKind::ParquetOutput { .. }
                | StepKind::FormatOutput(_)
                | StepKind::DbOutput { .. }
                | StepKind::DbSync { .. }
                | StepKind::ClickHouseOutput(_)
                | StepKind::FirebirdOutput(_)
                | StepKind::CassandraOutput(_)
                | StepKind::DynamoOutput(_)
                | StepKind::ElasticOutput(_)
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

#[cfg(test)]
#[path = "../tests/unit/definition_tests.rs"]
mod tests;
