//! What `formal/dimension/` models: the periods of the versions of one
//! natural key, whatever order the changes are dated in.

use super::*;

fn spec() -> DimensionSpec {
    let pair = |n: &str| vec![(n.to_string(), n.to_string())];
    DimensionSpec {
        url: String::new(),
        table: "d".into(),
        keys: pair("k"),
        fields: pair("v"),
        update: Vec::new(),
        update_all: Vec::new(),
        key: "tk".into(),
        new_key: NewKey::TableMax,
        output: None,
        version: Some("version".into()),
        valid_from: "from".into(),
        valid_to: "to".into(),
        date: Some("at".into()),
        start: START.into(),
        end: END.into(),
        trim: true,
    }
}

/// Applies `(day, value)` changes to one key; returns which were rejected and
/// the versions as `(from, to, value)`.
fn history(changes: &[(u8, i64)]) -> (Vec<bool>, Vec<(String, String, String)>) {
    let mut step = Dimension::new(spec());
    let schema = Schema::new(vec![
        Field::new("k", DataType::String),
        Field::new("v", DataType::Integer),
        Field::new("at", DataType::String),
    ]);
    step.output_schema(&schema).unwrap();
    // As after reading an empty table.
    step.current = Some(HashMap::new());
    step.compare = vec![Compare::default(); 2];
    let rejected = changes
        .iter()
        .map(|(day, value)| {
            let row = Row {
                row: 0,
                values: vec![
                    Value::Text("a".into()),
                    Value::Int(*value),
                    Value::Text(format!("2026-01-{day:02} 00:00:00")),
                ],
            };
            matches!(step.apply(row).unwrap(), Outcome::Reject { .. })
        })
        .collect();
    let versions = step
        .current
        .unwrap()
        .into_values()
        .flatten()
        .map(|c| (c.from, c.to, c.values[0].clone().unwrap()))
        .collect();
    (rejected, versions)
}

#[test]
fn a_change_dated_before_the_current_version_is_rejected() {
    let (rejected, versions) = history(&[(1, 1), (10, 2), (5, 3), (10, 4), (12, 5)]);
    assert_eq!(rejected, [false, false, true, false, false]);
    for pair in versions.windows(2) {
        assert_eq!(pair[0].1, pair[1].0);
        assert!(pair[0].0 <= pair[0].1);
    }
}

#[test]
fn dimension_cases() {
    use std::fmt::Write as _;
    let mut state = 0x853c_49e6_748f_ea9bu64;
    let mut below = move |n: u64| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state % n
    };
    // Times as the model writes them: days, with 0 for the start and 99 for
    // the end.
    let day = |s: &str| match s {
        START => 0,
        END => 99,
        s => s[8..10].parse::<u8>().unwrap(),
    };
    let mut cases = String::new();
    for _ in 0..12000 {
        let changes: Vec<(u8, i64)> = (0..below(9))
            .map(|_| (1 + below(12) as u8, below(3) as i64))
            .collect();
        let (rejected, versions) = history(&changes);
        let list = |items: Vec<String>| items.join(";");
        writeln!(
            cases,
            "{}\t{}\t{}",
            list(changes.iter().map(|(d, v)| format!("{d},{v}")).collect()),
            list(rejected.iter().map(|r| u8::from(*r).to_string()).collect()),
            list(
                versions
                    .iter()
                    .map(|(f, t, v)| format!("{},{},{v}", day(f), day(t)))
                    .collect()
            ),
        )
        .unwrap();
    }
    if let Ok(file) = std::env::var("HOPPIN_DIMENSION_CASES") {
        std::fs::write(file, cases).unwrap();
    }
}
