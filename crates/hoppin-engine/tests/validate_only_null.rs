use hoppin_engine::{
    definition,
    runner::{RunOptions, run},
};

#[test]
fn only_null_routes_bad_csv_rows_to_the_error_output() {
    let dir = std::env::temp_dir().join(format!("hoppin-only-null-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("in.csv"), "entity,reserved\nUS,\nEU,42\n").unwrap();
    let source = r#"
[[steps]]
name = "input"
type = "csv-input"
file = "in.csv"
[[steps]]
name = "validate"
type = "validate"
rules = [{ column = "reserved", only-null = true }]
[[steps]]
name = "ok"
type = "csv-output"
file = "ok.csv"
[[steps]]
name = "errors"
type = "csv-output"
file = "errors.csv"
[[hops]]
from = "input"
to = "validate"
[[hops]]
from = "validate"
to = "ok"
[[hops]]
from = "validate"
to = "errors"
when = "error"
"#;
    let definition = definition::parse(source).unwrap();
    let definition = definition::parse(&definition.to_toml()).unwrap();
    run(
        &definition,
        &RunOptions {
            base_dir: dir.clone(),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        std::fs::read_to_string(dir.join("ok.csv")).unwrap(),
        "entity,reserved\nUS,\n"
    );
    let errors = std::fs::read_to_string(dir.join("errors.csv")).unwrap();
    assert!(
        errors.contains("EU,42,validate,reserved,reserved: must be null"),
        "{errors}"
    );
    std::fs::remove_dir_all(dir).unwrap();
}
