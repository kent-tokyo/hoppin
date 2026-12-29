//! Grouping on disk gives the groups and results grouping in memory gives,
//! whatever the values and however the rows are cut into runs.

use super::*;

fn run(rows: &[Row], memory: Option<usize>, schema: &Schema) -> Vec<String> {
    let aggregates = [
        "count()",
        "count(v)",
        "sum(v)",
        "avg(v)",
        "min(v)",
        "max(v)",
        "count_distinct(v)",
        "first(v)",
        "last(v)",
        "median(v)",
        "concat(v)",
    ];
    let aggs = aggregates
        .iter()
        .enumerate()
        .map(|(i, a)| (format!("a{i}"), Aggregate::parse(a).unwrap()))
        .collect();
    let mut step = GroupBy::new(vec!["k".into(), "j".into()], aggs, memory);
    step.output_schema(schema).unwrap();
    for row in rows {
        assert_eq!(step.apply(row.clone()).unwrap(), Outcome::Hold);
    }
    let mut out: Vec<String> = step
        .finish()
        .unwrap()
        .map(|r| format!("{:?}", r.unwrap().values))
        .collect();
    // Without spilling, too, groups come out in key order; compared as a set
    // so that only their contents count.
    out.sort();
    out
}

#[test]
fn groups_on_disk_equal_groups_in_memory() {
    let schema = Schema::new(vec![
        Field::new("k", DataType::Float),
        Field::new("j", DataType::String),
        Field::new("v", DataType::Integer),
    ]);
    let keys = [
        Value::Null,
        Value::Float(0.0),
        Value::Float(-0.0),
        Value::Float(1.0),
        Value::Int(1),
        Value::Int(0),
        Value::Decimal("1.00".into()),
        Value::Decimal("0.5".into()),
        Value::Float(0.5),
    ];
    let texts = ["", "a", "a\u{1f}tb", "tb", "1"];
    let mut state = 0x2545_f491_4f6c_dd1du64;
    let mut below = move |n: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % n as u64) as usize
    };
    for case in 0..300 {
        let rows: Vec<Row> = (0..below(60))
            .map(|i| Row {
                row: i as u64,
                values: vec![
                    keys[below(keys.len())].clone(),
                    Value::Text(texts[below(texts.len())].into()),
                    if below(5) == 0 {
                        Value::Null
                    } else {
                        Value::Int(below(9) as i64 - 4)
                    },
                ],
            })
            .collect();
        // 1 byte: a run per row. The others cut the runs elsewhere.
        for memory in [1, 200 + below(2000)] {
            assert_eq!(
                run(&rows, Some(memory), &schema),
                run(&rows, None, &schema),
                "case {case}, memory {memory}, rows {rows:?}"
            );
        }
    }
}

/// What the Lean model of `formal/spill/` is compared with: the groups read
/// back from disk.
#[test]
fn spill_cases() {
    use std::fmt::Write as _;
    let schema = Schema::new(vec![
        Field::new("k", DataType::Integer),
        Field::new("v", DataType::Integer),
    ]);
    let mut state = 0x853c_49e6_748f_ea9bu64;
    let mut below = move |n: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % n as u64) as usize
    };
    let text = |v: &Value| match v {
        Value::Null => "N".to_string(),
        v => v.to_string().replace(", ", "+"),
    };
    let mut cases = String::new();
    for _ in 0..10_000 {
        let rows: Vec<(i64, Option<i64>)> = (0..below(12))
            .map(|_| {
                let v = (below(4) != 0).then(|| below(9) as i64 - 4);
                (below(4) as i64, v)
            })
            .collect();
        let aggs = [
            "count()",
            "sum(v)",
            "min(v)",
            "max(v)",
            "first(v)",
            "last(v)",
            "concat(v)",
        ]
        .iter()
        .enumerate()
        .map(|(i, a)| (format!("a{i}"), Aggregate::parse(a).unwrap()))
        .collect();
        // A few hundred bytes at most: the rows are spread over several runs.
        let mut step = GroupBy::new(vec!["k".into()], aggs, Some(1 + below(400)));
        step.output_schema(&schema).unwrap();
        for (i, (k, v)) in rows.iter().enumerate() {
            let values = vec![Value::Int(*k), v.map_or(Value::Null, Value::Int)];
            let row = Row {
                row: i as u64,
                values,
            };
            step.apply(row).unwrap();
        }
        let groups: Vec<String> = step
            .finish()
            .unwrap()
            .map(|r| {
                let values = r.unwrap().values;
                values.iter().map(text).collect::<Vec<_>>().join(",")
            })
            .collect();
        let rows: Vec<String> = rows
            .iter()
            .map(|(k, v)| format!("{k},{}", v.map_or("N".into(), |v| v.to_string())))
            .collect();
        writeln!(cases, "{}\t{}", rows.join(";"), groups.join(";")).unwrap();
    }
    if let Ok(file) = std::env::var("HOPPIN_SPILL_CASES") {
        std::fs::write(file, cases).unwrap();
    }
}
