use hoppin_core::data::{DataType, Field, Row, Schema, Value};
use hoppin_engine::{
    definition::parse,
    reliability,
    transform::{Outcome, Transform},
};
fn transform(settings: &str) -> Box<dyn Transform + Send> {
    let d = parse(&format!("[[steps]]\nname='t'\n{settings}")).unwrap();
    let hoppin_engine::definition::StepKind::Reliability(c) = &d.steps[0].kind else {
        panic!()
    };
    reliability::build(c).unwrap()
}
fn schema() -> Schema {
    Schema::new(vec![
        Field::new("id", DataType::Integer),
        Field::new("parent", DataType::Integer),
        Field::new("label", DataType::String),
    ])
}
fn node(id: i64, parent: Option<i64>) -> Row {
    Row {
        row: id as u64 + 1,
        values: vec![
            Value::Int(id),
            parent.map(Value::Int).unwrap_or(Value::Null),
            Value::Text(format!("item{id}")),
        ],
    }
}
fn hierarchy(settings: &str) -> Box<dyn Transform + Send> {
    let mut t = transform(&format!(
        "type='hierarchy'\nid='id'\nparent='parent'\n{settings}"
    ));
    t.output_schema(&schema()).unwrap();
    t
}
fn forest(t: &mut dyn Transform) {
    for r in [node(3, Some(2)), node(1, None), node(2, Some(1))] {
        t.apply(r).unwrap();
    }
}
#[test]
fn ancestor_rows_preserve_typed_ids_and_nearest_first_distances() {
    let mut t = hierarchy("mode='ancestors'\nmax-rows=3");
    forest(&mut *t);
    let rows = t.finish().unwrap().collect::<Result<Vec<_>, _>>().unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(
        rows.iter()
            .map(|r| (&r.values[0], &r.values[5], &r.values[6]))
            .collect::<Vec<_>>(),
        vec![
            (&Value::Int(3), &Value::Int(2), &Value::Int(1)),
            (&Value::Int(3), &Value::Int(1), &Value::Int(2)),
            (&Value::Int(2), &Value::Int(1), &Value::Int(1))
        ]
    );
    assert_eq!(rows[0].row, 4);
    assert_eq!(rows[0].values[3], Value::Text("[\"1\",\"2\",\"3\"]".into()));
    assert_eq!(rows[0].values[4], Value::Int(2));
}
#[test]
fn self_inclusion_and_custom_columns_have_exact_output_schema() {
    let mut t = transform(
        "type='hierarchy'\nid='id'\nparent='parent'\nmode='ancestors'\ninclude-self=true\nancestor-column='ancestor'\ndistance-column='distance'\nmax-rows=6",
    );
    let out = t.output_schema(&schema()).unwrap();
    assert_eq!(out.fields[5], Field::new("ancestor", DataType::Integer));
    assert_eq!(out.fields[6], Field::new("distance", DataType::Integer));
    forest(&mut *t);
    let rows = t.finish().unwrap().collect::<Result<Vec<_>, _>>().unwrap();
    assert_eq!(rows.len(), 6);
    assert_eq!(&rows[0].values[5..], &[Value::Int(3), Value::Int(0)]);
    assert_eq!(&rows[3].values[5..], &[Value::Int(1), Value::Int(0)]);
}
#[test]
fn legacy_paths_and_empty_roots_keep_their_cardinality() {
    let mut t = hierarchy("");
    forest(&mut *t);
    let rows = t.finish().unwrap().collect::<Result<Vec<_>, _>>().unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(
        rows.iter().map(|r| r.values[4].clone()).collect::<Vec<_>>(),
        [Value::Int(2), Value::Int(0), Value::Int(1)]
    );
    let mut t = hierarchy("mode='ancestors'");
    t.apply(node(1, None)).unwrap();
    assert_eq!(t.finish().unwrap().count(), 0);
    let mut t = hierarchy("mode='ancestors'");
    assert_eq!(t.finish().unwrap().count(), 0);
}
#[test]
fn all_forest_errors_and_expansion_limits_fail_before_any_output() {
    for (config, nodes, message) in [
        (
            "mode='ancestors'\nmax-rows=2",
            vec![node(3, Some(2)), node(1, None), node(2, Some(1))],
            "max-rows",
        ),
        (
            "max-depth=2",
            vec![node(1, None), node(2, Some(1)), node(3, Some(2))],
            "max-depth",
        ),
        (
            "",
            vec![node(1, None), node(2, Some(99))],
            "parent does not exist",
        ),
        (
            "",
            vec![node(1, None), node(2, Some(3)), node(3, Some(2))],
            "cycle",
        ),
        (
            "mode='ancestors'\ninclude-self=true\nmax-rows=5",
            vec![node(1, None), node(2, Some(1)), node(3, Some(2))],
            "max-rows",
        ),
    ] {
        let mut t = hierarchy(config);
        for row in nodes {
            t.apply(row).unwrap();
        }
        let e = t.finish().err().unwrap();
        assert!(e.to_string().contains(message), "{e}");
        assert!(t.finish().is_err());
    }
}
#[test]
fn a_failed_input_cannot_publish_the_preceding_subset() {
    let mut t = hierarchy("");
    t.apply(node(1, None)).unwrap();
    assert!(t.apply(node(1, None)).is_err());
    assert!(t.finish().is_err());
    let mut t = hierarchy("memory='1'");
    assert!(t.apply(node(1, None)).is_err());
    assert!(t.finish().is_err());
}
#[test]
fn long_paths_use_linear_validation_state_and_lazy_emission() {
    let mut t = hierarchy("max-depth=3000\nmemory='2 MiB'");
    for id in (0..3000).rev() {
        t.apply(node(id, if id == 0 { None } else { Some(id - 1) }))
            .unwrap();
    }
    let mut rows = t.finish().unwrap();
    let row = rows.next().unwrap().unwrap();
    assert_eq!(row.values[4], Value::Int(2999));
    assert_eq!(row.values.len(), 5);
    assert_eq!(rows.count(), 2999);
}
#[test]
fn invalid_options_and_name_collisions_are_rejected() {
    for c in [
        "mode='bad'",
        "max-rows=0",
        "mode='paths'\ninclude-self=true",
        "mode='ancestors'\nancestor-column='x'\ndistance-column='x'",
    ] {
        assert!(
            parse(&format!(
                "[[steps]]\nname='t'\ntype='hierarchy'\nid='id'\nparent='parent'\n{c}"
            ))
            .is_err()
        );
    }
    let mut t = transform(
        "type='hierarchy'\nid='id'\nparent='parent'\nmode='ancestors'\nancestor-column='label'",
    );
    assert!(t.output_schema(&schema()).is_err());
}
fn convert(from: &str, to: &str, input: &str, extra: &str) -> Result<(Value, DataType), String> {
    let mut t = transform(&format!(
        "type='unit-convert'\ncolumn='x'\ninto='converted'\nfrom='{from}'\nto='{to}'\n{extra}"
    ));
    let out = t
        .output_schema(&Schema::new(vec![Field::new("x", DataType::String)]))
        .map_err(|e| e.to_string())?;
    match t
        .apply(Row {
            row: 1,
            values: vec![if input == "NULL" {
                Value::Null
            } else {
                Value::Text(input.into())
            }],
        })
        .map_err(|e| e.to_string())?
    {
        Outcome::Keep(r) => Ok((r.values[1].clone(), out.fields[1].ty)),
        _ => panic!(),
    }
}
#[test]
fn catalog_dimensions_and_exact_conversion_definitions() {
    for (from, to, input, expected) in [
        ("mi", "km", "1", "1.609344"),
        ("acre", "m2", "1", "4046.8564224"),
        ("oz", "g", "1", "28.349523125"),
        ("US-gal", "L", "1", "3.785411784"),
        ("Imp-gal", "L", "1", "4.54609"),
        ("ft3", "L", "1", "28.316846592"),
        ("kWh", "J", "2", "7200000"),
        ("bar", "Pa", "1", "100000"),
        ("atm", "Pa", "1", "101325"),
        ("km/h", "m/s", "18", "5"),
        ("kn", "km/h", "1", "1.852"),
        ("week", "h", "1", "168"),
        ("nm", "mm", "1", "0.000001"),
        ("m/s", "km/h", "1", "3.6"),
    ] {
        assert_eq!(
            convert(from, to, input, "rounding='error'").unwrap().0,
            Value::Decimal(expected.into()),
            "{from}->{to}"
        );
    }
    assert!(
        convert("m", "kg", "1", "")
            .unwrap_err()
            .contains("dimensions")
    );
    assert!(convert("gal", "L", "1", "").is_err());
    assert!(convert("pa", "Pa", "1", "").is_err());
    assert_eq!(convert("m", "cm", "NULL", "").unwrap().0, Value::Null);
}
#[test]
fn temperature_offsets_use_exact_rationals_without_intermediate_rounding() {
    for (from, to, input, expected) in [
        ("F", "C", "32", "0"),
        ("F", "C", "212", "100"),
        ("C", "F", "-40", "-40"),
        ("C", "K", "0", "273.15"),
        ("K", "F", "0", "-459.67"),
        ("°F", "°C", "68", "20"),
    ] {
        assert_eq!(
            convert(from, to, input, "rounding='error'").unwrap().0,
            Value::Decimal(expected.into())
        );
    }
}
#[test]
fn output_rounding_is_explicit_half_even_symmetric_and_schema_compatible() {
    for (n, want) in [
        ("1.005", "1"),
        ("1.015", "1.02"),
        ("-1.005", "-1"),
        ("-1.015", "-1.02"),
        ("0.005", "0"),
        ("0.015", "0.02"),
    ] {
        let (v, ty) = convert("m", "m", n, "scale=2").unwrap();
        assert_eq!(v, Value::Decimal(want.into()));
        assert_eq!(
            ty,
            DataType::Decimal {
                precision: 38,
                scale: 2
            }
        );
        hoppin_engine::transform::cast(&v, ty).unwrap();
    }
    assert!(
        convert("s", "min", "1", "rounding='error'")
            .unwrap_err()
            .contains("requires rounding")
    );
    assert_eq!(
        convert("s", "min", "1", "scale=4").unwrap().0,
        Value::Decimal("0.0167".into())
    );
}
#[test]
fn exact_large_values_and_custom_affine_factors_do_not_use_binary_floats() {
    let value = "99999999999999999999999999999999999999";
    assert_eq!(
        convert("m", "m", value, "scale=0\nrounding='error'")
            .unwrap()
            .0,
        Value::Decimal(value.into())
    );
    assert!(
        convert("m", "cm", value, "scale=0")
            .unwrap_err()
            .contains("exceeds")
    );
    assert_eq!(
        convert(
            "custom",
            "other",
            "10",
            "factor='2.5'\noffset='-1'\nscale=2\nrounding='error'"
        )
        .unwrap()
        .0,
        Value::Decimal("24".into())
    );
    assert!(convert("m", "m", "NaN", "").is_err());
    assert!(convert("m", "m", "1e100", "").is_err());
}
#[test]
fn every_catalog_entry_converts_to_itself_and_has_unique_symbol() {
    let mut seen = std::collections::HashSet::new();
    for unit in reliability::units::CATALOG {
        assert!(seen.insert(unit.symbol));
        assert_eq!(
            convert(unit.symbol, unit.symbol, "123.45", "rounding='error'")
                .unwrap()
                .0,
            Value::Decimal("123.45".into())
        );
    }
    assert!(seen.len() > 60);
}
#[test]
fn expansion_failure_preserves_every_deferred_branch() {
    let d = tempfile::tempdir().unwrap();
    for file in ["out.csv", "raw.csv"] {
        std::fs::write(d.path().join(file), "existing").unwrap();
    }
    let src = "[[steps]]\nname='nodes'\ntype='data-grid'\ncolumns=['id','parent']\nrows=[['leaf','child'],['root',''],['child','root']]\n[[steps]]\nname='ancestors'\ntype='hierarchy'\nid='id'\nparent='parent'\nmode='ancestors'\nmax-rows=2\n[[steps]]\nname='out'\ntype='csv-output'\nfile='out.csv'\n[[steps]]\nname='raw'\ntype='csv-output'\nfile='raw.csv'\n[[hops]]\nfrom='nodes'\nto='ancestors'\n[[hops]]\nfrom='ancestors'\nto='out'\n[[hops]]\nfrom='nodes'\nto='raw'";
    let e = hoppin_engine::runner::run(
        &parse(src).unwrap(),
        &hoppin_engine::runner::RunOptions {
            base_dir: d.path().into(),
            ..Default::default()
        },
    )
    .unwrap_err();
    assert!(e.contains("max-rows"));
    for file in ["out.csv", "raw.csv"] {
        assert_eq!(
            std::fs::read_to_string(d.path().join(file)).unwrap(),
            "existing"
        );
    }
}
#[test]
fn unit_output_can_be_saved_with_its_declared_scale() {
    let d = tempfile::tempdir().unwrap();
    let src = "[[steps]]\nname='in'\ntype='data-grid'\ncolumns=['x']\nrows=[['1']]\n[[steps]]\nname='convert'\ntype='unit-convert'\ncolumn='x'\ninto='minutes'\nfrom='s'\nto='min'\nscale=4\n[[steps]]\nname='snapshot'\ntype='reference-output'\nfile='units.hoppin-ref'\nreference='Durations'\nversion='v1'";
    let def = parse(src).unwrap();
    assert_eq!(def, parse(&def.to_toml()).unwrap());
    hoppin_engine::runner::run(
        &def,
        &hoppin_engine::runner::RunOptions {
            base_dir: d.path().into(),
            ..Default::default()
        },
    )
    .unwrap();
    let text = std::fs::read_to_string(d.path().join("units.hoppin-ref")).unwrap();
    assert!(text.contains("decimal(38,4)"));
    assert!(text.contains("0.0167"));
}
