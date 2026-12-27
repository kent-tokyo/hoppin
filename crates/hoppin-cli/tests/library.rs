//! The `hoppin` library as another crate uses it.
#![cfg(feature = "full")]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use hoppin::data::Value;
use hoppin::hop::{self, Definition, Readiness};
use hoppin::pipeline::{Pipeline, RunOptions};
use hoppin::workflow::Workflow;

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let dir = std::env::temp_dir().join(format!("hoppin-lib-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Folder(dir)
    }

    fn write(&self, name: &str, text: impl AsRef<[u8]>) -> PathBuf {
        let path = self.0.join(name);
        std::fs::write(&path, text).unwrap();
        path
    }

    fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.0.join(name)).unwrap()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(name)
}

const SALES: &str = r#"
name = "sales"

[parameters]
OUT = "out.csv"

[[steps]]
name = "read"
type = "csv-input"
file = "in.csv"

[[steps]]
name = "amount"
type = "cast"
columns = { amount = "integer" }

[[steps]]
name = "write"
type = "csv-output"
file = "${OUT}"
"#;

#[test]
fn a_pipeline_file_runs_with_parameters() {
    let dir = Folder::new("run");
    dir.write("in.csv", "code,amount\na,1\nb,2\n");
    let file = dir.write("sales.hoppin.toml", SALES);

    let pipeline = Pipeline::open(&file).unwrap();
    assert_eq!(pipeline.name(), "sales");
    let report = pipeline
        .run(&RunOptions::new().param("OUT", "other.csv"))
        .unwrap();
    assert_eq!((report.rows_read, report.rows_written), (2, 2));
    assert_eq!(report.steps[0].kind, "csv-input");
    assert_eq!(dir.read("other.csv"), "code,amount\na,1\nb,2\n");
    assert!(!dir.0.join("out.csv").exists());

    // The definition survives being saved as text.
    let again = Pipeline::parse(&pipeline.to_toml(), &dir.0).unwrap();
    let _ = again.run(&RunOptions::new()).unwrap();
    assert_eq!(dir.read("out.csv"), dir.read("other.csv"));
}

#[test]
fn values_come_from_an_environment_file() {
    let dir = Folder::new("env");
    dir.write("in.csv", "code,amount\na,1\n");
    let env = dir.write("test.env", "OUT=from-env.csv\n");
    let pipeline = Pipeline::parse(SALES, &dir.0).unwrap();
    let _ = pipeline
        .run(&RunOptions::new().use_env(false).env_file(env))
        .unwrap();
    assert!(dir.0.join("from-env.csv").exists());

    let missing = RunOptions::new().env_file(dir.0.join("none.env"));
    let e = pipeline.run(&missing).unwrap_err();
    assert!(e.message().contains("none.env"), "{e}");
}

#[test]
fn rejected_rows_are_reported_or_stop_the_run() {
    let dir = Folder::new("rejects");
    dir.write("in.csv", "code,amount\na,1\nb,many\n");
    let pipeline = Pipeline::parse(SALES, &dir.0).unwrap();

    let strict = RunOptions::new().fail_on_rejected(true);
    assert!(pipeline.run(&strict).is_err());
    assert!(!dir.0.join("out.csv").exists());

    let rejects = RunOptions::new().reject_file(dir.0.join("rejects.csv"));
    let report = pipeline.run(&rejects).unwrap();
    assert_eq!((report.rows_written, report.rows_rejected), (1, 1));
    assert_eq!(report.rejects.len(), 1);
    assert!(dir.read("rejects.csv").contains("many"));
}

#[test]
fn collect_returns_typed_rows_and_writes_nothing() {
    let dir = Folder::new("collect");
    dir.write("in.csv", "code,amount\na,1\n");
    let pipeline = Pipeline::parse(SALES, &dir.0).unwrap();
    let got = pipeline.collect("write", &RunOptions::new()).unwrap();
    assert_eq!(got.schema.names().collect::<Vec<_>>(), ["code", "amount"]);
    assert_eq!(got.rows, [vec![Value::Text("a".into()), Value::Int(1)]]);
    assert_eq!(got.report.rows_read, 1);
    assert!(!dir.0.join("out.csv").exists());

    let e = pipeline.collect("read", &RunOptions::new()).unwrap_err();
    assert!(e.message().contains("output steps: write"), "{e}");
    assert!(!dir.0.join("out.csv").exists());
}

#[test]
fn check_gives_the_columns_and_writes_nothing() {
    let dir = Folder::new("check");
    dir.write("in.csv", "code,amount\na,1\n");
    let pipeline = Pipeline::parse(SALES, &dir.0).unwrap();
    let check = pipeline.check(&RunOptions::new()).unwrap();
    let write = check.steps.iter().find(|s| s.name == "write").unwrap();
    assert_eq!(
        write.columns.names().collect::<Vec<_>>(),
        ["code", "amount"]
    );
    assert!(!dir.0.join("out.csv").exists());
}

#[test]
fn a_cancelled_run_writes_nothing() {
    let dir = Folder::new("cancel");
    dir.write("in.csv", "code,amount\na,1\n");
    let pipeline = Pipeline::parse(SALES, &dir.0).unwrap();
    let options = RunOptions::new().cancel_flag(Arc::new(AtomicBool::new(true)));
    let e = pipeline.run(&options).unwrap_err();
    assert!(e.message().contains("cancelled"), "{e}");
    assert!(!dir.0.join("out.csv").exists());
}

