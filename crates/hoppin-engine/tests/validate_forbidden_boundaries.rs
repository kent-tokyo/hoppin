use hoppin_engine::{
    definition,
    runner::{RunOptions, run},
};

#[test]
fn forbidden_boundaries_resolve_parameters_and_route_csv_errors() {
    let dir = std::env::temp_dir().join(format!(
        "hoppin-validator-boundaries-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("in.csv"), "code\n仮.費用\n売上[x]\n実績\n").unwrap();
    let source = r#"
[parameters]
PREFIX = "仮."
SUFFIX = "[x]"
[[steps]]
name = "input"
type = "csv-input"
file = "in.csv"
[[steps]]
name = "validate"
type = "validate"
rules = [{ column = "code", not-starts-with = "${PREFIX}", not-ends-with = "${SUFFIX}" }]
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
        "code\n実績\n"
    );
    let errors = std::fs::read_to_string(dir.join("errors.csv")).unwrap();
    assert!(
        errors.contains("仮.費用,validate,code,code: `仮.費用` starts with forbidden prefix `仮.`"),
        "{errors}"
    );
    assert!(
        errors.contains("売上[x],validate,code,code: `売上[x]` ends with forbidden suffix `[x]`"),
        "{errors}"
    );
    std::fs::remove_dir_all(dir).unwrap();
}
