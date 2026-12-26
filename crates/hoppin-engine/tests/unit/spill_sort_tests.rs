use super::*;

/// `sort_rows` orders like a stable sort with `cmp_rows`.
#[test]
fn packed_sort_matches_plain_sort() {
    let words = [
        "",
        "a",
        "ab",
        "abc",
        "b",
        "東京",
        "東京都",
        "客户137",
        "客户13",
        "x\0y",
    ];
    let mut seed = 7u64;
    let mut next = move |n: u64| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        (seed >> 33) % n
    };
    for round in 0..2000 {
        // Some rounds with more distinct values than get ranks.
        let many = round == 1999;
        let count = if many { 9000 } else { next(40) };
        let rows: Vec<Row> = (0..count)
            .map(|row| Row {
                row,
                values: (0..3)
                    .map(|_| {
                        if round % 5 == 0 && next(10) == 0 {
                            return Value::Null;
                        }
                        // The NUL word only now and then: it turns packing off.
                        let limit = if round % 7 == 0 {
                            words.len()
                        } else {
                            words.len() - 1
                        };
                        let mut s = words[next(limit as u64) as usize].to_string();
                        if next(3) == 0 {
                            s.push_str(words[next(limit as u64) as usize]);
                        }
                        if many {
                            s.push_str(&next(100_000).to_string());
                        }
                        Value::Text(s)
                    })
                    .collect(),
            })
            .collect();
        let keys: Vec<Key> = (0..1 + next(3))
            .map(|_| Key {
                index: next(3) as usize,
                desc: next(2) == 0,
                ignore_case: false,
            })
            .collect();
        let mut plain = rows.clone();
        plain.sort_by(|a, b| cmp_rows(&keys, &a.values, &b.values));
        let mut packed = rows;
        sort_rows(&keys, &mut packed);
        let order = |r: &[Row]| r.iter().map(|r| r.row).collect::<Vec<_>>();
        assert_eq!(order(&packed), order(&plain), "{keys:?}");
    }
}
