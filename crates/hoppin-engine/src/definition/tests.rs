use super::*;

#[test]
fn split_append_requires_keep_and_a_boolean() {
    let split = |options: &str| {
        format!(
            "[[steps]]\nname = 'split'\ntype = 'split'\ncolumn = 'x'\nseparator = ','\ninto = ['a']\n{options}\n"
        )
    };
    assert!(
        parse(&split("append = true"))
            .unwrap_err()
            .contains("requires `keep = true`")
    );
    assert!(
        parse(&split("keep = true\nappend = 'yes'"))
            .unwrap_err()
            .contains("`append` is true or false")
    );
    let def = parse(&split("keep = true\nappend = true")).unwrap();
    assert_eq!(parse(&def.to_toml()).unwrap().to_toml(), def.to_toml());
}

#[test]
fn substitute_with_defaults() {
    let lookup = |n: &str| match n {
        "YM" => Some("202611".to_string()),
        "EMPTY" => Some(String::new()),
        _ => None,
    };
    assert_eq!(
        substitute("${YM:-0} ${EMPTY:-x} ${NONE:-out/dir} ${YM}", &lookup).unwrap(),
        "202611 x out/dir 202611"
    );
    assert_eq!(
        substitute("${A} ${B:-1} ${C}", &lookup).unwrap_err(),
        ["A", "C"]
    );
}

const SAMPLE: &str = r#"
name = "売上"
[parameters]
YM = "202611"
[[steps]]
name = "読込"
type = "csv_input"
file = "data/売上_${YM}.csv"
encoding = "Shift_JIS"
header = true
[[steps]]
name = "名前"
type = "rename"
columns = { "伝票番号" = "SALES_NO", "金額" = "AMOUNT" }
[[steps]]
name = "型"
type = "cast"
columns = { AMOUNT = "decimal(12,2)" }
[[steps]]
name = "条件"
type = "filter"
condition = "AMOUNT >= 0"
[[steps]]
name = "出力"
type = "excel-output"
file = "out.xlsx"
"#;

#[test]
fn flow_steps() {
    let d = parse(
            "[[steps]]\nname='g'\ntype='data-grid'\ncolumns=['a','b']\nrows=[['1','x'],[2,'']]\nrepeat=3\n\
             [[steps]]\nname='l'\ntype='log'\ncolumns=['a']\nlimit=5\nmessage='m'\n\
             [[steps]]\nname='e'\ntype='detect-empty'\n\
             [[steps]]\nname='x'\ntype='abort'\nthreshold=2\nmessage='止める'\n",
        )
        .unwrap();
    assert!(matches!(
        &d.steps[0].kind,
        StepKind::DataGrid { rows, repeat: 3, .. } if rows[1] == ["2", ""]
    ));
    assert_eq!(parse(&d.to_toml()).unwrap(), d);
    let e = parse(
        "[[steps]]\nname='g'\ntype='data-grid'\ncolumns=['a','b']\nrows=[['1']]\n\
             [[steps]]\nname='x'\ntype='abort'\n",
    )
    .unwrap_err();
    assert!(
        e.contains("row 1 has 1 values, but there are 2 columns (a, b)"),
        "{e}"
    );
}

#[test]
fn incremental_options() {
    let input = |extra: &str| {
        parse(&format!(
            "[[steps]]\nname='i'\ntype='db-input'\nurl='x'\ntable='t'\n{extra}\n\
                 [[steps]]\nname='o'\ntype='csv-output'\nfile='o.csv'\n"
        ))
    };
    let d = input(
        "incremental='updated'\nincremental-key=['shop','no']\nlookback='30m'\n\
             incremental-nulls='every-run'",
    )
    .unwrap();
    assert!(matches!(
        &d.steps[0].kind,
        StepKind::DbInput { incremental_key, lookback: Some(l), nulls_every_run: true, .. }
            if incremental_key == &["shop", "no"] && l == "30m"
    ));
    assert_eq!(parse(&d.to_toml()).unwrap(), d);
    for (extra, want) in [
        ("lookback='30m'", "go with `incremental`"),
        ("incremental='u'\nlookback='2 weeks'", "\"30m\""),
        ("incremental='u'\nincremental-nulls='always'", "every-run"),
    ] {
        let e = input(extra).unwrap_err();
        assert!(e.contains(want), "{extra}: {e}");
    }
}

