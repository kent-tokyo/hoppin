use super::*;

#[test]
fn quoting() {
    assert_eq!(
        Dialect::Postgres.quote_name("会計.売上明細"),
        r#""会計"."売上明細""#
    );
    assert_eq!(
        Dialect::MySql.quote_name("会計.売上明細"),
        "`会計`.`売上明細`"
    );
    assert_eq!(Dialect::MariaDb.quote_ident("a`b"), "`a``b`");
    assert_eq!(Dialect::Postgres.quote_ident(r#"a"b"#), r#""a""b""#);
    assert_eq!(
        Dialect::SqlServer.quote_name("dbo.売上]明細"),
        "[dbo].[売上]]明細]"
    );
    assert_eq!(
        Dialect::SqlServer.quote_str("O'Brien 東京"),
        "N'O''Brien 東京'"
    );
    assert_eq!(
        Dialect::Oracle.quote_name("sales.売上明細"),
        r#""SALES"."売上明細""#
    );
    assert_eq!(Dialect::Oracle.quote_ident("Sales"), r#""Sales""#);
    assert_eq!(
        Dialect::Oracle.quote_ident("hoppin_copy_注文"),
        r#""HOPPIN_COPY_注文""#
    );
    assert_eq!(Dialect::Oracle.quote_ident("a b"), r#""a b""#);
    assert_eq!(Dialect::Oracle.quote_str(r"C:\x'y"), r"'C:\x''y'");
    // Windows paths keep their backslashes in each dialect's own way.
    let path = r"C:\売上\O'Brien.csv";
    assert_eq!(Dialect::Postgres.quote_str(path), r"'C:\売上\O''Brien.csv'");
    assert_eq!(Dialect::MySql.quote_str(path), r"'C:\\売上\\O''Brien.csv'");
    assert_eq!(
        Dialect::Snowflake.quote_str(path),
        r"'C:\\売上\\O''Brien.csv'"
    );
}

#[test]
fn names() {
    assert_eq!(Dialect::from_name("PostgreSQL"), Some(Dialect::Postgres));
    assert_eq!(Dialect::from_name("mariadb"), Some(Dialect::MariaDb));
    assert_eq!(Dialect::from_name("oracle"), Some(Dialect::Oracle));
    assert_eq!(Dialect::from_name("db2"), None);
    assert_eq!(Dialect::MariaDb.to_string(), "MariaDB");
}

#[test]
fn month_lists() {
    let v = vec!["202611".to_string(), "202612".to_string()];
    assert_eq!(
        Dialect::Postgres.text_list_table(&v),
        "(VALUES ('202611'), ('202612')) m(ym)"
    );
    assert_eq!(
        Dialect::MySql.text_list_table(&v),
        "(SELECT '202611' AS ym UNION ALL SELECT '202612') m"
    );
}

#[test]
fn history_is_utf8mb4_innodb_on_mysql() {
    let sql = Dialect::MariaDb.create_history("`h`");
    assert!(sql.ends_with(") ENGINE=InnoDB DEFAULT CHARSET=utf8mb4"));
    assert!(
        Dialect::Postgres
            .create_history("\"h\"")
            .contains("TIMESTAMPTZ")
    );
}

#[test]
fn every_database_spells_its_own_statements() {
    use Dialect::*;
    for d in [
        Snowflake, Postgres, MySql, MariaDb, Sqlite, SqlServer, Oracle,
    ] {
        let name = d.to_string();
        let quoted = d.quote_ident("col");
        for sql in [
            d.binary_text("col"),
            d.year_month_of_date("col"),
            d.date_text_of_date("col"),
            d.year_month_of_text("col"),
        ] {
            assert!(sql.contains("col"), "{name}: {sql}");
        }
        assert!(d.create_stage("stg", "tbl").contains("stg"), "{name}");
        assert!(d.drop_stage("stg").contains("stg"), "{name}");
        assert!(d.create_history("hist").contains("hist"), "{name}");
        assert!(d.select_first("a", "FROM t").contains("FROM t"), "{name}");
        assert!(d.zero_if_equal("1", "2").contains('2'), "{name}");
        assert_eq!(d.from_dual().is_empty(), d != Oracle, "{name}");
        assert!(!d.begin().is_empty() && d.rollback().contains("ROLLBACK"));
        assert!(d.max_ident_len() >= 63, "{name}: {quoted}");
        assert_eq!(d.text_order_utf16(), d == SqlServer, "{name}");
    }
    for (name, d) in [
        ("Snowflake", Snowflake),
        ("mysql", MySql),
        ("sqlite3", Sqlite),
        ("mssql", SqlServer),
        ("oracle", Oracle),
    ] {
        assert_eq!(Dialect::from_name(name), Some(d));
    }
    assert_eq!(Dialect::from_name("db9"), None);
}
