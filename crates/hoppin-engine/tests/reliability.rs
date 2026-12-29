//! Public definition -> execution tests, including failures before publish.
use hoppin_core::data::{DataType, Field, Row, Schema, Value};
use hoppin_engine::definition::{self, StepKind};
use hoppin_engine::join::{Lookup, LookupOptions, MatchMode, Unmatched};
use hoppin_engine::reliability::{self, Profiler};
use hoppin_engine::runner::{RunOptions, run};
use hoppin_engine::transform::{Outcome, Transform};
fn s(names: &[&str]) -> Schema {
    Schema::new(
        names
            .iter()
            .map(|n| Field::new(*n, DataType::String))
            .collect(),
    )
}
fn r(n: u64, values: &[&str]) -> Row {
    Row {
        row: n,
        values: values
            .iter()
            .map(|s| {
                if *s == "NULL" {
                    Value::Null
                } else {
                    Value::Text((*s).into())
                }
            })
            .collect(),
    }
}
fn lookup(o: LookupOptions) -> Lookup {
    let mut l = Lookup::new(
        vec![("code".into(), "code".into())],
        vec![("price".into(), "price".into())],
        vec![],
        Some(1),
    );
    l.options(o);
    l.second_input(&s(&["code", "price", "start", "end", "rank", "version"]))
        .unwrap();
    l.output_schema(&s(&["code", "date"])).unwrap();
    l
}
fn lookup_rows(o: LookupOptions, refs: &[Row], main: Row) -> Result<Vec<Row>, String> {
    let mut l = lookup(o);
    l.apply(main).unwrap();
    for row in refs {
        l.apply_second(row.clone()).map_err(|e| e.message)?;
    }
    l.second_done()
        .map_err(|e| e.message)?
        .map(|r| r.map_err(|e| e.message))
        .collect()
}
fn refs() -> Vec<Row> {
    vec![
        r(1, &["A", "100", "2025-01-01", "2026-04-01", "2", "v1"]),
        r(2, &["A", "120", "2026-04-01", "2026-10-01", "1", "v1"]),
        r(3, &["A", "150", "2026-10-01", "NULL", "3", "v2"]),
    ]
}
/// A lookup without options works as before: no limit on the table, and
/// messages that say what to change.
#[test]
fn a_plain_lookup_keeps_its_behavior() {
    let rows = lookup_rows(LookupOptions::default(), &refs(), r(4, &["A", "x"])).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].values[2].to_string(), "150");
    let rows = lookup_rows(LookupOptions::default(), &refs(), r(4, &["B", "x"])).unwrap();
    assert_eq!(rows[0].values[2], Value::Null);

    let schema = |defaults: &[(&str, &str)], main: &[&str], ty| {
        let mut l = Lookup::new(
            vec![("code".into(), "code".into())],
            vec![("price".into(), "price".into())],
            defaults
                .iter()
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .collect(),
            None,
        );
        let mut look = s(&["code", "price"]);
        look.fields[1].ty = ty;
        l.second_input(&look).unwrap();
        l.output_schema(&s(main)).unwrap_err().message
    };
    let e = schema(&[("price", "none")], &["code"], DataType::Integer);
    assert!(e.contains("`price`") && e.contains("the default"), "{e}");
    let e = schema(&[("prise", "0")], &["code"], DataType::Integer);
    assert!(e.contains("`price`"), "{e}");
    let e = schema(&[], &["code", "price"], DataType::Integer);
    assert!(e.contains("price_2"), "{e}");
}
#[test]
fn every_lookup_mode_and_metadata() {
    for (mode, expected) in [
        (MatchMode::First, "100"),
        (MatchMode::Last, "150"),
        (MatchMode::Priority, "120"),
        (MatchMode::UniqueOnly, ""),
    ] {
        let o = LookupOptions {
            mode: Some(mode),
            priority: (mode == MatchMode::Priority).then(|| "rank".into()),
            match_count: Some("n".into()),
            match_status: Some("status".into()),
            ..Default::default()
        };
        let rows = lookup_rows(o, &refs(), r(10, &["A", "2026-07-01"])).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].values[2].to_string(), expected);
        assert_eq!(rows[0].values[3].to_string(), "multiple");
        assert_eq!(rows[0].values[4], Value::Int(3));
    }
    let all = lookup_rows(
        LookupOptions {
            mode: Some(MatchMode::All),
            ..Default::default()
        },
        &refs(),
        r(10, &["A", "x"]),
    )
    .unwrap();
    assert_eq!(
        all.iter()
            .map(|r| r.values[2].to_string())
            .collect::<Vec<_>>(),
        ["100", "120", "150"]
    );
    let collected = lookup_rows(
        LookupOptions {
            mode: Some(MatchMode::Collect),
            ..Default::default()
        },
        &refs(),
        r(10, &["A", "x"]),
    )
    .unwrap();
    assert_eq!(
        serde_json::from_str::<Vec<String>>(&collected[0].values[2].to_string()).unwrap(),
        ["100", "120", "150"]
    );
    let counted = lookup_rows(
        LookupOptions {
            mode: Some(MatchMode::Count),
            ..Default::default()
        },
        &refs(),
        r(10, &["A", "x"]),
    )
    .unwrap();
    assert_eq!(
        counted[0].values,
        vec![
            Value::Text("A".into()),
            Value::Text("x".into()),
            Value::Int(3)
        ]
    );
    assert!(
        lookup_rows(
            LookupOptions {
                mode: Some(MatchMode::Error),
                ..Default::default()
            },
            &refs(),
            r(10, &["A", "x"])
        )
        .unwrap_err()
        .contains("3 matches")
    );
}
#[test]
fn temporal_boundaries_open_end_and_original_types() {
    for (date, price) in [
        ("2026-03-15", "100"),
        ("2026-04-01", "120"),
        ("2026-07-01", "120"),
        ("2026-10-01", "150"),
        ("2026-12-01", "150"),
    ] {
        let o = LookupOptions {
            as_of: Some("date".into()),
            valid_from: Some("start".into()),
            valid_to: Some("end".into()),
            match_count: Some("n".into()),
            ..Default::default()
        };
        let rows = lookup_rows(o, &refs(), r(10, &["A", date])).unwrap();
        assert_eq!(rows[0].values[2].to_string(), price);
        assert_eq!(rows[0].values[3], Value::Int(1));
    }
    let o = LookupOptions {
        as_of: Some("date".into()),
        valid_from: Some("start".into()),
        ..Default::default()
    };
    let rows = lookup_rows(o, &refs(), r(10, &["A", "2026-12-01"])).unwrap();
    assert_eq!(rows[0].values[2].to_string(), "150");
    let o = LookupOptions {
        as_of: Some("date".into()),
        valid_from: Some("start".into()),
        valid_to: Some("end".into()),
        ..Default::default()
    };
    let mut overlap = refs();
    overlap[1].values[2] = Value::Text("2026-03-01".into());
    assert!(
        lookup_rows(o, &overlap, r(10, &["A", "2026-07-01"]))
            .unwrap_err()
            .contains("overlapping")
    );
}
#[test]
fn unmatched_nulls_fuzzy_versions_and_budget() {
    assert!(
        lookup_rows(
            LookupOptions {
                unmatched: Unmatched::Skip,
                ..Default::default()
            },
            &refs(),
            r(10, &["Z", "x"])
        )
        .unwrap()
        .is_empty()
    );
    assert!(
        lookup_rows(
            LookupOptions {
                unmatched: Unmatched::Error,
                ..Default::default()
            },
            &refs(),
            r(10, &["NULL", "x"])
        )
        .is_err()
    );
    let o = LookupOptions {
        version_column: Some("version".into()),
        reference_version: Some("v1".into()),
        ..Default::default()
    };
    assert_eq!(
        lookup_rows(o, &refs(), r(10, &["A", "x"])).unwrap()[0].values[2].to_string(),
        "120"
    );
    let o = LookupOptions {
        fuzzy_threshold: Some(0.6),
        match_score: Some("score".into()),
        matched_key: Some("key".into()),
        ..Default::default()
    };
    let rr = vec![r(1, &["東京支店", "100", "x", "x", "1", "v1"])];
    let rows = lookup_rows(o, &rr, r(2, &["東京支社", "x"])).unwrap();
    assert_eq!(rows[0].values[2].to_string(), "100");
    assert_eq!(rows[0].values.last(), Some(&Value::Float(0.75)));
    let mut l = lookup(LookupOptions {
        reference_memory: Some("1".into()),
        ..Default::default()
    });
    assert!(
        l.apply_second(refs().remove(0))
            .unwrap_err()
            .message
            .contains("reference index")
    );
}
fn make_transform(settings: &str) -> Box<dyn Transform + Send> {
    let def=definition::parse(&format!("[[steps]]\nname='in'\ntype='data-grid'\ncolumns=['a']\nrows=[]\n[[steps]]\nname='test'\n{settings}\n[[steps]]\nname='end'\ntype='pass'\n")).unwrap();
    match &def.steps[1].kind {
        StepKind::Reliability(c) => reliability::build(c).unwrap(),
        _ => panic!(),
    }
}
#[test]
fn contract_reorders_preserves_optional_and_quarantines_overflow() {
    let mut t = make_transform(
        "type='schema-contract'\ncolumns={id='string',amount='integer',note='string'}\noptional=['note']\ncast=true\nmax-length={id=3}",
    );
    let out = t.output_schema(&s(&["id", "amount"])).unwrap();
    assert_eq!(
        out.names().collect::<Vec<_>>(),
        ["amount", "id", "note", "quality_report"]
    );
    let Outcome::Keep(row) = t.apply(r(1, &["001", "20"])).unwrap() else {
        panic!()
    };
    assert_eq!(row.values[0], Value::Int(20));
    assert_eq!(row.values[2], Value::Null);
    assert!(matches!(
        t.apply(r(2, &["1234", "20"])).unwrap(),
        Outcome::Reject { .. }
    ));
    let mut missing = make_transform("type='schema-contract'\ncolumns={missing='string'}");
    assert!(missing.output_schema(&s(&["id"])).is_err());
}
#[test]
fn gate_checks_cross_column_conditions_and_warns_then_replays_spills() {
    let mut gate = make_transform(
        "type='quality-gate'\nmemory='1'\nrules=[{name='valid',metric='failure-rate',condition='a <= b',max='0',action='warn'},{name='rows',metric='row-count',min='2'}]",
    );
    gate.output_schema(&s(&["a", "b"])).unwrap();
    gate.apply(r(1, &["2", "1"])).unwrap();
    gate.apply(r(2, &["1", "2"])).unwrap();
    let rows = gate
        .finish()
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(rows.len(), 2);
    assert!(rows[0].values[2].to_string().contains("warning"));
    assert_eq!(rows[1].row, 2);
    let mut gate = make_transform(
        "type='quality-gate'\nrules=[{name='nulls',metric='null-rate',columns=['a'],max='0.01'}]",
    );
    gate.output_schema(&s(&["a"])).unwrap();
    gate.apply(r(1, &["NULL"])).unwrap();
    assert!(gate.finish().is_err());
}
#[test]
fn profiling_is_bounded_and_detects_quality_signals() {
    let mut p = Profiler::new(s(&["id", "name", "amount", "date"]), 5);
    for row in [
        r(1, &["001", " ＡＢＣ ", "1", "2026-01-01"]),
        r(2, &["002", "ABC", "2", "2026/01/02"]),
        r(3, &["003", "x", "3", "2026-01-03"]),
        r(4, &["004", "x", "oops", "2026-01-04"]),
        r(5, &["005", "x", "1000", "2026-01-05"]),
        r(6, &["006", "x", "1", "2026-01-06"]),
    ] {
        p.observe(&row);
    }
    let report = p.report();
    assert_eq!(report.rows_seen, 6);
    assert_eq!(report.sampled_rows, 5);
    assert!(!report.complete);
    assert!(report.columns[0].primary_key_candidate);
    assert!(
        report.columns[0]
            .findings
            .contains(&"leading-zero-risk".into())
    );
    assert!(
        report.columns[1]
            .findings
            .contains(&"spelling-variants".into())
    );
    assert!(
        report.columns[2]
            .findings
            .contains(&"numeric-contamination".into())
    );
    assert!(
        report.columns[3]
            .findings
            .contains(&"mixed-date-formats".into())
    );
}
#[test]
fn reconciliation_exact_money_tolerances_and_exclusions() {
    let mut t = make_transform(
        "type='reconcile'\nfrom='other'\nmetrics=['count','sum:amount']\ntolerance={'sum:amount'='0.01'}\nexcluded-rows=1\nexclusion-reason='one rejected row'",
    );
    t.second_input(&s(&["amount"])).unwrap();
    t.output_schema(&s(&["amount"])).unwrap();
    t.apply(r(1, &["9007199254740993.10"])).unwrap();
    t.apply(r(2, &["0"])).unwrap();
    t.apply_second(r(1, &["9007199254740993.11"])).unwrap();
    let rows = t.finish().unwrap().collect::<Result<Vec<_>, _>>().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1].values[3].to_string(), "0.01");
    assert_eq!(rows[0].values[5].to_string(), "pass");
}
#[test]
fn hierarchy_cycle_and_unit_dimensions() {
    let mut h = make_transform("type='hierarchy'\nid='id'\nparent='parent'");
    h.output_schema(&s(&["id", "parent"])).unwrap();
    h.apply(r(1, &["child", "root"])).unwrap();
    h.apply(r(2, &["root", "NULL"])).unwrap();
    let rows = h.finish().unwrap().collect::<Result<Vec<_>, _>>().unwrap();
    assert_eq!(rows[0].values[3], Value::Int(1));
    let mut h = make_transform("type='hierarchy'\nid='id'\nparent='parent'");
    h.output_schema(&s(&["id", "parent"])).unwrap();
    h.apply(r(1, &["A", "B"])).unwrap();
    h.apply(r(2, &["B", "A"])).unwrap();
    assert!(h.finish().is_err());
    let mut u = make_transform("type='unit-convert'\ncolumn='a'\ninto='m'\nfrom='cm'\nto='m'");
    u.output_schema(&s(&["a"])).unwrap();
    let Outcome::Keep(row) = u.apply(r(1, &["100"])).unwrap() else {
        panic!()
    };
    assert_eq!(row.values[1], Value::Decimal("1".into()));
    let mut u = make_transform("type='unit-convert'\ncolumn='a'\ninto='x'\nfrom='cm'\nto='kg'");
    assert!(u.output_schema(&s(&["a"])).is_err());
}
#[test]
fn new_settings_survive_definition_roundtrip() {
    for settings in [
        "type='lookup'\nfrom='ref'\nkeys=['id']\nvalues=['price']\nmode='all'\nmatch-count='n'\nmatch-status='status'\nmatched-key='key'\nas-of='date'\nvalid-from='start'\nvalid-to='end'",
        "type='quality-gate'\nrules=[{name='n',metric='row-count',min='1'}]\nnote='a note'",
        "type='schema-contract'\ncolumns={id='string'}\nmax-length={id=10}\nnote='a note'",
        "type='reconcile'\nfrom='ref'\nmetrics=['count']\ntolerance={count='1'}",
        "type='external-udf'\ntransport='process'\nprogram='/usr/bin/python3'\narguments=['-I','/path/to/udf.py','{input}']\ncolumns=['id']\noutputs={normalized='string'}",
    ] {
        let mut text = format!("[[steps]]\nname='test'\n{settings}\n");
        if cfg!(windows) {
            // An absolute path there starts with a drive.
            text = text.replace("/usr/bin/python3", r"C:\Python\python.exe");
        }
        let a = definition::parse(&text).unwrap();
        let written = a.to_toml();
        let b = definition::parse(&written).unwrap();
        assert_eq!(a, b, "{written}");
    }
}
#[test]
fn failed_quality_gate_does_not_replace_any_published_file() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("in.csv"), "id\nA\nA\n").unwrap();
    std::fs::write(dir.path().join("out.csv"), "keep me").unwrap();
    let def=definition::parse("[[steps]]\nname='in'\ntype='csv-input'\nfile='in.csv'\n[[steps]]\nname='quality'\ntype='quality-gate'\nrules=[{name='unique',metric='duplicate-count',columns=['id'],max='0'}]\n[[steps]]\nname='out'\ntype='csv-output'\nfile='out.csv'\n").unwrap();
    let e = run(
        &def,
        &RunOptions {
            base_dir: dir.path().into(),
            ..Default::default()
        },
    )
    .unwrap_err();
    assert!(e.contains("quality-gate"), "{e}");
    assert_eq!(
        std::fs::read_to_string(dir.path().join("out.csv")).unwrap(),
        "keep me"
    );
}

