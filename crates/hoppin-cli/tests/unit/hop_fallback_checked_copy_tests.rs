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
