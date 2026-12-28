use hoppin_core::data::{DataType, Field, Row, Schema, Value};
use hoppin_engine::reliability::{self, Definition, schema_drift::*};
use hoppin_engine::transform::Outcome;
use std::collections::BTreeMap;
fn column(name: &str, ty: &str) -> InputColumn {
    InputColumn {
        name: name.into(),
        data_type: ty.into(),
        max_chars: 4,
        precision: 4,
        scale: 0,
    }
}
fn schema() -> InputSchema {
    InputSchema {
        version: 1,
        source: "sales.csv".into(),
        format: "csv".into(),
        sheet: None,
        sheets: vec![],
        header_row: Some(1),
        header_rows: 1,
        columns: vec![
            column("code", "string"),
            column("amount", "decimal(10,2)"),
            column("note", "string"),
        ],
    }
}
fn contract() -> SavedContract {
    SavedContract {
        schema: schema(),
        optional: vec!["note".into()],
        allow_extra: true,
        cast: true,
        max_length: BTreeMap::from([("code".into(), 4)]),
    }
}
#[test]
fn structural_drift_has_explicit_policy_and_rename_candidates() {
    let c = contract();
    let mut now = schema();
    now.columns = vec![
        column("Amount", "string"),
        column("code", "string"),
        column("extra", "integer"),
    ];
    now.columns[1].max_chars = 5;
    let d = c.compare(&now, &[]).unwrap();
    assert_eq!(d.severity, Severity::Error);
    let missing = d
        .changes
        .iter()
        .find(|v| v.column.as_deref() == Some("amount"))
        .unwrap();
    assert_eq!(missing.suggestions, ["Amount"]);
    assert_eq!(missing.severity, Severity::Error);
    assert!(d.changes.iter().any(|v| v.code == "missing-column"
        && v.column.as_deref() == Some("note")
        && v.severity == Severity::Warning));
    assert!(d.changes.iter().any(|v| v.code == "length-limit"));
    assert!(
        d.changes
            .iter()
            .any(|v| v.code == "added-column" && v.severity == Severity::Warning)
    );
    let mut c = c;
    c.allow_extra = false;
    assert!(
        c.compare(&now, &[])
            .unwrap()
            .changes
            .iter()
            .any(|v| v.code == "added-column" && v.severity == Severity::Error)
    );
}
#[test]
fn reorder_type_growth_and_sheet_header_changes_are_independent() {
    let mut c = contract();
    c.schema.sheet = Some("Sales".into());
    c.schema.sheets = vec!["Sales".into()];
    c.schema.format = "xlsx".into();
    let mut now = c.schema.clone();
    now.columns.swap(0, 1);
    now.columns[0].data_type = "string".into();
    now.columns[0].precision = 12;
    now.columns[0].scale = 3;
    now.columns[0].max_chars = 7;
    now.sheet = Some("Sale".into());
    now.sheets = vec!["Sale".into()];
    now.header_row = Some(4);
    now.header_rows = 2;
    now.format = "ods".into();
    let d = c.compare(&now, &[]).unwrap();
    for code in [
        "reordered-columns",
        "type-changed",
        "precision-increased",
        "length-increased",
        "sheet-changed",
        "header-moved",
        "format-changed",
    ] {
        assert!(d.changes.iter().any(|v| v.code == code), "{code}");
    }
    assert_eq!(d.sheet_candidates, ["Sale"]);
    c.cast = false;
    assert!(
        c.compare(&now, &[])
            .unwrap()
            .changes
            .iter()
            .any(|v| v.code == "type-changed" && v.severity == Severity::Error)
    );
}
#[test]
fn moved_multirow_header_candidates_are_bounded_and_never_applied() {
    let mut c = contract();
    c.schema.columns = vec![
        column("product_code", "string"),
        column("sale_amount", "decimal(10,2)"),
    ];
    c.schema.header_rows = 2;
    c.optional.clear();
    c.max_length.clear();
    let now = c.schema.clone();
    let grid = vec![
        HeaderCandidate {
            row: 7,
            cells: vec!["product".into(), "sale".into()],
        },
        HeaderCandidate {
            row: 8,
            cells: vec!["code".into(), "amount".into()],
        },
    ];
    assert_eq!(c.compare(&now, &grid).unwrap().header_candidates, [7]);
    assert_eq!(now.header_row, Some(1));
    let mut invalid = grid.clone();
    invalid[0].row = u64::MAX;
    assert!(c.compare(&now, &invalid).is_err());
    let invalid = vec![HeaderCandidate {
        row: 1,
        cells: vec!["x".repeat(65537)],
    }];
    assert!(c.compare(&now, &invalid).is_err());
}
#[test]
fn saved_snapshot_compiles_to_enforced_name_based_contract() {
    let c = contract();
    let mut runtime =
        reliability::build(&Definition::SchemaContract(c.runtime().unwrap())).unwrap();
    let input = Schema::new(vec![
        Field::new("amount", DataType::String),
        Field::new("code", DataType::String),
        Field::new("extra", DataType::String),
    ]);
    let output = runtime.output_schema(&input).unwrap();
    let code = output.index_of("code").unwrap();
    let note = output.index_of("note").unwrap();
    let row = |a: &str, id: &str| Row {
        row: 1,
        values: vec![
            Value::Text(a.into()),
            Value::Text(id.into()),
            Value::Text("x".into()),
        ],
    };
    let Outcome::Keep(value) = runtime.apply(row("123.45", "001")).unwrap() else {
        panic!("valid row rejected")
    };
    assert_eq!(value.values[code], Value::Text("001".into()));
    assert_eq!(value.values[note], Value::Null);
    for bad in [
        row("123.456", "001"),
        row("oops", "001"),
        row("123.45", "12345"),
    ] {
        assert!(matches!(
            runtime.apply(bad).unwrap(),
            Outcome::Reject { .. }
        ));
    }
    let missing = Schema::new(vec![Field::new("amount", DataType::String)]);
    assert!(runtime.output_schema(&missing).is_err());
}
#[test]
fn invalid_versions_and_duplicate_names_are_rejected_and_report_names_are_free() {
    let mut c = contract();
    c.schema.version = 2;
    assert!(c.validate().is_err());
    c.schema.version = 1;
    c.schema.columns.push(c.schema.columns[0].clone());
    assert!(c.validate().is_err());
    c.schema.columns.pop();
    c.optional.push("unknown".into());
    assert!(c.validate().is_err());
    c.optional.pop();
    c.schema.columns.push(column("schema_report", "string"));
    assert_eq!(c.runtime().unwrap().report_column, "schema_report_");
}

#[test]
fn invalid_rows_preserve_existing_destination_when_contract_enforcement_is_enabled() {
    use hoppin_engine::{
        definition,
        runner::{RunOptions, run},
    };
    let d = tempfile::tempdir().unwrap();
    let out = d.path().join("out.csv");
    std::fs::write(&out, "original\n").unwrap();
    let text = r#"
name='enforced schema'
fail-on-rejected=true
[[steps]]
name='input'
type='data-grid'
columns=['code','amount']
rows=[['001','10.25'],['002','wrong']]
[[steps]]
name='contract'
type='schema-contract'
columns={code='string',amount='decimal(10,2)'}
cast=true
[[steps]]
name='output'
type='csv-output'
file='out.csv'
"#;
    let def = definition::parse(text).unwrap();
    let opts = RunOptions {
        base_dir: d.path().into(),
        ..Default::default()
    };
    assert!(run(&def, &opts).is_err());
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "original\n");
    let good = definition::parse(&text.replace("'wrong'", "'12.50'")).unwrap();
    run(&good, &opts).unwrap();
    assert!(std::fs::read_to_string(&out).unwrap().contains("001"));
}