#[cfg(unix)]
#[test]
fn external_process_batches_are_typed_bounded_and_fail_closed() {
    let mut udf = make_transform(
        "type='external-udf'\ntransport='process'\nprogram='/bin/cat'\narguments=['{input}']\ncolumns=['a']\noutputs={copied='string'}\nbatch-size=2",
    );
    udf.output_schema(&s(&["a"])).unwrap();
    assert_eq!(udf.apply(r(1, &["first"])).unwrap(), Outcome::Hold);
    let Outcome::Many(rows) = udf.apply(r(2, &["second"])).unwrap() else {
        panic!()
    };
    assert_eq!(rows[0].values[1].to_string(), "first");
    assert_eq!(rows[1].values[1].to_string(), "second");
    udf.apply(r(3, &["last"])).unwrap();
    assert_eq!(
        udf.finish()
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()[0]
            .row,
        3
    );
    let mut udf = make_transform(
        "type='external-udf'\ntransport='process'\nprogram='/bin/echo'\narguments=['{input}']\ncolumns=['a']\noutputs={copied='string'}\nbatch-size=1",
    );
    udf.output_schema(&s(&["a"])).unwrap();
    assert!(udf.apply(r(1, &["a"])).is_err());
    let mut udf = make_transform(
        "type='external-udf'\ntransport='process'\nprogram='/bin/cat'\narguments=['{input}']\ncolumns=['a']\noutputs={copied='integer'}\nbatch-size=1",
    );
    udf.output_schema(&s(&["a"])).unwrap();
    assert!(udf.apply(r(1, &["not an integer"])).is_err());
    let mut udf = make_transform(
        "type='external-udf'\ntransport='process'\nprogram='/bin/cat'\narguments=['{input}']\ncolumns=['a']\noutputs={copied='string'}\nmax-bytes=10\nbatch-size=1",
    );
    udf.output_schema(&s(&["a"])).unwrap();
    assert!(udf.apply(r(1, &["too large"])).is_err());
}
#[test]
fn rest_udf_preserves_typed_batch_order() {
    use std::io::{Read, Write};
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = server.local_addr().unwrap();
    let handle = std::thread::spawn(move || {
        let (mut socket, _) = server.accept().unwrap();
        let mut request = Vec::new();
        let mut byte = [0; 1];
        while !request.ends_with(b"\r\n\r\n") {
            socket.read_exact(&mut byte).unwrap();
            request.push(byte[0]);
        }
        let header = String::from_utf8_lossy(&request);
        let length = header
            .lines()
            .find_map(|l| {
                l.to_lowercase()
                    .strip_prefix("content-length:")
                    .and_then(|s| s.trim().parse::<usize>().ok())
            })
            .unwrap();
        let mut body = vec![0; length];
        socket.read_exact(&mut body).unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["rows"].as_array().unwrap().len(), 2);
        let response = r#"{"rows":[["normalized A"],["normalized B"]]}"#;
        write!(
            socket,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}",
            response.len()
        )
        .unwrap();
    });
    let mut udf = make_transform(&format!(
        "type='external-udf'\ntransport='rest'\nurl='http://{address}/udf'\ncolumns=['a']\noutputs={{normalized='string'}}\nbatch-size=2"
    ));
    udf.output_schema(&s(&["a"])).unwrap();
    udf.apply(r(1, &["A"])).unwrap();
    let Outcome::Many(rows) = udf.apply(r(2, &["B"])).unwrap() else {
        panic!()
    };
    assert_eq!(rows[1].values[1].to_string(), "normalized B");
    handle.join().unwrap();
}

