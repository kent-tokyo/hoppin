use super::*;
use crate::spill::sort_rows;
use hoppin_core::date::Date;

fn values() -> Vec<Value> {
    let date = |d| Date::new(2026, 12, d).unwrap();
    let at = |d, hour, nanos| Timestamp {
        date: date(d),
        hour,
        minute: 0,
        second: 0,
        nanos,
    };
    let mut v = vec![
        Value::Null,
        Value::Bool(false),
        Value::Bool(true),
        Value::Date(date(1)),
        Value::Date(date(2)),
        Value::Timestamp(at(1, 0, 0)),
        Value::Timestamp(at(1, 0, 1)),
        Value::Timestamp(at(1, 23, 0)),
    ];
    for i in [i64::MIN, -256, -1, 0, 1, 255, 256, i64::MAX] {
        v.push(Value::Int(i));
    }
    for s in [
        "",
        "a",
        "a ",
        "ab",
        "b",
        "é",
        "あ",
        "長い長い長い長い長い名前1",
        "長い長い長い長い長い名前2",
    ] {
        v.push(Value::Text(s.to_string()));
    }
    v
}

/// Enough rows that several threads decode them.
fn rows(count: usize) -> Vec<Row> {
    let v = values();
    let mut seed = 7usize;
    (0..count)
        .map(|n| {
            seed = seed.wrapping_mul(1103515245).wrapping_add(12345) % 2147483648;
            Row {
                row: n as u64,
                values: vec![
                    v[seed % v.len()].clone(),
                    v[(seed / 97) % v.len()].clone(),
                    Value::Int(n as i64),
                ],
            }
        })
        .collect()
}

#[test]
fn held_rows_sort_as_rows_do() {
    let rows = rows(20_000);
    for desc in [[false, false], [true, false], [false, true], [true, true]] {
        let keys: Vec<Key> = (0..2)
            .map(|index| Key {
                index,
                desc: desc[index],
                ignore_case: false,
            })
            .collect();
        let mut held = Held::default();
        for r in &rows {
            assert!(held.push(&keys, r));
        }
        let mut expected = rows.clone();
        sort_rows(&keys, &mut expected);
        let sorted: Vec<Row> = held.into_sorted().collect::<Result<_, _>>().unwrap();
        assert!(sorted == expected, "desc {desc:?}");
    }
}

#[test]
fn turns_down_what_bytes_cannot_order() {
    let keys = [Key {
        index: 0,
        desc: false,
        ignore_case: false,
    }];
    let mut held = Held::default();
    let row = |v| Row {
        row: 1,
        values: vec![v],
    };
    assert!(held.push(&keys, &row(Value::Int(1))));
    for v in [
        Value::Float(1.0),
        Value::Decimal("1.5".to_string()),
        Value::Text("a\0b".to_string()),
    ] {
        assert!(!held.push(&keys, &row(v)));
    }
    assert_eq!(held.into_rows().unwrap(), vec![row(Value::Int(1))]);
}
