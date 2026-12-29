use super::*;
use crate::pipeline::parse_text;

fn def(text: &str) -> Pipeline {
    let a = parse_text(text);
    assert!(a.problem.is_none(), "{:?}", a.problem);
    a.pipeline.unwrap()
}

const OLD: &str = r#"
name = "sales"
[parameters]
DB = "postgres://app:s3cret@db/x"
[[steps]]
name = "in"
type = "db-input"
url = "${DB}"
query = "SELECT * FROM sales"
[[steps]]
name = "keep"
type = "filter"
condition = "amount > 0"
[[steps]]
name = "out"
type = "csv-output"
file = "out.csv"
"#;

fn field<'a>(p: &'a mut Pipeline, step: usize, key: &str) -> &'a mut String {
    let f = p.steps[step].fields.iter_mut().find(|f| f.key == key);
    &mut f.unwrap().value
}

#[test]
fn secrets_are_hidden_and_put_back() {
    let old = def(OLD);
    let mut p = shown(&old);
    assert_eq!(p.parameters[0].1, "postgres://app:__HIDDEN__@db/x");
    assert!(!serde_json::to_string(&p).unwrap().contains("cret"));
    *field(&mut p, 1, "condition") = "\"amount > 5\"".into();
    let back = restored(&old, &p).unwrap();
    assert_eq!(back.parameters, old.parameters);
    assert!(check(&old, &back).is_ok());
    // A hidden password cannot be sent to another host.
    p.parameters[0].1 = "postgres://app:__HIDDEN__@evil/x".into();
    assert!(restored(&old, &p).is_err());
    // Nor be moved to a step that puts it into the rows.
    let mut old = old;
    *field(&mut old, 0, "url") = "\"postgres://app:s3cret@db/x\"".into();
    let mut p = shown(&old);
    p.steps[0].ty = "constant".into();
    assert!(restored(&old, &p).is_err());
}

#[test]
fn only_steps_on_rows_change() {
    let old = def(OLD);
    assert!(check(&old, &old).is_ok());

    let mut p = old.clone();
    p.steps[2].name = "renamed".into();
    p.steps.remove(1);
    assert!(check(&old, &p).is_ok(), "removing and renaming");

    type Change = fn(&mut Pipeline);
    let refused: [(&str, Change); 7] = [
        ("a file", |p| *field(p, 2, "file") = "\"../x.csv\"".into()),
        ("a query", |p| {
            *field(p, 0, "query") = "\"DROP TABLE x\"".into()
        }),
        ("a parameter", |p| p.parameters[0].1 = "x".into()),
        ("a copy", |p| p.steps.push(p.steps[2].clone())),
        ("a type", |p| p.steps[1].ty = "http".into()),
        ("the environment", |p| {
            *field(p, 1, "condition") = "\"a = '${HOME}'\"".into()
        }),
        ("the kind", |p| p.kind = "workflow".into()),
    ];
    for (what, change) in refused {
        let mut p = old.clone();
        change(&mut p);
        assert!(check(&old, &p).is_err(), "{what}");
    }
}

#[test]
fn steps_led_by_rows_close_the_definition() {
    let mut old = def(OLD);
    for ty in ["db-query", "http", "file-exists", "a-step-of-tomorrow"] {
        old.steps[0].ty = ty.into();
        assert!(check(&old, &old).is_err(), "{ty}");
    }
}

#[test]
fn listed_types_exist() {
    use hoppin_engine::{definition::STEP_TYPES, workflow::ACTION_TYPES};
    for t in ROW_STEPS.iter().chain(FIXED_STEPS) {
        assert!(STEP_TYPES.contains(t), "{t}");
    }
    for t in PLAIN_ACTIONS {
        assert!(ACTION_TYPES.contains(t), "{t}");
    }
}

#[test]
fn functions_change_but_not_where_they_come_from() {
    let old = def(&format!(
        "function-files = [\"common.toml\"]\n[functions]\n\"a(x)\" = \"x + 1\"\n\"b()\" = \"'${{TOKEN}}'\"\n{OLD}"
    )
    .replace("name = \"sales\"\n", ""));
    let mut p = old.clone();
    p.functions[0].1 = "x + 2".into();
    p.steps[1].ty = "sql".into();
    p.steps[1].fields = vec![crate::pipeline::Field {
        key: "sql".into(),
        value: "\"SELECT a(amount) AS n FROM input\"".into(),
    }];
    assert!(check(&old, &p).is_ok());
    let mut q = p.clone();
    q.functions[0].1 = "'${DB_PASSWORD}'".into();
    assert!(check(&old, &q).unwrap_err().contains("${...}"));
    let mut q = p;
    q.function_files[0] = "/etc/other.toml".into();
    assert!(check(&old, &q).unwrap_err().contains("function files"));
}
