use hoppin_core::data::{DataType, Field, Row, Schema, Value};
use hoppin_engine::{
    definition::{self, StepKind},
    join::{Lookup, LookupOptions, MatchMode},
    reliability,
    transform::{Outcome, Transform},
};
fn schema(names: &[&str]) -> Schema {
    Schema::new(
        names
            .iter()
            .map(|n| Field::new(*n, DataType::String))
            .collect(),
    )
}
fn row(values: &[&str]) -> Row {
    Row {
        row: 1,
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
        vec![("name".into(), "name".into())],
        vec![("value".into(), "value".into())],
        vec![],
        Some(1),
    );
    l.options(o);
    l.second_input(&schema(&["name", "region", "value"]))
        .unwrap();
    l.output_schema(&schema(&["name", "country"])).unwrap();
    l
}
fn options(mode: MatchMode) -> LookupOptions {
    LookupOptions {
        mode: Some(mode),
        fuzzy_threshold: Some(0.6),
        match_count: Some("count".into()),
        ..Default::default()
    }
}
fn one(l: &mut Lookup, main: Row) -> Vec<Row> {
    l.second_done().unwrap().for_each(|r| {
        r.unwrap();
    });
    match l.apply(main).unwrap() {
        Outcome::Keep(r) => vec![r],
        Outcome::Many(r) => r,
        _ => panic!(),
    }
}
#[test]
fn blocking_supports_more_than_ten_thousand_reference_keys_and_mapped_names() {
    let mut o = options(MatchMode::First);
    o.block_by = vec![("country".into(), "region".into())];
    let mut l = lookup(o);
    l.apply(row(&["recorc-12000", "group-12000"])).unwrap();
    for i in 0..20000 {
        l.apply_second(row(&[
            &format!("record-{i}"),
            &format!("group-{i}"),
            &format!("v{i}"),
        ]))
        .unwrap();
    }
    let rows = l
        .second_done()
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].values[2].to_string(), "v12000");
    assert_eq!(rows[0].values[3], Value::Int(1));
}
#[test]
fn fuzzy_first_last_all_collect_and_count_follow_reference_input_order() {
    for (mode, expected) in [
        (MatchMode::First, "first"),
        (MatchMode::Last, "third"),
        (MatchMode::Count, "3"),
    ] {
        let mut l = lookup(options(mode));
        for r in [
            row(&["cat", "x", "first"]),
            row(&["bat", "x", "second"]),
            row(&["cat", "x", "third"]),
        ] {
            l.apply_second(r).unwrap();
        }
        let out = one(&mut l, row(&["hat", "x"]));
        assert_eq!(out[0].values[2].to_string(), expected);
    }
    for mode in [MatchMode::All, MatchMode::Collect] {
        let mut l = lookup(options(mode));
        for v in [("cat", "first"), ("bat", "second"), ("cat", "third")] {
            l.apply_second(row(&[v.0, "x", v.1])).unwrap();
        }
        let out = one(&mut l, row(&["hat", "x"]));
        if mode == MatchMode::All {
            assert_eq!(
                out.iter()
                    .map(|r| r.values[2].to_string())
                    .collect::<Vec<_>>(),
                ["first", "second", "third"]
            );
        } else {
            assert_eq!(
                out[0].values[2].to_string(),
                "[\"first\",\"second\",\"third\"]"
            );
        }
    }
}
#[test]
fn normalization_and_null_policies_preserve_original_values_and_keys() {
    let mut o = options(MatchMode::All);
    o.fuzzy_threshold = Some(1.0);
    o.fuzzy_normalize = true;
    o.matched_key = Some("key".into());
    let mut l = lookup(o);
    l.apply_second(row(&[" ＡＢＣ ", "x", "original"])).unwrap();
    l.apply_second(row(&["abc", "x", "lower"])).unwrap();
    let out = one(&mut l, row(&["AbC", "x"]));
    assert_eq!(out.len(), 2);
    assert_eq!(out[0].values[2].to_string(), "original");
    assert_eq!(out[0].values[4].to_string(), "[\" ＡＢＣ \"]");
    for (key, expected) in [("NULL", "null"), ("", "empty")] {
        let mut l = lookup(options(MatchMode::First));
        l.apply_second(row(&["NULL", "x", "null"])).unwrap();
        l.apply_second(row(&["", "x", "empty"])).unwrap();
        assert_eq!(
            one(&mut l, row(&[key, "x"]))[0].values[2].to_string(),
            expected
        );
    }
    let mut o = options(MatchMode::First);
    o.nulls_equal = Some(false);
    o.block_by = vec![("country".into(), "region".into())];
    let mut l = lookup(o);
    l.apply_second(row(&["abc", "NULL", "ignored"])).unwrap();
    assert_eq!(
        one(&mut l, row(&["abc", "NULL"]))[0].values[3],
        Value::Int(0)
    );
}
#[test]
fn exact_hash_matches_avoid_unnecessary_edit_work_and_hot_blocks_fail_closed() {
    let mut l = lookup(options(MatchMode::First));
    for i in 0..100 {
        l.apply_second(row(&[&format!("{}{i:03}", "x".repeat(500)), "x", "yes"]))
            .unwrap();
    }
    assert_eq!(
        one(&mut l, row(&[&format!("{}099", "x".repeat(500)), "x"]))[0].values[2].to_string(),
        "yes"
    );
    let mut l = lookup(options(MatchMode::Count));
    for i in 0..10000 {
        l.apply_second(row(&[&format!("k{i}"), "x", "v"])).unwrap();
    }
    assert!(
        l.apply_second(row(&["overflow", "x", "v"]))
            .unwrap_err()
            .message
            .contains("block exceeds")
    );
}
fn cluster(settings: &str) -> Box<dyn Transform + Send> {
    let def=definition::parse(&format!("[[steps]]\nname='cluster'\ntype='fuzzy-cluster'\ncolumns=['name']\nblock-by=['region']\n{settings}")).unwrap();
    let StepKind::Reliability(c) = &def.steps[0].kind else {
        panic!()
    };
    let mut t = reliability::build(c).unwrap();
    t.output_schema(&schema(&["name", "region"])).unwrap();
    t
}
#[test]
fn connected_components_bridge_prior_groups_and_replay_spilled_rows_in_order() {
    let mut c = cluster("threshold=0.75\nmemory='8192'");
    for r in [
        row(&["aaaa", "x"]),
        row(&["aabb", "x"]),
        row(&["aaab", "x"]),
        row(&["aaaa", "other"]),
    ] {
        c.apply(r).unwrap();
    }
    for _ in 0..1000 {
        c.apply(row(&["aaaa", "x"])).unwrap();
    }
    let out = c.finish().unwrap().collect::<Result<Vec<_>, _>>().unwrap();
    assert_eq!(out.len(), 1004);
    for (i, r) in out.iter().enumerate() {
        assert_eq!(r.values.len(), 5);
        if i == 3 {
            assert_eq!(r.values[2], Value::Int(4));
            assert_eq!(r.values[3], Value::Int(1));
        } else {
            assert_eq!(r.values[2], Value::Int(1));
            assert_eq!(r.values[3], Value::Int(1003));
            assert_eq!(r.values[4].to_string(), "[\"aaaa\"]");
        }
    }
    assert_eq!(out[1].values[0].to_string(), "aabb");
}
#[test]
fn cluster_normalization_and_null_block_keys_are_explicit() {
    let mut c = cluster("threshold=1.0\nnormalize=true");
    for r in [
        row(&[" ＡＢＣ ", "x"]),
        row(&["abc", "x"]),
        row(&["abc", "NULL"]),
        row(&["abc", "NULL"]),
        row(&["NULL", "x"]),
        row(&["NULL", "x"]),
    ] {
        c.apply(r).unwrap();
    }
    let out = c.finish().unwrap().collect::<Result<Vec<_>, _>>().unwrap();
    assert_eq!(out[0].values[3], Value::Int(2));
    for r in &out[2..] {
        assert_eq!(r.values[3], Value::Int(1));
    }
    let mut c = cluster("threshold=1.0\nnulls-equal=true");
    for r in [
        row(&["NULL", "NULL"]),
        row(&["NULL", "NULL"]),
        row(&["", "NULL"]),
    ] {
        c.apply(r).unwrap();
    }
    let out = c.finish().unwrap().collect::<Result<Vec<_>, _>>().unwrap();
    assert_eq!(out[0].values[3], Value::Int(2));
    assert_eq!(out[2].values[3], Value::Int(1));
}
#[test]
fn candidate_work_size_and_memory_limits_never_silently_drop_candidates() {
    let mut c = cluster("threshold=0.9");
    let mut stopped = false;
    for i in 0..100 {
        if c.apply(row(&[&format!("{}{i:03}", "x".repeat(500)), "x"]))
            .is_err()
        {
            stopped = true;
            break;
        }
    }
    assert!(stopped);
    let mut c = cluster("threshold=0.8");
    assert!(c.apply(row(&[&"x".repeat(513), "x"])).is_err());
    let mut normalized = cluster("normalize=true");
    let error = normalized
        .apply(row(&[&format!("{}abc", " ".repeat(4096)), "x"]))
        .unwrap_err();
    assert!(error.message.contains("4096 characters"));
    let mut c = cluster("memory='1'");
    assert!(c.apply(row(&["x", "x"])).is_err());
}
#[test]
fn lookup_blocking_options_and_cluster_settings_round_trip() {
    for block in [
        "['country']",
        "{country='region'}",
        "[['country','region']]",
    ] {
        let text = format!(
            "[[steps]]\nname='match'\ntype='lookup'\nfrom='ref'\nkeys=['name']\nvalues=['value']\nfuzzy-threshold=0.8\nblock-by={block}\nfuzzy-normalize=true\n"
        );
        let a = definition::parse(&text).unwrap();
        assert_eq!(a, definition::parse(&a.to_toml()).unwrap());
        let StepKind::Lookup { options, .. } = &a.steps[0].kind else {
            panic!()
        };
        assert_eq!(options.block_by.len(), 1);
    }
    let c=definition::parse("[[steps]]\nname='cluster'\ntype='fuzzy-cluster'\ncolumns=['name']\nblock-by=['region']\nthreshold=0.75\n").unwrap();
    assert_eq!(c, definition::parse(&c.to_toml()).unwrap());
}

