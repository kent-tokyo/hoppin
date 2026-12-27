use super::*;
fn args(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}
#[test]
fn types_from_a_file() {
    let dir = std::env::temp_dir().join(format!("hoppin-schema-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("sales.csv");
    std::fs::write(
        &file,
        "月,金額,郵便番号,日付\n202611,\"1,234.50\",0120,2026/11/01\n",
    )
    .unwrap();
    let p = parse(&args(&[
        "--table",
        "T",
        "--from",
        file.to_str().unwrap(),
        "--column",
        "月=VARCHAR(6)",
    ]))
    .unwrap();
    let types: Vec<_> = p.columns.iter().map(|c| c.ty.as_str()).collect();
    assert_eq!(
        types,
        ["VARCHAR(6)", "NUMBER(38,2)", "VARCHAR(16777216)", "DATE"]
    );
    assert!(
        parse(&args(&[
            "--table",
            "T",
            "--from",
            file.to_str().unwrap(),
            "--column",
            "x=INT"
        ]))
        .is_err()
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn offline_check_finds_values_that_do_not_fit() {
    let dir = std::env::temp_dir().join(format!("hoppin-check-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("sales.csv");
    std::fs::write(
        &file,
        "ID,金額,order\n1,\"1,234.5\",abc\n2,1.234,abcd\n3,100000,\n",
    )
    .unwrap();
    let path = file.to_str().unwrap();
    let p = parse(&args(&[
        "--table",
        "T",
        "--from",
        path,
        "--offline",
        "--check",
        "--column",
        "金額=NUMBER(6,2)",
        "--column",
        "order=VARCHAR(3)",
    ]))
    .unwrap();
    let checked = check_values(path, &p.columns, p.format).unwrap();
    assert_eq!(
        checked.iter().map(|c| c.failed).collect::<Vec<_>>(),
        [0, 2, 1]
    );
    assert!(checked[1].examples[0].starts_with("row 3:"));
    assert!(!report(&p.columns, &checked));
    assert!(needs_quotes("order") && needs_quotes("ORDER") && needs_quotes("金額"));
    assert!(!needs_quotes("ID"));
    assert!(parse(&args(&["--table", "T", "--column", "A=INT", "--check"])).is_err());
    assert!(
        parse(&args(&[
            "--table",
            "T",
            "--column",
            "A=INT",
            "--offline",
            "--execute"
        ]))
        .is_err()
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn parse_validates_required_and_duplicate_options() {
    let p = parse(&args(&[
        "--table",
        "DB.S.T",
        "--column",
        "ID=NUMBER(38,0)",
        "--column",
        "名=VARCHAR(100)",
    ]))
    .unwrap();
    assert!(!p.execute);
    assert_eq!(p.columns.len(), 2);
    assert!(parse(&args(&["--table", "T"])).is_err());
    assert!(
        parse(&args(&[
            "--table", "T", "--table", "U", "--column", "ID=INT"
        ]))
        .is_err()
    );
    assert!(
        parse(&args(&[
            "--table", "T", "--column", "ID=INT", "--column", "ID=INT"
        ]))
        .is_err()
    );
    assert!(
        parse(&args(&[
            "--table",
            "T",
            "--column",
            "ID=VARCHAR(1);DROP TABLE X"
        ]))
        .is_err()
    );
}