#[test]
fn sums_refuse_precision_loss_instead_of_passing_a_false_reconciliation() {
    let mut gate = make_transform(
        "type='quality-gate'\nrules=[{name='sum',metric='sum',columns=['a'],max='79228162514264337593543950335'}]",
    );
    gate.output_schema(&s(&["a"])).unwrap();
    gate.apply(r(1, &["79228162514264337593543950335"]))
        .unwrap();
    assert!(gate.apply(r(2, &["0.1"])).is_err());
    let mut gate = make_transform(
        "type='quality-gate'\nrules=[{name='sum',metric='sum',columns=['a'],min='0'}]",
    );
    gate.output_schema(&s(&["a"])).unwrap();
    assert!(
        gate.apply(r(1, &["0.123456789012345678901234567891"]))
            .is_err()
    );
}
#[test]
fn external_udfs_are_not_allowed_in_local_previews_or_atomic_reject_runs() {
    let def=definition::parse("fail-on-rejected=true\n[[steps]]\nname='in'\ntype='data-grid'\ncolumns=['a']\nrows=[['A']]\n[[steps]]\nname='udf'\ntype='external-udf'\ntransport='rest'\nurl='http://127.0.0.1:1/never-called'\ncolumns=['a']\noutputs={x='string'}\n[[steps]]\nname='end'\ntype='pass'\n").unwrap();
    assert!(def.steps[1].kind.writes());
    let dir = tempfile::tempdir().unwrap();
    let opts = RunOptions {
        base_dir: dir.path().into(),
        ..Default::default()
    };
    assert!(run(&def, &opts).unwrap_err().contains("deferred outputs"));
    let preview = hoppin_engine::runner::LocalPreview {
        roots: &[],
        scratch: dir.path(),
    };
    assert!(preview.plan(&def, &opts).is_err());
}

