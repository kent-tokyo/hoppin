use super::*;

fn form() -> ReplaceForm {
    ReplaceForm {
        folder: "/data".into(),
        pattern: "売上_*.csv".into(),
        table: "DB.SALES.MONTHLY".into(),
        period_kind: "month".into(),
        period_column: "YM".into(),
        columns: vec!["店舗".into(), " 金額 ".into(), "".into()],
        sum_columns: vec!["金額".into()],
        period: "last-2-months".into(),
        on_missing: "skip".into(),
        same_month: "".into(),
        skip_unrecognized: true,
        period_from_name: "strict".into(),
        today: "".into(),
        connection: "".into(),
    }
}

fn file(name: &str) -> FoundFile {
    FoundFile {
        name: name.into(),
        path: format!("/data/{name}"),
        months: vec![],
        bytes: 0,
    }
}

#[test]
fn form_to_args() {
    let a = args(&form(), &[file("売上_202611.csv")]).unwrap();
    assert_eq!(
        a,
        [
            "--table",
            "DB.SALES.MONTHLY",
            "--month-column",
            "YM",
            "--columns",
            "店舗,金額",
            "--sum-columns",
            "金額",
            "--period",
            "last-2-months",
            "--skip-unrecognized",
            "/data/売上_202611.csv"
        ]
    );
    assert!(args(&form(), &[]).is_err());
    let mut f = form();
    f.columns.clear();
    assert!(args(&f, &[file("a.csv")]).is_err());
}

#[test]
fn command_quotes_spaces() {
    let cmd = command_line(&["--table".into(), "/my data/売上 202611.csv".into()], true);
    assert!(cmd.starts_with("hoppin replace --table "));
    assert!(cmd.ends_with(" --execute"));
    assert!(
        cmd.contains("'/my data/売上 202611.csv'") || cmd.contains("\"/my data/売上 202611.csv\"")
    );
}

#[test]
fn month_rows() {
    let v = PlanView::new(
        &["202610".into(), "202611".into(), "202612".into()],
        &[("a_202611.csv".into(), "202611".into())],
        &["202612".into()],
        "202612".into(),
    );
    let actions: Vec<_> = v.months.iter().map(|m| m.action).collect();
    assert_eq!(actions, ["skip", "replace", "delete"]);
    assert_eq!(v.months[1].files, ["a_202611.csv"]);
}

#[test]
fn finds_files_with_months() {
    let dir = tempfile::tempdir().unwrap();
    for n in ["売上_202611.csv", "売上_202610.csv", "memo.txt"] {
        std::fs::write(dir.path().join(n), "a\n1\n").unwrap();
    }
    let found = find_files(&dir.path().to_string_lossy(), "売上_*.csv").unwrap();
    let names: Vec<_> = found.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["売上_202610.csv", "売上_202611.csv"]);
    assert_eq!(found[1].months, ["202611"]);
    assert!(find_files(&dir.path().to_string_lossy(), "../*.csv").is_err());
    assert!(find_files("/no/such/folder", "*").is_err());
}
