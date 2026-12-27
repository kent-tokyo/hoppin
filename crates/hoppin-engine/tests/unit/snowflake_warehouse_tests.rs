use super::*;

#[test]
fn warehouse_action_validates_and_round_trips() {
    let def = parse(
        r#"
[parameters]
WH = "test warehouse"
SIZE = "X-Small"
[[actions]]
name = "size"
type = "snowflake-warehouse"
warehouse = "${WH}"
operation = "resize"
size = "${SIZE}"
"#,
    )
    .unwrap();
    assert_eq!(parse(&def.to_toml()).unwrap(), def);
    let (sql, status) = snowflake_warehouse_sql("WH\"X", "resize", Some("X-Small")).unwrap();
    assert!(!status);
    assert_eq!(
        sql,
        "ALTER WAREHOUSE \"WH\"\"X\" SET WAREHOUSE_SIZE = XSMALL"
    );
    assert!(snowflake_warehouse_sql("WH", "resize", Some("small; DROP TABLE X")).is_err());
    assert!(
        parse(
            "[[actions]]\nname='x'\ntype='snowflake-warehouse'\nwarehouse='WH'\noperation='resize'"
        )
        .is_err()
    );
    assert!(parse("[[actions]]\nname='x'\ntype='snowflake-warehouse'\nwarehouse='WH'\noperation='status'\nsize='small'").is_err());
    for (op, expected) in [
        ("resume", "RESUME IF SUSPENDED"),
        ("suspend", "SUSPEND"),
        ("enable", "ENABLE"),
        ("disable", "DISABLE"),
    ] {
        let (sql, status) = snowflake_warehouse_sql("WH", op, None).unwrap();
        assert!(!status && sql.ends_with(expected), "{sql}");
    }
    let (sql, status) = snowflake_warehouse_sql("O'Reilly", "status", None).unwrap();
    assert!(status && sql.contains("'O''Reilly'"));
}

#[test]
fn live_snowflake_warehouse_status_and_missing() {
    if std::env::var("HOPPIN_TEST_SNOWFLAKE").as_deref() != Ok("1") {
        return;
    }
    let warehouse = std::env::var("HOPPIN_SNOWFLAKE_WAREHOUSE").unwrap();
    let definition = |warehouse: &str| {
        format!(
            r#"
[[actions]]
name = "status"
type = "snowflake-warehouse"
warehouse = {:?}
operation = "status"
"#,
            warehouse
        )
    };
    let def = parse(&definition(&warehouse)).unwrap();
    let result = run(&def, &RunOptions::default()).unwrap();
    assert!(result.ok, "{:?}", result.actions);
    assert!(
        result.actions[0].message.contains(" / "),
        "{:?}",
        result.actions
    );
    if let Ok(name) = std::env::var("HOPPIN_TEST_STANDARD_WAREHOUSE") {
        let standard = run(&parse(&definition(&name)).unwrap(), &RunOptions::default()).unwrap();
        assert!(standard.ok, "{:?}", standard.actions);
        assert!(
            standard.actions[0].message.contains("STANDARD"),
            "{:?}",
            standard.actions
        );
    }
    let missing = parse(
        r#"
[[actions]]
name = "missing"
type = "snowflake-warehouse"
warehouse = "HOPPIN_NONEXISTENT_TEST_WH"
operation = "status"
"#,
    )
    .unwrap();
    let result = run(&missing, &RunOptions::default()).unwrap();
    assert!(!result.ok);
    assert!(
        result.actions[0].message.contains("not found"),
        "{:?}",
        result.actions
    );
}

/// A connection that no `HOPPIN_SNOWFLAKE_HOPPINTESTUNSET_*` variable sets.
#[test]
fn named_connections_round_trip_and_are_the_ones_used() {
    let def = parse(
        r#"
[parameters]
CONN = "hoppintestunset"
[[actions]]
name = "status"
type = "snowflake-warehouse"
warehouse = "WH"
operation = "status"
connection = "${CONN}"
[[actions]]
name = "staged"
type = "snowflake-replace-staged"
file = "manifest.toml"
connection = "hoppintestunset"
"#,
    )
    .unwrap();
    assert_eq!(parse(&def.to_toml()).unwrap(), def);
    let result = run(&def, &RunOptions::default()).unwrap();
    assert!(!result.ok);
    assert!(
        result.actions[0]
            .message
            .contains("HOPPIN_SNOWFLAKE_HOPPINTESTUNSET_"),
        "{:?}",
        result.actions
    );
}
