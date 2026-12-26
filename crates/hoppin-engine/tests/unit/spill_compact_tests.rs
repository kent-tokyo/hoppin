use super::*;

#[test]
fn many_runs_become_one_and_keep_their_order() {
    let dir = tempfile::tempdir().unwrap();
    let keys = vec![Key {
        index: 0,
        desc: false,
        ignore_case: false,
    }];
    let row = |k: i64, n: i64| Row {
        row: n as u64,
        values: vec![Value::Int(k), Value::Int(n)],
    };
    let mut runs = Vec::new();
    for n in 0..(MAX_RUNS * 3) as i64 {
        runs.push(Run::write(dir.path(), "t", [row(n % 2, n)]).unwrap());
        compact(dir.path(), "t", &mut runs, &keys).unwrap();
        assert!(runs.len() < MAX_RUNS);
    }
    let mut merge = Merge::new(&runs, keys).unwrap();
    let mut got = Vec::new();
    while let Some(r) = merge.next_row().unwrap() {
        got.push((r.values[0].clone(), r.values[1].clone()));
    }
    let want: Vec<_> = (0..2)
        .flat_map(|k| {
            (0..(MAX_RUNS * 3) as i64)
                .filter(move |n| n % 2 == k)
                .map(move |n| (Value::Int(k), Value::Int(n)))
        })
        .collect();
    assert_eq!(got, want);
}