#[cfg(unix)]
#[test]
fn external_process_enforces_deadlines_response_size_and_row_count() {
    for settings in [
        r#"type='external-udf'
transport='process'
program='/bin/sh'
arguments=['-c','/bin/sleep 1','{input}']
columns=['a']
outputs={x='string'}
batch-size=1
timeout-ms=20"#,
        r#"type='external-udf'
transport='process'
program='/bin/sh'
arguments=['-c','printf "%02000d" 1','{input}']
columns=['a']
outputs={x='string'}
batch-size=1
max-bytes=256"#,
        r#"type='external-udf'
transport='process'
program='/bin/sh'
arguments=['-c',"echo '{\"rows\":[]}'",'{input}']
columns=['a']
outputs={x='string'}
batch-size=1"#,
    ] {
        let mut udf = make_transform(settings);
        udf.output_schema(&s(&["a"])).unwrap();
        assert!(udf.apply(r(1, &["value"])).is_err());
    }
}

#[test]
fn quality_gate_rules_come_from_a_versioned_file() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("in.csv"), "id\n1\n\n3\n").unwrap();
    std::fs::write(
        dir.path().join("rules.toml"),
        "version = '2'\n[[rules]]\nname='rows'\nmetric='row-count'\nmin='1'\n",
    )
    .unwrap();
    let pipeline = |extra: &str| {
        format!(
            "[[steps]]\nname='in'\ntype='csv-input'\nfile='in.csv'\n[[steps]]\nname='gate'\ntype='quality-gate'\nrules-file='rules.toml'\n{extra}\n[[steps]]\nname='out'\ntype='csv-output'\nfile='out.csv'\n"
        )
    };
    let run_with = |extra: &str| {
        let def = definition::parse(&pipeline(extra)).map_err(|e| e.to_string())?;
        let opts = RunOptions {
            base_dir: dir.path().into(),
            ..RunOptions::default()
        };
        run(&def, &opts).map(|_| ()).map_err(|e| e.to_string())
    };
    run_with("rules-version='2'").unwrap();
    let out = std::fs::read_to_string(dir.path().join("out.csv")).unwrap();
    assert!(out.contains("rules_version"), "{out}");
    let digest = {
        use sha2::Digest;
        sha2::Sha256::digest(std::fs::read(dir.path().join("rules.toml")).unwrap())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    };
    run_with(&format!("rules-sha256='{}'", digest.to_uppercase())).unwrap();
    let out = std::fs::read_to_string(dir.path().join("out.csv")).unwrap();
    assert!(out.contains(&digest), "{out}");
    let e = run_with("rules-sha256='00'").unwrap_err();
    assert!(e.contains("SHA-256 is"), "{e}");
    let e = run_with("rules-version='3'").unwrap_err();
    assert!(e.contains("is version 2"), "{e}");
    let e = run_with("rules=[{name='a',metric='row-count',min='1'}]").unwrap_err();
    assert!(e.contains("not both"), "{e}");
}