const NIGHTLY: &str = r#"
name = "nightly"

[[actions]]
name = "load"
type = "pipeline"
file = "sales.hoppin.toml"
"#;

#[test]
fn a_workflow_reports_success_and_failure() {
    let dir = Folder::new("workflow");
    dir.write("sales.hoppin.toml", SALES);
    let file = dir.write("nightly.hoppin.toml", NIGHTLY);
    let workflow = Workflow::open(&file).unwrap();
    assert_eq!(workflow.name(), "nightly");

    // No input file yet: the workflow runs and fails.
    let report = workflow.run(&RunOptions::new()).unwrap();
    assert!(!report.succeeded);
    let load = report.actions.iter().find(|a| a.name == "load").unwrap();
    assert!(!load.succeeded);
    assert!(load.message.contains("in.csv"), "{}", load.message);

    dir.write("in.csv", "code,amount\na,1\n");
    let again = Workflow::parse(&workflow.to_toml(), &dir.0).unwrap();
    assert!(again.run(&RunOptions::new()).unwrap().succeeded);
    assert_eq!(dir.read("out.csv"), "code,amount\na,1\n");
}

#[test]
fn the_wrong_kind_of_definition_says_what_to_use() {
    let e = Pipeline::parse(NIGHTLY, ".").unwrap_err();
    assert!(e.message().contains("Workflow"), "{e}");
    let e = Workflow::parse(SALES, ".").unwrap_err();
    assert!(e.message().contains("Pipeline"), "{e}");
    let e = Pipeline::open("no-such-file.toml").unwrap_err();
    assert!(e.message().contains("no-such-file.toml"), "{e}");
}

#[test]
fn a_hop_pipeline_is_imported_and_run() {
    let dir = Folder::new("hop");
    let hpl = dir.0.join("calc_add.hpl");
    std::fs::copy(fixture("hop/parity/calc_add.hpl"), &hpl).unwrap();
    let imported = hop::import(&hpl, &[]).unwrap();
    assert!(imported.runs.is_empty());
    let Definition::Pipeline(pipeline) = &imported.definition else {
        panic!("not a pipeline");
    };
    assert_eq!(pipeline.to_toml(), imported.definition.to_toml());
    let check = pipeline.check(&RunOptions::new()).unwrap();
    assert!(!check.steps.is_empty());
    assert_eq!(hop::imported_name("calc_add.hpl"), "calc_add.hoppin.toml");
}

#[test]
fn a_hop_project_is_analyzed_and_its_workflow_imported() {
    let project = fixture("hop/sales-project");
    let analysis = hop::analyze(&project, &[]).unwrap();
    assert!(analysis.unreadable.is_empty());
    assert_eq!(analysis.files.len(), 3);
    let main = analysis.files.iter().find(|f| f.is_workflow).unwrap();
    assert!(main.path.ends_with("main.hwf"));
    assert_ne!(main.readiness, Readiness::Ready);

    assert!(hop::analyze(project.join("none"), &[]).is_err());
    assert!(hop::import(project.join("none.hpl"), &[]).is_err());
}

#[test]
fn legacy_csv_and_a_database_stream_into_each_other() {
    use hoppin::csv::{ConvertOptions, CsvOptions, CsvReader, CsvSink, Row, TextEncoding};

    let dir = Folder::new("readers");
    let db_file = dir.write("shop.db", "");
    let mut out = Vec::new();
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let url = format!("sqlite:{}", db_file.display());
            let mut db = hoppin::db::Db::connect(&url).await.unwrap();
            assert_eq!(db.dialect(), hoppin::db::Dialect::Sqlite);
            db.execute("CREATE TABLE items (code TEXT, name TEXT)")
                .await
                .unwrap();
            db.execute("INSERT INTO items VALUES ('1', '東京')")
                .await
                .unwrap();
            let options = ConvertOptions {
                encoding: TextEncoding::ShiftJis,
                ..ConvertOptions::default()
            };
            let mut sink = CsvSink::new(&mut out, &options, "items.csv");
            let copied = db
                .copy_query("SELECT code, name FROM items", &mut sink)
                .await
                .unwrap();
            assert_eq!(copied.rows, 1);
        });

    let file = dir.write("items.csv", &out);
    let options = CsvOptions {
        encoding: Some(TextEncoding::ShiftJis),
        ..CsvOptions::default()
    };
    let mut reader = CsvReader::open(file, options).unwrap();
    assert_eq!(reader.headers(), ["code", "name"]);
    let Some(Ok(Row::Good(record))) = reader.next() else {
        panic!("no row");
    };
    assert_eq!(record.fields, ["1", "東京"]);
}

#[test]
fn an_excel_sheet_is_written_and_read() {
    use hoppin::data::{DataType, Field, RecordSink, Row, Schema};
    use hoppin::excel::{ExcelOptions, ExcelReader, XlsxOptions, XlsxSink};

    let dir = Folder::new("excel");
    let file = dir.0.join("out.xlsx");
    let mut sink = XlsxSink::create_with(&file, XlsxOptions::default()).unwrap();
    sink.begin(&Schema::new(vec![Field::new("名前", DataType::String)]))
        .unwrap();
    sink.write(&Row {
        row: 1,
        values: vec![Value::Text("東京".into())],
    })
    .unwrap();
    sink.finish().unwrap();
    let reader = ExcelReader::open(&file, ExcelOptions::default()).unwrap();
    assert_eq!(reader.headers(), ["名前"]);
    assert_eq!(reader.count(), 1);
}
