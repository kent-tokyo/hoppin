use super::*;

fn definition(sql: &str) -> PipelineDef {
    hoppin_engine::definition::parse(&format!(
        r#"name = "copy"
[[steps]]
name = "source"
type = "data-grid"
columns = ["trigger"]
rows = [["1"]]
[[steps]]
name = "sql"
type = "db-query"
url = "snowflake://"
execute = true
query = """{sql}"""
"#
    ))
    .unwrap()
}

#[test]
fn fallback_copy_disables_purge_without_overriding_explicit_true() {
    let uri = "s3://bucket/data.csv";
    let mut omitted = definition(&format!("COPY INTO T FROM '{uri}' FILE_FORMAT=(TYPE=CSV);"));
    rewrite_copy(&mut omitted, uri).unwrap();
    let toml = omitted.to_toml();
    assert!(toml.contains("PURGE = FALSE"), "{toml}");
    assert!(
        toml.contains("${HOPPIN_FALLBACK_URI}")
            && toml.contains("${HOPPIN_FALLBACK_EXPECTED_ROWS}")
    );
    let mut safe = definition(&format!("COPY INTO T FROM '{uri}' purge=false"));
    rewrite_copy(&mut safe, uri).unwrap();
    assert!(safe.to_toml().contains("purge=false"));
    for option in ["PURGE=TRUE", "PURGE='FALSE'", "PURGE=FALSE PURGE=TRUE"] {
        let mut bad = definition(&format!("COPY INTO T FROM '{uri}' {option}"));
        assert!(rewrite_copy(&mut bad, uri).is_err(), "{option}");
    }
}

#[test]
fn copies_that_cannot_be_redirected_are_refused() {
    let uri = "s3://bucket/data.csv";
    let copy = format!("COPY INTO T FROM '{uri}' FILE_FORMAT=(TYPE=CSV);");
    let why = |mut def: PipelineDef, old: &str| rewrite_copy(&mut def, old).unwrap_err();
    assert!(why(definition(&copy), "s3://b/it's").contains("SQL quote"));
    assert!(why(definition("SELECT 1"), uri).contains("exactly one supported COPY"));
    let twice = format!("COPY INTO T FROM '{uri}' PATTERN='{uri}';");
    assert!(why(definition(&twice), uri).contains("single COPY"));
    let select = format!("SELECT '{uri}'");
    assert!(why(definition(&select), uri).contains("COPY"));
    let mut taken = definition(&copy);
    taken.parameters.push((URI.into(), "x".into()));
    assert!(why(taken, uri).contains("conflicts"));
    let mut none = definition(&copy);
    none.steps.truncate(1);
    assert!(why(none, uri).contains("only one SQL"));
}

#[test]
fn a_candidate_needs_one_plain_s3_csv_output() {
    let grid =
        "[[steps]]\nname = \"g\"\ntype = \"data-grid\"\ncolumns = [\"a\"]\nrows = [[\"1\"]]\n";
    let out = |name: &str, file: &str, extra: &str| {
        format!("[[steps]]\nname = \"{name}\"\ntype = \"csv-output\"\nfile = \"{file}\"\n{extra}\n")
    };
    let target = |steps: &str| {
        let def = hoppin_engine::definition::parse(&format!("{grid}{steps}")).unwrap();
        csv_target(&def)
    };
    assert_eq!(
        target(&out("o", "s3://b/k.csv", "")).unwrap(),
        "s3://b/k.csv"
    );
    for (steps, why) in [
        (String::new(), "must have a CSV output"),
        (
            out("o", "s3://b/k.csv", "header = false"),
            "requires a header",
        ),
        (
            out("o", "s3://b/k.csv", "") + &out("p", "s3://b/l.csv", ""),
            "exactly one output",
        ),
        (out("o", "local.csv", ""), "must be an S3 URI"),
        (
            out("o", "s3://b/k.csv", "")
                + "[[steps]]\nname = \"q\"\ntype = \"db-query\"\nurl = \"sqlite:x\"\nquery = \"select 1\"\n",
            "external side effect",
        ),
    ] {
        let e = target(&steps).unwrap_err();
        assert!(e.contains(why), "{steps}: {e}");
    }
}

#[test]
fn a_policy_is_checked_before_anything_is_imported() {
    let dir = std::env::temp_dir().join(format!("hoppin-fallback-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("root")).unwrap();
    let root = canonicalize(&dir.join("root")).unwrap();
    std::fs::write(dir.join("outside.hpl"), "").unwrap();
    std::fs::write(
        root.join("p.hpl"),
        "<pipeline><info><name>p</name></info><order/></pipeline>",
    )
    .unwrap();
    std::fs::write(
        root.join("w.hwf"),
        "<workflow><name>w</name><actions/><hops/></workflow>",
    )
    .unwrap();
    let load = |json: &str| {
        let config = dir.join("policy.json");
        std::fs::write(&config, json).unwrap();
        match Policy::load(&root, &config, &[], false, None) {
            Ok(_) => panic!("loaded: {json}"),
            Err(e) => e,
        }
    };
    let pair = |changes: &[(&str, &str)]| {
        let mut all = [
            ("workflow", "w.hwf"),
            ("primary", "a"),
            ("fallback", "b"),
            ("primary_pipeline", "p.hpl"),
            ("fallback_pipeline", "q.hpl"),
            ("sql_action", "s"),
            ("sql_pipeline", "p.hpl"),
            ("published_uri", "s3://b/${HOPPIN_WORKFLOW_RUN_ID}.csv"),
        ]
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .to_vec();
        for (key, value) in changes {
            match all.iter_mut().find(|(k, _)| k == key) {
                Some(found) => found.1 = value.to_string(),
                None => all.push((key.to_string(), value.to_string())),
            }
        }
        let fields: serde_json::Map<String, serde_json::Value> =
            all.into_iter().map(|(k, v)| (k, v.into())).collect();
        serde_json::json!({ "pairs": [fields] }).to_string()
    };
    std::fs::write(root.join("q.hpl"), "").unwrap();
    assert!(load("{").contains("invalid fallback policy"));
    assert!(load("{\"pairs\": []}").contains("no pairs"));
    for (changes, why) in [
        (vec![("workflow", "../outside.hpl")], "outside the project"),
        (vec![("workflow", "none.hwf")], "none.hwf"),
        (vec![("notification_action", "n")], "requires both"),
        (vec![("workflow", "p.hpl")], "workflow definition"),
        (
            vec![("fallback_pipeline", "p.hpl")],
            "different definitions",
        ),
        (vec![("published_uri", "file:x")], "S3 object"),
        (vec![("published_uri", "s3://b/fixed.csv")], "run ID"),
    ] {
        let e = load(&pair(&changes));
        assert!(e.contains(why), "{changes:?}: {e}");
    }
    let _ = std::fs::remove_dir_all(dir);
}
