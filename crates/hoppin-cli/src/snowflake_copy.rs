//! Load existing staged files with Snowflake COPY INTO.
use hoppin_core::data::{DataError, RecordSink, Row, Schema};
use hoppin_snowflake::staged_copy::{FileFormat, OnError, copy_sql_with_options};

const HELP: &str = "\
hoppin snowflake-copy --table DB.SCHEMA.TABLE --stage @DB.SCHEMA.STAGE[/path] --format csv|json|parquet|avro|orc|xml [--file NAME ...] [--execute]\n\
Without --execute prints the SQL. FILES are relative to the stage path;\n\
without --file Snowflake loads all eligible files under the stage path.\n\
--validate reports errors without loading. --on-error accepts abort, continue,\n\
skip-file, skip-file-N or skip-file-N%. Partial loads exit with status 1.\n\
Credentials come from HOPPIN_SNOWFLAKE_* environment variables.\n";

struct CsvReport {
    writer: csv::Writer<std::io::Stdout>,
    errors_index: Option<usize>,
    status_index: Option<usize>,
    has_errors: bool,
}
impl RecordSink for CsvReport {
    fn begin(&mut self, schema: &Schema) -> Result<(), DataError> {
        self.errors_index = schema
            .fields
            .iter()
            .position(|f| f.name.eq_ignore_ascii_case("errors_seen"));
        self.status_index = schema
            .fields
            .iter()
            .position(|f| f.name.eq_ignore_ascii_case("status"));
        self.writer
            .write_record(schema.names())
            .map_err(|e| DataError::new(Default::default(), e.to_string()))
    }
    fn write(&mut self, row: &Row) -> Result<Option<String>, DataError> {
        if let Some(value) = self.errors_index.and_then(|i| row.values.get(i)) {
            self.has_errors |= value.to_string().parse::<u64>().map_or(true, |n| n > 0);
        }
        if let Some(value) = self.status_index.and_then(|i| row.values.get(i)) {
            let status = value.to_string();
            self.has_errors |= status.eq_ignore_ascii_case("PARTIALLY_LOADED")
                || status.eq_ignore_ascii_case("LOAD_FAILED");
        }
        self.writer
            .write_record(row.values.iter().map(ToString::to_string))
            .map_err(|e| DataError::new(Default::default(), e.to_string()))?;
        Ok(None)
    }
    fn finish(&mut self) -> Result<(), DataError> {
        self.writer
            .flush()
            .map_err(|e| DataError::new(Default::default(), e.to_string()))
    }
}

pub fn run(args: &[String]) -> Result<u8, String> {
    let mut table = None;
    let mut stage = None;
    let mut format = None;
    let mut files = Vec::new();
    let mut execute = false;
    let mut on_error = None;
    let mut validate = false;
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let mut value = || {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{arg} needs a value"))
        };
        match arg.as_str() {
            "--help" | "-h" => {
                print!("{HELP}");
                return Ok(0);
            }
            "--table" => table = Some(value()?),
            "--stage" => stage = Some(value()?),
            "--format" => {
                let name = value()?;
                format = Some(
                    FileFormat::parse(&name)
                        .ok_or_else(|| format!("unknown file format {name}"))?,
                );
            }
            "--file" => files.push(value()?),
            "--execute" => execute = true,
            "--on-error" => on_error = Some(OnError::parse(&value()?)?),
            "--validate" => validate = true,
            _ => return Err(format!("unknown argument {arg}")),
        }
    }
    if validate && on_error.is_some() {
        return Err("--validate cannot be combined with --on-error".into());
    }
    let sql = copy_sql_with_options(
        &table.ok_or("--table is required")?,
        &stage.ok_or("--stage is required")?,
        &files,
        format.ok_or("--format is required")?,
        on_error.unwrap_or_default(),
        validate,
    )?;
    if !execute {
        println!("{sql}");
        return Ok(0);
    }
    let config = hoppin_snowflake::SnowflakeConfig::from_env().map_err(|e| e.to_string())?;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    rt.block_on(async {
        let mut session = hoppin_snowflake::connect(&config)
            .await
            .map_err(|e| e.to_string())?;
        let mut report = CsvReport {
            writer: csv::Writer::from_writer(std::io::stdout()),
            errors_index: None,
            status_index: None,
            has_errors: false,
        };
        let rows = session
            .copy_query(&sql, &mut report)
            .await
            .map_err(|e| e.to_string())?;
        Ok(u8::from(report.has_errors || (validate && rows > 0)))
    })
}
