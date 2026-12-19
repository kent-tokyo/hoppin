//! Load existing staged files with Snowflake COPY INTO.
use hoppin_core::data::{DataError, RecordSink, Row, Schema};
use hoppin_snowflake::staged_copy::{FileFormat, copy_sql};

const HELP: &str = "\
hoppin snowflake-copy --table DB.SCHEMA.TABLE --stage @DB.SCHEMA.STAGE[/path] --format csv|json|parquet|avro|orc|xml [--file NAME ...] [--execute]\n\
Without --execute prints the SQL. FILES are relative to the stage path;\n\
without --file Snowflake loads all eligible files under the stage path.\n\
Credentials come from HOPPIN_SNOWFLAKE_* environment variables.\n";

struct CsvReport(csv::Writer<std::io::Stdout>);
impl RecordSink for CsvReport {
    fn begin(&mut self, schema: &Schema) -> Result<(), DataError> {
        self.0
            .write_record(schema.names())
            .map_err(|e| DataError::new(Default::default(), e.to_string()))
    }
    fn write(&mut self, row: &Row) -> Result<Option<String>, DataError> {
        self.0
            .write_record(row.values.iter().map(ToString::to_string))
            .map_err(|e| DataError::new(Default::default(), e.to_string()))?;
        Ok(None)
    }
    fn finish(&mut self) -> Result<(), DataError> {
        self.0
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
            _ => return Err(format!("unknown argument {arg}")),
        }
    }
    let sql = copy_sql(
        &table.ok_or("--table is required")?,
        &stage.ok_or("--stage is required")?,
        &files,
        format.ok_or("--format is required")?,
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
        let mut report = CsvReport(csv::Writer::from_writer(std::io::stdout()));
        session
            .copy_query(&sql, &mut report)
            .await
            .map_err(|e| e.to_string())?;
        Ok(0)
    })
}
