//! Queries run without SQLite give what SQLite gives: the same rows in the
//! same order, or the same error.

use super::*;

/// A small generator, so that a failure can be repeated.
struct Random(u64);

impl Random {
    fn below(&mut self, n: u64) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1);
        (self.0 >> 33) % n
    }

    fn pick<'a>(&mut self, of: &[&'a str]) -> &'a str {
        of[self.below(of.len() as u64) as usize]
    }
}

const DEC: DataType = DataType::Decimal {
    precision: 38,
    scale: 6,
};

const COLUMNS: [(&str, DataType); 8] = [
    ("id", DataType::Integer),
    ("name", DataType::String),
    ("price", DEC),
    ("qty", DataType::Integer),
    ("t", DataType::String),
    ("d", DataType::Date),
    ("b", DataType::Boolean),
    ("f", DataType::Float),
];

/// `-` is NULL. With `bad`, some text read as a number is not one.
fn rows(seed: u64, n: u64, bad: bool) -> Vec<Vec<Value>> {
    let mut r = Random(seed);
    (0..n)
        .map(|i| {
            let id = i.to_string();
            let text = [
                id.as_str(),
                r.pick(&["a", "b", "B", "東京", "", "-"]),
                r.pick(&["0.10", "1.5", "-2", "3", "1234567890123456.25", "-0", "-"]),
                r.pick(&["0", "1", "2", "5", "-"]),
                if bad && r.below(9) == 0 {
                    "x"
                } else {
                    r.pick(&["1", "10", "2.50", "001", "9001", "-"])
                },
                r.pick(&["2026-01-01", "2025-12-31", "-"]),
                r.pick(&["true", "false", "-"]),
                r.pick(&["0", "-0.0", "1.5", "1e30", "-"]),
            ]
            .map(str::to_string);
            text.iter()
                .zip(COLUMNS)
                .map(|(v, (_, ty))| match v.as_str() {
                    "-" => Value::Null,
                    v => crate::transform::cast(&Value::Text(v.to_string()), ty).unwrap(),
                })
                .collect()
        })
        .collect()
}