#[test]
fn a_resource_failure_cannot_publish_incomplete_clusters_through_error_routing() {
    use hoppin_engine::runner::{RunOptions, run};
    let mut candidate = cluster("threshold=0.8");
    candidate.apply(row(&["aaaa", "JP"])).unwrap();
    assert!(candidate.apply(row(&[&"x".repeat(513), "JP"])).is_err());
    assert!(
        candidate
            .finish()
            .err()
            .unwrap()
            .message
            .contains("output withheld")
    );
    let d = tempfile::tempdir().unwrap();
    std::fs::write(
        d.path().join("input.csv"),
        format!("name,region\naaaa,JP\n{},JP\n", "x".repeat(513)),
    )
    .unwrap();
    std::fs::write(d.path().join("candidates.csv"), "keep candidates").unwrap();
    std::fs::write(d.path().join("errors.csv"), "keep errors").unwrap();
    let def = definition::parse(
        r#"
[[steps]]
name='input'
type='csv-input'
file='input.csv'
header=true
[[steps]]
name='cluster'
type='fuzzy-cluster'
columns=['name']
block-by=['region']
[[steps]]
name='out'
type='csv-output'
file='candidates.csv'
[[steps]]
name='errors'
type='csv-output'
file='errors.csv'
[[hops]]
from='input'
to='cluster'
[[hops]]
from='cluster'
to='out'
[[hops]]
from='cluster'
to='errors'
when='error'
"#,
    )
    .unwrap();
    let result = run(
        &def,
        &RunOptions {
            base_dir: d.path().into(),
            ..Default::default()
        },
    );
    let error = result.unwrap_err();
    assert!(error.contains("512 characters"), "{error}");
    assert_eq!(
        std::fs::read_to_string(d.path().join("candidates.csv")).unwrap(),
        "keep candidates"
    );
    assert_eq!(
        std::fs::read_to_string(d.path().join("errors.csv")).unwrap(),
        "keep errors"
    );
}
