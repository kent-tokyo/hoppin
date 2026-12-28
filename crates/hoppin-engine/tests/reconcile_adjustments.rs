use hoppin_core::data::{DataType, Field, Row, Schema, Value};
use hoppin_engine::{
    definition::{self, StepKind},
    reliability,
    transform::Transform,
};
fn step(extra: &str) -> Box<dyn Transform + Send> {
    let d=definition::parse(&format!("[[steps]]\nname='check'\ntype='reconcile'\nfrom='other'\nmetrics=['count','sum:amount']\n{extra}")).unwrap();
    let StepKind::Reliability(c) = &d.steps[0].kind else {
        panic!()
    };
    reliability::build(c).unwrap()
}
fn schema() -> Schema {
    Schema::new(vec![Field::new("amount", DataType::String)])
}
fn row(n: u64, v: &str) -> Row {
    Row {
        row: n,
        values: vec![Value::Text(v.into())],
    }
}
#[test]
fn reports_input_exclusions_expectation_and_output_without_hiding_adjustments() {
    let mut s = step(
        "excluded={count='1','sum:amount'='-10'}\nexclusion-reason='Removed one refund record after review'",
    );
    s.second_input(&schema()).unwrap();
    let out = s.output_schema(&schema()).unwrap();
    s.apply(row(1, "150")).unwrap();
    s.apply(row(2, "-10")).unwrap();
    s.apply_second(row(1, "150")).unwrap();
    let rows = s.finish().unwrap().collect::<Result<Vec<_>, _>>().unwrap();
    let amount = &rows[1];
    let v = |name| amount.values[out.index_of(name).unwrap()].to_string();
    assert_eq!(v("input"), "140");
    assert_eq!(v("excluded"), "-10");
    assert_eq!(v("expected"), "150");
    assert_eq!(v("output"), "150");
    assert_eq!(v("difference"), "0");
    assert_eq!(v("status"), "pass");
    assert!(v("exclusion_reason").contains("refund"));
}
#[test]
fn adjustments_are_validated_and_cannot_suppress_unexplained_mismatches() {
    for extra in [
        "excluded={count='1'}",
        "excluded={missing='1'}\nexclusion-reason='x'",
        "excluded-rows=1\nexcluded={count='1'}\nexclusion-reason='x'",
    ] {
        assert!(definition::parse(&format!("[[steps]]\nname='check'\ntype='reconcile'\nfrom='other'\nmetrics=['count']\n{extra}")).is_err());
    }
    for count in ["-1", "0.5"] {
        let mut s = step(&format!(
            "excluded={{count='{count}'}}\nexclusion-reason='x'"
        ));
        s.second_input(&schema()).unwrap();
        assert!(s.output_schema(&schema()).is_err());
    }
    let mut s = step("excluded={count='2'}\nexclusion-reason='x'");
    s.second_input(&schema()).unwrap();
    s.output_schema(&schema()).unwrap();
    s.apply(row(1, "10")).unwrap();
    assert!(s.finish().is_err());
    let mut s =
        step("excluded={count='1','sum:amount'='10'}\nexclusion-reason='one known excluded row'");
    s.second_input(&schema()).unwrap();
    s.output_schema(&schema()).unwrap();
    s.apply(row(1, "10")).unwrap();
    s.apply(row(2, "20")).unwrap();
    s.apply_second(row(1, "19")).unwrap();
    assert!(s.finish().is_err());
    let mut all = step("");
    all.second_input(&schema()).unwrap();
    all.output_schema(&schema()).unwrap();
    all.apply(row(1, "10")).unwrap();
    all.apply(row(2, "20")).unwrap();
    all.apply_second(row(1, "19")).unwrap();
    let error = all.finish().err().unwrap().message;
    assert!(error.contains("count:"));
    assert!(error.contains("sum:amount:"));
    assert!(error.contains("expected 30"));
}

#[test]
fn failed_reconciliation_rolls_back_database_and_report_outputs_together() {
    use hoppin_engine::runner::{RunOptions, run};
    let d = tempfile::tempdir().unwrap();
    let db = d.path().join("publication.db");
    let url = format!("sqlite://{}?mode=rwc", db.display());
    let conn = rusqlite::Connection::open(&db).unwrap();
    conn.execute_batch(
        "CREATE TABLE published (amount DECIMAL(12,2)); INSERT INTO published VALUES (99);",
    )
    .unwrap();
    drop(conn);
    std::fs::write(d.path().join("report.csv"), "old report").unwrap();
    let text = r#"
name='reconciled publication'
[[steps]]
name='input'
type='data-grid'
columns=['amount']
rows=[['10']]
[[steps]]
name='reference'
type='data-grid'
columns=['amount']
rows=[['11']]
[[steps]]
name='check'
type='reconcile'
from='reference'
metrics=['count','sum:amount']
[[steps]]
name='database'
type='db-output'
url='${DB}'
table='published'
truncate=true
sum-columns=['amount']
[[steps]]
name='report'
type='csv-output'
file='report.csv'
[[hops]]
from='input'
to='database'
[[hops]]
from='input'
to='check'
[[hops]]
from='reference'
to='check'
[[hops]]
from='check'
to='report'
"#;
    let opts = RunOptions {
        base_dir: d.path().into(),
        params: vec![("DB".into(), url)],
        ..Default::default()
    };
    assert!(run(&definition::parse(text).unwrap(), &opts).is_err());
    let conn = rusqlite::Connection::open(&db).unwrap();
    assert_eq!(
        conn.query_row("SELECT amount FROM published", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        99
    );
    drop(conn);
    assert_eq!(
        std::fs::read_to_string(d.path().join("report.csv")).unwrap(),
        "old report"
    );
    run(
        &definition::parse(&text.replace("rows=[['11']]", "rows=[['10']]")).unwrap(),
        &opts,
    )
    .unwrap();
    let conn = rusqlite::Connection::open(&db).unwrap();
    assert_eq!(
        conn.query_row("SELECT amount FROM published", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        10
    );
    assert!(
        std::fs::read_to_string(d.path().join("report.csv"))
            .unwrap()
            .contains("expected,excluded")
    );
}