const QUERIES: &[&str] = &[
    "SELECT * FROM input",
    "SELECT name, price, t, d, b, f FROM input",
    "SELECT * FROM input WHERE qty > 1",
    "SELECT * FROM input WHERE price >= 1.5 OR price IS NULL",
    "SELECT id FROM input WHERE t > 2",
    "SELECT id, t FROM input WHERE t > 2 AND t < 100 AND name = 'a'",
    "SELECT id FROM input WHERE name = 'a' AND t > 2",
    "SELECT id FROM input WHERE t > 2 OR t < 1",
    "SELECT id FROM input WHERE NOT (qty = 1) AND NOT b",
    "SELECT id FROM input WHERE (qty > 1 AND name <> 'b') OR b",
    "SELECT id FROM input WHERE NOT (qty > 1 AND name = 'b')",
    "SELECT id FROM input WHERE d >= DATE '2026-01-01' AND name IN ('a', 'B', '東京')",
    "SELECT id FROM input WHERE qty BETWEEN 1 AND 2 AND f > 0.5",
    "SELECT id, qty * 2 AS q, price * qty AS total, upper(name) AS u FROM input",
    "SELECT id, price + id, round(price * 1.1, 2) FROM input WHERE price > 0",
    "SELECT id, t + 1 FROM input WHERE qty > 0",
    "SELECT id, t + 1 FROM input LIMIT 5",
    "SELECT id, qty = 1, name IS NULL, qty > 1 AND b FROM input",
    "SELECT * FROM input LIMIT 7",
    "SELECT * FROM input LIMIT 7 OFFSET 3",
    "SELECT * FROM input WHERE qty > 0 LIMIT 4 OFFSET 2",
    "SELECT * FROM input WHERE t > 1 LIMIT 3",
    "SELECT * FROM input LIMIT 0",
    "SELECT * FROM input ORDER BY name",
    "SELECT * FROM input ORDER BY name DESC, qty, price DESC",
    "SELECT * FROM input ORDER BY price LIMIT 6",
    "SELECT * FROM input ORDER BY d DESC, b LIMIT 9 OFFSET 4",
    "SELECT name, f FROM input ORDER BY f, 1",
    "SELECT id, name FROM input ORDER BY name, qty LIMIT 30",
    "SELECT * FROM input ORDER BY qty DESC, name LIMIT 1100 OFFSET 40",
    "SELECT id, price * 2 AS p FROM input ORDER BY p DESC",
    "SELECT DISTINCT name FROM input",
    "SELECT DISTINCT name, qty FROM input",
    "SELECT DISTINCT price FROM input",
    "SELECT DISTINCT f, b FROM input LIMIT 4",
    "SELECT DISTINCT name, qty FROM input ORDER BY 1",
    "SELECT DISTINCT qty, name FROM input ORDER BY 1 DESC LIMIT 3",
    "SELECT count(*), count(qty), sum(qty), sum(price), avg(price), min(name), max(price) FROM input",
    "SELECT count(*), sum(price), avg(qty), max(d) FROM input WHERE id < 0",
    "SELECT name, count(*) AS n, sum(price) AS total FROM input GROUP BY name",
    "SELECT name, qty, sum(qty), min(price), max(f) FROM input GROUP BY name, qty",
    "SELECT sum(price), name FROM input WHERE qty > 0 GROUP BY name ORDER BY 1 DESC",
    "SELECT name, count(*) FROM input GROUP BY name ORDER BY 2 LIMIT 2",
    "SELECT price, count(*) FROM input GROUP BY price",
    "SELECT f, sum(id) FROM input GROUP BY f",
    "SELECT d, avg(id), count(b) FROM input GROUP BY d ORDER BY d DESC",
    "SELECT t, sum(t) FROM input GROUP BY t",
    "SELECT name, sum(f) FROM input GROUP BY name",
    "SELECT name FROM input GROUP BY name",
    "SELECT id, price * qty AS a, price * qty AS b, t + 1 AS c, t + 1 AS d FROM input",
    "SELECT id, CASE WHEN qty > 1 THEN 'big' WHEN qty = 1 THEN name ELSE t END AS c FROM input",
    "SELECT id, CASE qty WHEN 1 THEN price WHEN 2 THEN id END AS c FROM input",
    "SELECT id, CASE WHEN qty > 0 THEN price ELSE 0 END AS c, CASE WHEN b THEN f ELSE price END AS g FROM input",
    "SELECT id, CASE WHEN name = 'a' THEN t + 1 ELSE 0 END AS c FROM input",
    "SELECT name, sum(CASE WHEN qty > 1 THEN price ELSE 0 END) AS s FROM input GROUP BY name",
    "SELECT id FROM input WHERE name LIKE 'a%' OR t LIKE '_0%1'",
    "SELECT id, name LIKE '%京', name NOT LIKE '_' FROM input",
    "SELECT id FROM input WHERE t LIKE '%0!%%' ESCAPE '!' OR qty LIKE '1%' OR price LIKE '%.%'",
    "SELECT id, name ILIKE 'B%' FROM input",
    "SELECT id, name || '-' || t AS a, id || qty AS c, price || '円' AS p, b || name AS q, f || '' AS r FROM input",
    "SELECT id, CAST(price AS varchar) AS a, CAST(qty AS decimal) AS b, CAST(d AS timestamp) AS c FROM input",
    "SELECT id, CAST(t AS integer) AS a FROM input",
    "SELECT id, TRY_CAST(t AS integer) AS a, TRY_CAST(name AS date) AS b FROM input WHERE CAST(qty AS varchar) = '1'",
    "SELECT name, count(*) AS n FROM input GROUP BY name HAVING count(*) > 2",
    "SELECT name, sum(price) AS s FROM input GROUP BY name HAVING sum(price) > 3 AND name <> 'a' ORDER BY name",
    "SELECT name FROM input GROUP BY name HAVING sum(qty) >= 4 OR max(t) IS NULL OR avg(price) < 1",
    "SELECT count(*) FROM input HAVING count(*) > 5",
    "SELECT qty, min(name), count(name) FROM input GROUP BY qty HAVING min(name) < 'b' AND NOT count(name) = 1",
    "SELECT t, sum(t) FROM input GROUP BY t HAVING count(*) > 1",
    "SELECT id, row_number() OVER (ORDER BY id) AS n FROM input",
    "SELECT *, row_number() OVER (PARTITION BY name ORDER BY price DESC, id) AS n FROM input",
    "SELECT id, name, qty, rank() OVER (PARTITION BY name ORDER BY qty) AS r, dense_rank() OVER (PARTITION BY name ORDER BY qty) AS d FROM input",
    "SELECT id, name, lag(price) OVER (PARTITION BY name ORDER BY d) AS a, lag(qty, 3, 0) OVER (PARTITION BY name ORDER BY d) AS b FROM input ORDER BY name, id",
    "SELECT id, lead(id) OVER (PARTITION BY name ORDER BY qty DESC) AS a, lead(t, 2, 'z') OVER (PARTITION BY name ORDER BY qty DESC) AS b, lag(id, 0) OVER (PARTITION BY name ORDER BY qty DESC) AS c FROM input",
    "SELECT id, sum(qty) OVER (PARTITION BY name ORDER BY d) AS s, count(*) OVER (PARTITION BY name ORDER BY d) AS n, count(qty) OVER (PARTITION BY name ORDER BY d) AS m FROM input",
    "SELECT id, sum(price) OVER (PARTITION BY name) AS s, avg(price) OVER (PARTITION BY name) AS a, min(t) OVER (PARTITION BY name) AS lo, max(price) OVER (PARTITION BY name) AS hi FROM input",
    "SELECT id, sum(qty) OVER () AS s FROM input",
    "SELECT id, sum(price) OVER (ORDER BY name, f) AS s FROM input ORDER BY 2, 1",
    "SELECT name, sum(qty) OVER (PARTITION BY name ORDER BY d DESC) AS s, d FROM input WHERE qty > 0",
    "SELECT name, qty, row_number() OVER (PARTITION BY name ORDER BY qty) AS n FROM input ORDER BY qty LIMIT 12 OFFSET 2",
    "SELECT id, row_number() OVER (PARTITION BY name ORDER BY t) AS n FROM input WHERE t > 2 LIMIT 5",
    "SELECT * FROM (SELECT id, name, row_number() OVER (PARTITION BY name ORDER BY price DESC, id) AS p FROM input) AS x WHERE p <= 3",
    "SELECT id, p FROM (SELECT id, name, rank() OVER (ORDER BY qty) AS p FROM input) AS x WHERE p > 2 AND name = 'a' ORDER BY 2, 1 LIMIT 4",
];