#[test]
fn database_steps() {
    let src = "[[steps]]\nname='a'\ntype='db-input'\nurl='${DWH_URL}'\ntable='public.sales'\n[[steps]]\nname='b'\ntype='db_output'\nurl='${DWH_URL}'\ntable='売上'\ntruncate=true\n";
    let d = parse(src).unwrap();
    assert_eq!(parse(&d.to_toml()).unwrap(), d);
    assert!(d.steps[0].kind.is_input() && d.steps[1].kind.is_output());
    let e = parse("[[steps]]\nname='a'\ntype='db-input'\nurl='x'").unwrap_err();
    assert!(e.contains("either `query`"), "{e}");
    let e = parse("[[steps]]\nname='a'\ntype='db-output'\nurl='x'\ntabel='t'").unwrap_err();
    assert!(e.contains("did you mean `table`?"), "{e}");

    let base = "[[steps]]\nname='i'\ntype='csv-input'\nfile='a.csv'\n[[steps]]\nname='o'\ntype='db-output'\nurl='x'\ntable='t'\n";
    let d = parse(&format!(
        "{base}stage='@DB.PUBLIC.S/prefix'\nstage-url='s3://bucket/prefix'"
    ))
    .unwrap();
    assert_eq!(parse(&d.to_toml()).unwrap(), d);
    assert!(
        parse(&format!("{base}stage='@DB.PUBLIC.S'"))
            .unwrap_err()
            .contains("must be specified together")
    );
    assert!(
        parse(&format!("{base}stage-url='s3://bucket'"))
            .unwrap_err()
            .contains("must be specified together")
    );
    let d = parse(&format!(
        "{base}mode='upsert'\nkeys=['伝票番号']\nupdate=['金額']"
    ))
    .unwrap();
    assert!(matches!(
        &d.steps[1].kind,
        StepKind::DbOutput { mode: Some(MergeMode::Upsert), keys, update, .. }
            if keys == &["伝票番号"] && update == &["金額"]
    ));
    assert_eq!(parse(&d.to_toml()).unwrap(), d);
    // No keys: the table's primary key, found when the step runs.
    let d = parse(&format!("{base}mode='insert-new'")).unwrap();
    assert!(matches!(
        &d.steps[1].kind,
        StepKind::DbOutput { mode: Some(MergeMode::InsertNew), keys, .. } if keys.is_empty()
    ));
    assert_eq!(parse(&d.to_toml()).unwrap(), d);
    for (extra, want) in [
        ("mode='upsret'\nkeys=['k']", "did you mean `upsert`?"),
        (
            "mode='insert-new'\nupdate=['v']",
            "mode = \"insert-new\" does not use `update`",
        ),
        (
            "mode='delete'\nkeys=['k']\ntruncate=true",
            "has nothing to match",
        ),
        ("keys=['k']", "are for mode"),
        (
            "mode='delete'\nkeys=['k']\nupdate=['v']",
            "does not use `update`",
        ),
    ] {
        let e = parse(&format!("{base}{extra}")).unwrap_err();
        assert!(e.contains(want), "{extra}: {e}");
    }
}

#[test]
fn parse_and_round_trip() {
    let d = parse(SAMPLE).unwrap();
    assert_eq!(d.name, "売上");
    assert_eq!(d.parameters, [("YM".to_string(), "202611".to_string())]);
    assert_eq!(d.steps.len(), 5);
    assert!(matches!(
        &d.steps[0].kind,
        StepKind::CsvInput {
            header: Some(true),
            ..
        }
    ));
    assert_eq!(
        d.steps[1].kind,
        StepKind::Rename {
            columns: vec![
                ("伝票番号".into(), "SALES_NO".into()),
                ("金額".into(), "AMOUNT".into())
            ]
        }
    );
    let again = parse(&d.to_toml()).unwrap();
    assert_eq!(again, d);
    assert_eq!(d.order().unwrap().len(), 5);
}