#[test]
fn documented_master_change_report() {
    let docs = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/generic-reliability.md"
    );
    // A Windows checkout may have CRLF line ends.
    let text = std::fs::read_to_string(docs).unwrap().replace("\r\n", "\n");
    let after = text
        .split("## What a master change affects")
        .nth(1)
        .unwrap();
    let toml = after.split("```toml\n").nth(1).unwrap();
    let toml = toml.split("```").next().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let write = |name: &str, data: &str| std::fs::write(dir.path().join(name), data).unwrap();
    write("master-old.csv", "code,price\nA,10\nB,20\nC,30\n");
    write("master-new.csv", "code,price\nA,10\nB,25\nD,40\n");
    write("orders.csv", "order,code\n1,A\n2,B\n3,C\n4,D\n5,B\n");
    let def = definition::parse(toml).unwrap();
    let opts = RunOptions {
        base_dir: dir.path().into(),
        ..RunOptions::default()
    };
    run(&def, &opts).unwrap();
    let out = std::fs::read_to_string(dir.path().join("affected-orders.csv")).unwrap();
    let rows: Vec<&str> = out.lines().skip(1).collect();
    assert_eq!(rows.len(), 4, "{out}");
    for (order, flag) in [
        ("2", "changed"),
        ("3", "deleted"),
        ("4", "new"),
        ("5", "changed"),
    ] {
        assert!(
            rows.iter()
                .any(|r| r.starts_with(&format!("{order},")) && r.contains(flag)),
            "{out}"
        );
    }
}