/// The result, or the error; and whether SQLite was left out.
fn run(
    query: &str,
    rows: &[Vec<Value>],
    memory: Option<usize>,
    sqlite: bool,
) -> (Result<String, String>, bool) {
    let mut s = SqlStep::new(query, &[], memory).unwrap();
    if sqlite {
        s = s.sqlite_only();
    }
    s.input_names(&["input"], None);
    let schema = Schema::new(COLUMNS.iter().map(|(n, t)| Field::new(*n, *t)).collect());
    let schema = match s.output_schema(&schema) {
        Ok(schema) => schema,
        Err(e) => return (Err(e.to_string()), false),
    };
    let simple = s.native.is_some();
    let result = (|| {
        for (i, values) in rows.iter().enumerate() {
            s.apply(Row {
                row: i as u64 + 1,
                values: values.clone(),
            })?;
        }
        let rows = s.finish()?.collect::<Result<Vec<_>, _>>()?;
        Ok(format!("{schema:?}\n{rows:?}"))
    })();
    (result.map_err(|e: DataError| e.to_string()), simple)
}

#[test]
fn the_same_with_and_without_sqlite() {
    let mut simple = 0;
    for query in QUERIES {
        for seed in 0..12 {
            let n = [0, 1, 7, 40, 2500, 60][seed as usize % 6];
            let data = rows(seed + 1, n, seed % 2 == 1);
            // Little memory sends rows to files, and large results to SQLite.
            for memory in [None, Some(4096)] {
                let (with, _) = run(query, &data, memory, true);
                let (without, used) = run(query, &data, memory, false);
                assert_eq!(without, with, "{query}, seed {seed}, memory {memory:?}");
                simple += u32::from(used);
            }
        }
    }
    let all = QUERIES.len() as u32 * 24;
    // Only a handful of these are left to SQLite.
    assert!(simple > all * 9 / 10, "{simple} of {all} without SQLite");
}