#[test]
fn friendly_errors() {
    for (src, msg) in [
        (
            "[[steps]]\nname='a'\ntype='csv-inptu'\nfile='x'",
            "did you mean `csv-input`?",
        ),
        (
            "[[steps]]\nname='a'\ntype='select'\ncolums=['x']",
            "did you mean `columns`?",
        ),
        (
            "[[steps]]\nname='a'\ntype='select'",
            "a select step needs `columns`",
        ),
        ("nmae='x'", "did you mean `name`?"),
        ("name='x'", "no steps"),
        (
            "[[steps]]\nname='a'\ntype='cast'\ncolumns={x='money'}",
            "unknown type `money`",
        ),
        (
            "[[steps]]\nname='a'\ntype='filter'\ncondition='x >'",
            "condition: a column or value is missing",
        ),
        (
            "[[steps]]\nname='a'\ntype='pass'\n[[steps]]\nname='a'\ntype='pass'",
            "same name",
        ),
        (
            "[[steps]]\nname='読込'\ntype='pass'\n[[hops]]\nfrom='読み込み'\nto='読込'",
            "no step named",
        ),
        ("name = ", "not a valid definition file"),
    ] {
        let e = parse(src).unwrap_err();
        assert!(e.contains(msg), "{src}: {e}");
    }
}

#[test]
fn pivot_entries() {
    let d = parse(
            "[[steps]]\nname='p'\ntype='pivot'\nkey='月'\nvalue='金額'\ncolumns=['4月', { key='5月', name='5月計', aggregate='sum' }]\n\
             [[steps]]\nname='u'\ntype='unpivot'\nkey='月'\ncolumns=[{ column='4月', value='金額' }, { column='5月計', key='5月', value='金額' }, { column='件数', key='5月', value='数' }]",
        )
        .unwrap();
    let StepKind::Pivot { columns, .. } = &d.steps[0].kind else {
        panic!("pivot")
    };
    assert_eq!(columns[1].name, "5月計");
    assert_eq!(columns[1].aggregate, "sum");
    assert_eq!(columns[0].aggregate, "last");
    let StepKind::Unpivot { columns, .. } = &d.steps[1].kind else {
        panic!("unpivot")
    };
    assert_eq!(columns[0], ("4月".into(), "4月".into(), "金額".into()));
    assert_eq!(parse(&d.to_toml()).unwrap(), d);
    for (src, msg) in [
        (
            "type='pivot'\nkey='月'\ncolumns=['4月']",
            "needs a value column",
        ),
        (
            "type='pivot'\nkey='月'\nvalue='x'\naggregate='sun'\ncolumns=['4月']",
            "did you mean `sum`",
        ),
        (
            "type='unpivot'\nkey='月'\ncolumns=[{ key='4月' }]",
            "needs `column`",
        ),
    ] {
        let e = parse(&format!("[[steps]]\nname='p'\n{src}")).unwrap_err();
        assert!(e.contains(msg), "{src}: {e}");
    }
}

#[test]
fn layout_round_trip() {
    let src = "[[steps]]\nname='入力'\ntype='csv-input'\nfile='a.csv'\n[[steps]]\nname='out'\ntype='csv-output'\nfile='b.csv'\n[layout]\n'入力' = [40, 120]\nout = [240.4, 120]\ngone = [0, 0]\n";
    let d = parse(src).unwrap();
    assert!(d.layout.contains(&("gone".to_string(), (0, 0))));
    assert!(d.layout.contains(&("入力".to_string(), (40, 120))));
    assert!(d.layout.contains(&("out".to_string(), (240, 120))));
    let text = d.to_toml();
    // Steps that are gone are not written back.
    assert!(!text.contains("gone"), "{text}");
    assert!(text.contains("[layout]\n\"入力\" = [40, 120]"), "{text}");
    let again = parse(&text).unwrap();
    assert_eq!(again.steps, d.steps);
    assert_eq!(again.layout.len(), 2);
    for bad in [
        "[layout]\nout = 3\n",
        "[layout]\nout = ['a', 1]\n",
        "layout = 1\n",
    ] {
        assert!(
            parse(&format!("[[steps]]\nname='out'\ntype='pass'\n{bad}")).is_err(),
            "{bad}"
        );
    }
}

