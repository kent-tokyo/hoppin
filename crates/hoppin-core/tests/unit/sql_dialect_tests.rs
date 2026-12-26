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