const JOINS: &[&str] = &[
    "SELECT input.id, input.name, m.v FROM input JOIN m ON m.name = input.name",
    "SELECT input.id, name, m.w FROM input JOIN m USING (name)",
    "SELECT input.id, m.v, m.w FROM input LEFT JOIN m ON input.name = m.name",
    "SELECT input.id, m.v FROM input LEFT JOIN m ON input.name = m.name AND m.qty = input.qty",
    "SELECT m.v, input.id FROM m INNER JOIN input ON input.name = m.name",
    "SELECT m.v, input.id FROM m LEFT JOIN input ON input.price = m.price",
    "SELECT input.id, m.v FROM input JOIN m ON m.name = input.name WHERE m.qty > 0 AND input.id < 20",
    "SELECT input.id, m.v FROM input LEFT JOIN m ON m.name = input.name WHERE m.v IS NULL",
    "SELECT input.id, input.t + m.w AS x FROM input JOIN m ON m.name = input.name",
    "SELECT input.id, m.w, m.v FROM input JOIN m ON m.name = input.name ORDER BY 2, 1",
    "SELECT input.id, m.v FROM input JOIN m ON m.name = input.name ORDER BY 2 LIMIT 5 OFFSET 2",
    "SELECT input.id, m.v FROM input JOIN m ON m.name = input.name LIMIT 9",
    "SELECT m.w, count(*), sum(input.price), max(input.f) FROM input JOIN m ON m.name = input.name GROUP BY m.w",
    "SELECT DISTINCT m.w FROM input LEFT JOIN m ON m.name = input.name",
];

fn run_joined(
    query: &str,
    main: &[Vec<Value>],
    second: &[Vec<Value>],
    memory: Option<usize>,
    sqlite: bool,
) -> (Result<String, String>, bool) {
    let mut s = SqlStep::new(query, &[], memory).unwrap();
    if sqlite {
        s = s.sqlite_only();
    }
    s.input_names(&["input"], Some("m"));
    let schema = Schema::new(COLUMNS.iter().map(|(n, t)| Field::new(*n, *t)).collect());
    let other = Schema::new(vec![
        Field::new("name", DataType::String),
        Field::new("v", DataType::Integer),
        Field::new("w", DataType::Integer),
        Field::new("qty", DataType::Integer),
        Field::new("price", DEC),
    ]);
    s.second_input(&other).unwrap();
    let schema = s.output_schema(&schema).unwrap();
    let simple = s.native.is_some();
    let result = (|| {
        for (i, values) in second.iter().enumerate() {
            s.apply_second(Row {
                row: i as u64 + 1,
                values: values.clone(),
            })?;
        }
        for (i, values) in main.iter().enumerate() {
            s.apply(Row {
                row: i as u64 + 1,
                values: values.clone(),
            })?;
        }
        let rows = s.finish()?.collect::<Result<Vec<_>, _>>()?;
        Ok(format!("{schema:?}\n{rows:?}"))
    })();
    (result.map_err(|e: DataError| e.to_string()), simple)
}