#[test]
fn graphs() {
    let steps = "[[steps]]\nname='in'\ntype='csv-input'\nfile='a.csv'\n[[steps]]\nname='f'\ntype='filter'\ncondition='x > 1'\nsend='distribute'\n[[steps]]\nname='a'\ntype='csv-output'\nfile='a'\n[[steps]]\nname='b'\ntype='csv-output'\nfile='b'\n";
    let d = parse(&format!(
            "{steps}[[hops]]\nfrom='f'\nto='b'\nwhen='false'\n[[hops]]\nfrom='in'\nto='f'\n[[hops]]\nfrom='f'\nto='a'\n"
        ))
        .unwrap();
    let names: Vec<_> = d.order().unwrap().iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["in", "f", "a", "b"]);
    assert_eq!(parse(&d.to_toml()).unwrap(), d);
    assert!(d.distribute.contains("f"));

    let e = parse(&format!(
        "{steps}[[hops]]\nfrom='in'\nto='f'\n[[hops]]\nfrom='f'\nto='a'\n"
    ))
    .unwrap()
    .order()
    .unwrap_err();
    assert!(e.contains("no rows reach step `b`"), "{e}");
    let e = parse(&format!(
            "{steps}[[hops]]\nfrom='in'\nto='f'\n[[hops]]\nfrom='f'\nto='a'\n[[hops]]\nfrom='in'\nto='b'\nwhen='true'\n"
        ))
        .unwrap()
        .order()
        .unwrap_err();
    assert!(e.contains("needs a filter step"), "{e}");
    let loopy = "[[steps]]\nname='in'\ntype='csv-input'\nfile='a'\n[[steps]]\nname='p'\ntype='pass'\n[[steps]]\nname='q'\ntype='pass'\n[[steps]]\nname='o'\ntype='csv-output'\nfile='o'\n[[hops]]\nfrom='in'\nto='p'\n[[hops]]\nfrom='p'\nto='q'\n[[hops]]\nfrom='q'\nto='p'\n[[hops]]\nfrom='q'\nto='o'\n";
    let e = parse(loopy).unwrap().order().unwrap_err();
    assert!(e.contains("loop through: p, q"), "{e}");
    let e = parse("[[steps]]\nname='a'\ntype='pass'\nsend='copies'").unwrap_err();
    assert!(e.contains("unknown `send"), "{e}");
}

#[test]
fn substitution_and_types() {
    let look = |n: &str| (n == "YM").then(|| "202611".to_string());
    assert_eq!(substitute("a_${YM}.csv", &look).unwrap(), "a_202611.csv");
    assert_eq!(substitute("${X}${Y}", &look).unwrap_err(), ["X", "Y"]);
    assert_eq!(
        parse_type("DECIMAL(12, 2)").unwrap(),
        DataType::Decimal {
            precision: 12,
            scale: 2
        }
    );
    assert!(parse_type("decimal(2,5)").is_err());
}

#[test]
fn tags_are_read_checked_and_written() {
    let steps = "[[steps]]\nname='in'\ntype='csv-input'\nfile='a'\n[[steps]]\nname='o'\ntype='csv-output'\nfile='o'\n";
    let def = parse(&format!("tags = [' 月次 ', '経理', '月次']\n{steps}")).unwrap();
    assert_eq!(def.tags, ["月次", "経理"]);
    assert_eq!(parse(&def.to_toml()).unwrap().tags, def.tags);
    assert!(!parse(steps).unwrap().to_toml().contains("tags"));
    for (bad, says) in [
        ("'月次'", "list of texts"),
        ("[1]", "list of texts"),
        ("['']", "empty"),
        ("[\"a\\nb\"]", "line break"),
    ] {
        let e = parse(&format!("tags = {bad}\n{steps}")).unwrap_err();
        assert!(e.contains(says), "{e}");
    }
}