/// Rows of the second table: several of a name, some without one.
fn others(seed: u64, n: u64) -> Vec<Vec<Value>> {
    let mut r = Random(seed);
    (0..n)
        .map(|i| {
            let name = r.pick(&["a", "b", "B", "東京", "", "-", "c"]);
            vec![
                match name {
                    "-" => Value::Null,
                    n => Value::Text(n.into()),
                },
                Value::Int(i as i64),
                Value::Int(r.below(4) as i64),
                Value::Int(r.below(3) as i64),
                match r.pick(&["0.10", "1.5", "3", "-"]) {
                    "-" => Value::Null,
                    v => crate::transform::cast(&Value::Text(v.into()), DEC).unwrap(),
                },
            ]
        })
        .collect()
}

#[test]
fn joins_the_same_with_and_without_sqlite() {
    for query in JOINS {
        for seed in 0..8 {
            let main = rows(
                seed + 1,
                [0, 1, 7, 40, 300, 60, 25, 9][seed as usize],
                seed % 2 == 1,
            );
            let second = others(seed + 100, [5, 0, 7, 30, 12, 200, 3, 1][seed as usize]);
            for memory in [None, Some(4096)] {
                let (with, _) = run_joined(query, &main, &second, memory, true);
                let (without, used) = run_joined(query, &main, &second, memory, false);
                assert!(used, "{query}");
                assert_eq!(without, with, "{query}, seed {seed}, memory {memory:?}");
            }
        }
    }
}

/// With many groups, the rows go to SQLite part way through.
#[test]
fn the_same_when_given_up_part_way() {
    let data = rows(3, 130_000, false);
    for query in [
        "SELECT id, count(*), sum(price) FROM input WHERE id % 7 <> 0 GROUP BY id HAVING count(*) > 0",
        "SELECT id, sum(qty) FROM input GROUP BY id ORDER BY 1 DESC LIMIT 20",
        "SELECT name, count(*) FROM input GROUP BY name",
    ] {
        let (with, _) = run(query, &data, None, true);
        let (without, _) = run(query, &data, None, false);
        assert!(with.is_ok(), "{query}: {with:?}");
        assert_eq!(without, with, "{query}");
    }
}

#[test]
fn says_how_a_query_runs() {
    for (query, how) in [
        ("SELECT name FROM input WHERE qty > 1", "without SQLite"),
        ("SELECT random() AS r FROM input", "random"),
        (
            "SELECT a.id FROM input a JOIN input b ON a.id > b.id",
            "a join",
        ),
        (
            "SELECT id, row_number() OVER (ORDER BY id) AS n FROM input",
            "without SQLite",
        ),
        (
            "SELECT id, ntile(3) OVER (ORDER BY id) AS n FROM input",
            "a window function",
        ),
        (
            "SELECT name FROM input GROUP BY name HAVING count(DISTINCT id) > 1",
            "HAVING",
        ),
        (
            "SELECT CASE WHEN id > 0 THEN 1 ELSE 0 END AS c FROM input",
            "without SQLite",
        ),
        (
            "SELECT name FROM input WHERE name LIKE ' JOIN %'",
            "without SQLite",
        ),
        (
            "SELECT id FROM input WHERE id IN (SELECT id FROM input)",
            "a subquery",
        ),
    ] {
        let mut s = SqlStep::new(query, &[], None).unwrap();
        s.input_names(&["input"], None);
        let schema = Schema::new(COLUMNS.iter().map(|(n, t)| Field::new(*n, *t)).collect());
        s.output_schema(&schema).unwrap();
        let got = s.explain().unwrap();
        assert!(got.contains(how), "{query}: {got}");
    }
}
