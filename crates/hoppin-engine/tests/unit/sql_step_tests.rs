use super::*;

const DEC: DataType = DataType::Decimal {
    precision: 18,
    scale: 2,
};

fn cell(text: &str, ty: DataType) -> Value {
    if text == "-" {
        return Value::Null;
    }
    crate::transform::cast(&Value::Text(text.to_string()), ty).unwrap()
}

struct Input {
    schema: Schema,
    rows: Vec<Vec<Value>>,
}

/// `-` is NULL.
fn input(columns: &[(&str, DataType)], rows: &[&[&str]]) -> Input {
    Input {
        schema: Schema::new(columns.iter().map(|(n, t)| Field::new(*n, *t)).collect()),
        rows: rows
            .iter()
            .map(|r| r.iter().zip(columns).map(|(v, c)| cell(v, c.1)).collect())
            .collect(),
    }
}

fn sales() -> Input {
    input(
        &[
            ("支店", DataType::String),
            ("金額", DEC),
            ("数量", DataType::Integer),
            ("売上日", DataType::Date),
            ("code", DataType::String),
        ],
        &[
            &["東京", "0.10", "1", "2026-11-01", "001"],
            &["大阪", "19.99", "2", "2026-11-02", "1"],
            &["東京", "0.20", "3", "2026-12-01", "x"],
            &["大阪", "-", "4", "-", "-"],
        ],
    )
}

fn stores() -> Input {
    input(
        &[("支店", DataType::String), ("地域", DataType::String)],
        &[&["東京", "関東"], &["名古屋", "中部"]],
    )
}

struct Out {
    schema: Schema,
    rows: Vec<Vec<Value>>,
}

fn run_with(
    sql: &str,
    main: Input,
    second: Option<Input>,
    functions: &[(&str, &str)],
) -> Result<Out, String> {
    let functions: Vec<_> = functions
        .iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect();
    let mut s = SqlStep::new(sql, &functions, None)?;
    s.input_names(&["売上"], second.as_ref().map(|_| "店舗"));
    if let Some(t) = second {
        s.second_input(&t.schema).map_err(|e| e.to_string())?;
        let schema = s.output_schema(&main.schema).map_err(|e| e.to_string())?;
        for (i, values) in t.rows.into_iter().enumerate() {
            let row = Row {
                row: i as u64 + 1,
                values,
            };
            s.apply_second(row).map_err(|e| e.to_string())?;
        }
        return finish(s, schema, main.rows);
    }
    let schema = s.output_schema(&main.schema).map_err(|e| e.to_string())?;
    finish(s, schema, main.rows)
}

fn finish(mut s: SqlStep, schema: Schema, rows: Vec<Vec<Value>>) -> Result<Out, String> {
    for (i, values) in rows.into_iter().enumerate() {
        let row = Row {
            row: i as u64 + 1,
            values,
        };
        s.apply(row).map_err(|e| e.to_string())?;
    }
    let rows = s
        .finish()
        .and_then(|r| {
            r.map(|r| r.map(|r| r.values))
                .collect::<Result<Vec<_>, _>>()
        })
        .map_err(|e| e.to_string())?;
    for r in &rows {
        for (v, f) in r.iter().zip(&schema.fields) {
            assert!(
                v.data_type().is_none_or(|t| match (t, f.ty) {
                    (DataType::Decimal { .. }, DataType::Decimal { .. }) => true,
                    (a, b) => a == b,
                }),
                "{}: {v:?}",
                f.name
            );
        }
    }
    Ok(Out { schema, rows })
}

fn text(t: &Out) -> String {
    t.rows
        .iter()
        .map(|r| {
            r.iter()
                .map(|v| match v {
                    Value::Null => "-".to_string(),
                    v => v.to_string(),
                })
                .collect::<Vec<_>>()
                .join(",")
        })
        .collect::<Vec<_>>()
        .join("|")
}

/// The result of `sql` over [`sales`]: rows split by `|`.
fn q(sql: &str) -> String {
    match run_with(sql, sales(), None, &[]) {
        Ok(t) => text(&t),
        Err(e) => panic!("{sql}\n{e}"),
    }
}

fn q2(sql: &str) -> String {
    match run_with(sql, sales(), Some(stores()), &[]) {
        Ok(t) => text(&t),
        Err(e) => panic!("{sql}\n{e}"),
    }
}

fn fails(sql: &str) -> String {
    match run_with(sql, sales(), Some(stores()), &[]) {
        Ok(t) => panic!("{sql}\nworked: {}", text(&t)),
        Err(e) => e,
    }
}

fn says(sql: &str, part: &str) {
    let e = fails(sql);
    assert!(e.contains(part), "{sql}\n{e}");
}

/// One value calculated for a single row.
fn one(expr: &str) -> String {
    q(&format!("SELECT {expr} AS x FROM 売上 WHERE 数量 = 1"))
}

#[test]
fn sums_by_group_are_exact() {
    assert_eq!(
        q(
            "SELECT 支店, SUM(金額) AS 合計, COUNT(*) AS 件数, COUNT(金額) AS n FROM 売上 GROUP BY 支店 ORDER BY 支店"
        ),
        "大阪,19.99,2,1|東京,0.30,2,2"
    );
    // Adding floats gives 0.30000000000000004.
    assert_eq!(
        q("SELECT 支店 FROM 売上 GROUP BY 支店 HAVING SUM(金額) = 0.3"),
        "東京"
    );
}

#[test]
fn many_amounts_add_up() {
    let rows: Vec<Vec<Value>> = (0..10_000)
        .map(|i| vec![Value::Decimal(format!("{}.{:02}", i, i % 100))])
        .collect();
    let schema = Schema::new(vec![Field::new("a", DEC)]);
    let t = run_with(
        "SELECT SUM(a) s, AVG(a) m FROM input",
        Input { schema, rows },
        None,
        &[],
    );
    assert_eq!(text(&t.unwrap()), "49999950.00,4999.995");
}

#[test]
fn calculates_as_the_calc_step() {
    assert_eq!(one("0.1 + 0.2"), "0.3");
    assert_eq!(one("金額 * 3"), "0.30");
    assert_eq!(one("7 / 2"), "3.5");
    assert_eq!(one("round(1 / 3.0 * 3, 2)"), "1");
    assert_eq!(one("10 - (3 - 2)"), "9");
    assert_eq!(one("2 * (3 + 4)"), "14");
    assert_eq!(one("12 / (6 / 2)"), "4");
    assert_eq!(one("-(-5) - -3"), "8");
    assert_eq!(one("7 % 4"), "3");
    assert_eq!(one("'1,234' + 1"), "1235");
    assert_eq!(one("round(金額 * 数量 * 1.1, 0)"), "0");
    assert_eq!(one("abs(-1.5)"), "1.5");
    assert_eq!(one("upper('ab') || 'c' || 1 || 金額"), "ABc10.10");
    assert_eq!(one("金額 + NULL"), "-");
}

#[test]
fn compares_amounts_by_value() {
    assert_eq!(
        q("SELECT 数量 FROM 売上 WHERE 金額 = 0.1 OR 金額 = 19.990"),
        "1|2"
    );
    assert_eq!(q("SELECT 数量 FROM 売上 WHERE 金額 + 0.1 = 0.3"), "3");
    assert_eq!(
        q("SELECT 数量 FROM 売上 WHERE 金額 BETWEEN 0.1 AND 0.2 ORDER BY 1 DESC"),
        "3|1"
    );
    assert_eq!(
        q("SELECT 数量 FROM 売上 WHERE 金額 IN (0.20, '19.99')"),
        "2|3"
    );
    assert_eq!(q("SELECT 数量 FROM 売上 WHERE 金額 NOT IN (0.20)"), "1|2");
    assert_eq!(q("SELECT 数量 FROM 売上 WHERE 金額 IS NULL"), "4");
    assert_eq!(
        q("SELECT 数量 FROM 売上 WHERE 金額 IS DISTINCT FROM 0.1"),
        "2|3|4"
    );
}

#[test]
fn text_and_numbers() {
    // As text, `001` is not `1`; as a number it is.
    assert_eq!(q("SELECT 数量 FROM 売上 WHERE code = '1'"), "2");
    assert_eq!(q("SELECT 数量 FROM 売上 WHERE 数量 = 2 AND code = 1"), "2");
    says(
        "SELECT 数量 FROM 売上 WHERE code = 1",
        "column `code` is `001`",
    );
    says(
        "SELECT 数量 FROM 売上 WHERE 金額 = 'abc'",
        "'abc' is not a number",
    );
    // As in the cast step, `001` is a code, not a number.
    assert_eq!(q("SELECT TRY_CAST(code AS INTEGER) c FROM 売上"), "-|1|-|-");
    says(
        "SELECT CAST(code AS INTEGER) c FROM 売上",
        "CAST(code AS INTEGER)",
    );
    assert_eq!(one("CAST(金額 AS TEXT) || '円'"), "0.10円");
    assert_eq!(one("CAST(5 AS TEXT)"), "5");
}

#[test]
fn like_is_exact_and_ilike_is_not() {
    assert_eq!(one("'Tokyo' LIKE 'tok%'"), "false");
    assert_eq!(one("'Tokyo' LIKE 'Tok%'"), "true");
    assert_eq!(one("'ÄB' ILIKE 'äb'"), "true");
    assert_eq!(one("'a%b' LIKE 'a!%b' ESCAPE '!'"), "true");
    assert_eq!(one("支店 NOT LIKE '%京'"), "false");
}

#[test]
fn dates() {
    assert_eq!(
        q("SELECT 数量 FROM 売上 WHERE 売上日 >= '2026-11-02' ORDER BY 1"),
        "2|3"
    );
    assert_eq!(q("SELECT 数量 FROM 売上 WHERE 売上日 = '2026/12/1'"), "3");
    assert_eq!(
        q("SELECT 数量 FROM 売上 WHERE 売上日 < '2026-11-01 12:00:00'"),
        "1"
    );
    assert_eq!(
        q("SELECT 数量 FROM 売上 WHERE 売上日 = DATE '2026-11-02'"),
        "2"
    );
    assert_eq!(one("EXTRACT(MONTH FROM 売上日)"), "11");
    assert_eq!(one("add_days(売上日, 30)"), "2026-12-01");
    assert_eq!(q("SELECT MAX(売上日) d FROM 売上"), "2026-12-01");
    says("SELECT 売上日 + 1 FROM 売上", "add_days");
    says(
        "SELECT 数量 FROM 売上 WHERE 売上日 = 5",
        "cannot be compared",
    );
    says("SELECT 数量 FROM 売上 WHERE 売上日 = 'soon'", "soon");
}

#[test]
fn joins() {
    assert_eq!(
        q2(
            "SELECT u.数量, 店舗.地域 FROM 売上 u LEFT JOIN 店舗 ON 店舗.支店 = u.支店 ORDER BY 数量"
        ),
        "1,関東|2,-|3,関東|4,-"
    );
    assert_eq!(
        q2("SELECT 地域, COUNT(数量) n FROM input JOIN 店舗 USING (支店) GROUP BY 地域"),
        "関東,2"
    );
    assert_eq!(
        q2("SELECT 支店 FROM 売上 RIGHT JOIN 店舗 USING (支店) ORDER BY 支店"),
        "名古屋|東京|東京"
    );
    assert_eq!(
        q2("SELECT COUNT(*) n FROM 売上 FULL JOIN 店舗 ON 売上.支店 = 店舗.支店"),
        "5"
    );
    assert_eq!(q2("SELECT COUNT(*) n FROM 売上, 店舗"), "8");
    assert_eq!(
        q2("SELECT * FROM 店舗 JOIN 売上 USING (支店) WHERE 数量 = 1"),
        "東京,関東,0.10,1,2026-11-01,001"
    );
    assert_eq!(
        q2("SELECT 店舗.* FROM 店舗 ORDER BY 1"),
        "名古屋,中部|東京,関東"
    );
    says(
        "SELECT 支店 FROM 売上 JOIN 店舗 ON 売上.支店 = 店舗.支店",
        "売上.支店, 店舗.支店",
    );
    says(
        "SELECT * FROM 売上 JOIN 店舗 ON 売上.支店 = 店舗.支店",
        "two columns called `支店`",
    );
}

#[test]
fn queries_in_queries() {
    assert_eq!(
        q(
            "WITH t AS (SELECT 支店, SUM(金額) s FROM 売上 GROUP BY 支店) SELECT 支店 FROM t WHERE s > 1"
        ),
        "大阪"
    );
    assert_eq!(
        q("SELECT s * 2 AS d FROM (SELECT SUM(金額) AS s FROM 売上) x"),
        "40.58"
    );
    assert_eq!(
        q("SELECT 数量 FROM 売上 WHERE 金額 = (SELECT MAX(金額) FROM 売上)"),
        "2"
    );
    assert_eq!(
        q(
            "SELECT 数量 FROM 売上 a WHERE EXISTS (SELECT 1 FROM 売上 b WHERE b.支店 = a.支店 AND b.数量 > a.数量) ORDER BY 1"
        ),
        "1|2"
    );
    assert_eq!(
        q2("SELECT 数量 FROM 売上 WHERE 支店 IN (SELECT 支店 FROM 店舗) ORDER BY 1"),
        "1|3"
    );
    says(
        "SELECT (SELECT 数量 FROM 売上) AS x FROM 店舗",
        "more than one row",
    );
    assert_eq!(
        q("SELECT 1 AS a UNION ALL SELECT 2.5 UNION ALL SELECT 1 ORDER BY a DESC"),
        "2.5|1|1"
    );
    assert_eq!(
        q("SELECT 支店 FROM 売上 UNION SELECT '京都' ORDER BY 1 LIMIT 2"),
        "京都|大阪"
    );
    assert_eq!(q("SELECT 支店 FROM 売上 EXCEPT SELECT '大阪'"), "東京");
    says("SELECT 支店 FROM 売上 UNION SELECT 1", "CAST");
}

#[test]
fn windows() {
    assert_eq!(
        q(
            "SELECT 数量, SUM(金額) OVER (PARTITION BY 支店 ORDER BY 数量) s, ROW_NUMBER() OVER (ORDER BY 数量 DESC) r FROM 売上 ORDER BY 数量"
        ),
        "1,0.10,4|2,19.99,3|3,0.30,2|4,19.99,1"
    );
    // Rows leaving the frame are subtracted without a trace.
    assert_eq!(
        q(
            "SELECT SUM(金額) OVER (ORDER BY 数量 ROWS BETWEEN 1 PRECEDING AND CURRENT ROW) s FROM 売上 ORDER BY 数量"
        ),
        "0.10|20.09|20.19|0.20"
    );
    assert_eq!(
        q("SELECT LAG(数量, 1, 0) OVER (ORDER BY 数量) p FROM 売上 ORDER BY 数量"),
        "0|1|2|3"
    );
    assert_eq!(
        q("SELECT 支店, RANK() OVER (ORDER BY SUM(数量)) r FROM 売上 GROUP BY 支店 ORDER BY r"),
        "東京,1|大阪,2"
    );
    says("SELECT ROW_NUMBER() FROM 売上", "needs OVER");
    says("SELECT ROW_NUMBER() OVER () FROM 売上", "needs ORDER BY");
    says(
        "SELECT 1 FROM 売上 WHERE ROW_NUMBER() OVER (ORDER BY 数量) = 1",
        "in brackets",
    );
}

#[test]
fn case_and_aggregates_of_expressions() {
    assert_eq!(
        q(
            "SELECT SUM(CASE WHEN 支店 = '東京' THEN 金額 ELSE 0 END) a, SUM(金額) FILTER (WHERE 支店 = '大阪') b FROM 売上"
        ),
        "0.30,19.99"
    );
    assert_eq!(
        q("SELECT CASE 数量 WHEN 1 THEN 'a' ELSE 'b' END c FROM 売上"),
        "a|b|b|b"
    );
    assert_eq!(q("SELECT COUNT(DISTINCT 支店) n FROM 売上"), "2");
    assert_eq!(
        q(
            "SELECT 支店, GROUP_CONCAT(数量, '/' ORDER BY 数量 DESC) l FROM 売上 GROUP BY 1 ORDER BY 1"
        ),
        "大阪,4/2|東京,3/1"
    );
    assert_eq!(q("SELECT GREATEST(数量, 2) g FROM 売上"), "2|2|3|4");
    assert_eq!(q("SELECT AVG(数量) m FROM 売上"), "2.5");
    assert_eq!(
        q("SELECT SUM(金額) s, COUNT(*) n FROM 売上 WHERE 数量 > 9"),
        "-,0"
    );
    says(
        "SELECT CASE WHEN 数量 = 1 THEN 1 ELSE 'x' END c FROM 売上",
        "CASE",
    );
}

#[test]
fn grouping_by_expressions_and_names() {
    let want = "2026-11,2|2026-12,1|-,1";
    for by in ["1", "年月", "format_date(売上日, 'yyyy-MM')"] {
        assert_eq!(
            q(&format!(
                "SELECT format_date(売上日, 'yyyy-MM') AS 年月, COUNT(*) n FROM 売上 GROUP BY {by} ORDER BY 年月 NULLS LAST"
            )),
            want
        );
    }
    says(
        "SELECT 支店, 数量, SUM(金額) s FROM 売上 GROUP BY 支店",
        "`数量`",
    );
    says("SELECT 支店, SUM(金額) s FROM 売上", "GROUP BY");
    says("SELECT 支店 FROM 売上 WHERE SUM(金額) > 1", "HAVING");
    says(
        "SELECT SUM(MAX(金額)) s FROM 売上",
        "inside another aggregate",
    );
}

#[test]
fn types_and_names_of_the_result() {
    let t = run_with(
        "SELECT 支店, 数量 * 2, SUM(金額) OVER () AS s, NULL AS n, 売上日 FROM 売上 LIMIT 0",
        sales(),
        None,
        &[],
    )
    .unwrap();
    let names: Vec<&str> = t.schema.names().collect();
    assert_eq!(names, ["支店", "数量 * 2", "s", "n", "売上日"]);
    let types: Vec<DataType> = t.schema.fields.iter().map(|f| f.ty).collect();
    assert_eq!(types[1], DataType::Integer);
    assert!(matches!(types[2], DataType::Decimal { scale: 2, .. }));
    assert_eq!(types[3], DataType::String);
    assert_eq!(types[4], DataType::Date);
}

#[test]
fn no_rows() {
    let empty = || Input {
        rows: Vec::new(),
        ..sales()
    };
    let r = |sql| text(&run_with(sql, empty(), None, &[]).unwrap());
    assert_eq!(r("SELECT 支店 FROM 売上"), "");
    assert_eq!(r("SELECT COUNT(*) n, SUM(金額) s FROM 売上"), "0,-");
}

#[test]
fn more_than_15_digits_are_kept() {
    let long = |v: &[&str]| {
        let rows: Vec<&[&str]> = v.iter().map(std::slice::from_ref).collect();
        input(
            &[(
                "a",
                DataType::Decimal {
                    precision: 38,
                    scale: 10,
                },
            )],
            &rows,
        )
    };
    let r = |sql: &str, v: &[&str]| text(&run_with(sql, long(v), None, &[]).unwrap());
    let close = [
        "1234567890123.4567",
        "1234567890123.4568",
        "-1234567890123.4567",
        "-1234567890123.4568",
        "0.0000000001",
        "0",
        "-0.0000000001",
    ];
    assert_eq!(
        r("SELECT a FROM 売上 ORDER BY a", &close),
        "-1234567890123.4568000000|-1234567890123.4567000000|-0.0000000001|0.0000000000|\
         0.0000000001|1234567890123.4567000000|1234567890123.4568000000"
    );
    assert_eq!(
        r("SELECT MIN(a) lo, MAX(a) hi, SUM(a) s FROM 売上", &close),
        "-1234567890123.4568000000,1234567890123.4568000000,0.0000000000"
    );
    assert_eq!(
        r(
            "SELECT COUNT(*) n FROM 売上 WHERE a > 1234567890123.4567 AND a <> 0",
            &close
        ),
        "1"
    );
    // 38 digits are kept, compared and calculated with; 39 are an error.
    let wide = [
        "1234567890123456789012345678.0000000002",
        "1234567890123456789012345678.0000000001",
    ];
    assert_eq!(
        r("SELECT a FROM 売上 ORDER BY a", &wide),
        "1234567890123456789012345678.0000000001|1234567890123456789012345678.0000000002"
    );
    assert_eq!(
        r("SELECT a * 2, a - 1, a / 2 FROM 売上 LIMIT 1", &wide),
        "2469135780246913578024691356.0000000004,1234567890123456789012345677.0000000002,\
         617283945061728394506172839.0000000001"
    );
    assert_eq!(
        r("SELECT SUM(a), AVG(a) FROM 売上", &wide),
        "2469135780246913578024691356.0000000003,1234567890123456789012345678.0000000002"
    );
    let e = run_with("SELECT a * a FROM 売上", long(&wide), None, &[]);
    let e = e.err().expect("56 digits");
    assert!(e.contains("38 at most"), "{e}");
    // Beside whole numbers, decimals are numbers too.
    let mixed = ["2.5", "1"];
    assert_eq!(
        r("SELECT a FROM 売上 WHERE a > 2 OR a = 1 ORDER BY a", &mixed),
        "1.0|2.5"
    );
}

#[test]
fn whole_numbers_and_decimals_mix() {
    let r = |sql: &str| {
        let data = input(
            &[
                ("i", DataType::Integer),
                (
                    "d",
                    DataType::Decimal {
                        precision: 10,
                        scale: 1,
                    },
                ),
                ("f", DataType::Float),
            ],
            &[&["1", "1.5", "1.25"], &["3", "2.5", "3.0"]],
        );
        text(&run_with(sql, data, None, &[]).unwrap())
    };
    assert_eq!(r("SELECT i FROM 売上 WHERE i > d"), "3");
    assert_eq!(r("SELECT i FROM 売上 WHERE d > f"), "1");
    assert_eq!(r("SELECT i FROM 売上 WHERE f = i"), "3");
    assert_eq!(r("SELECT i FROM 売上 WHERE d IN (i, 2.5)"), "3");
    assert_eq!(
        r("SELECT CASE WHEN i > 2 THEN i ELSE d END v FROM 売上 ORDER BY v"),
        "1.5|3.0"
    );
    assert_eq!(
        r("SELECT i v FROM 売上 UNION SELECT d FROM 売上 ORDER BY v"),
        "1.0|1.5|2.5|3.0"
    );
    assert_eq!(
        r("SELECT i FROM 売上 WHERE i IN (SELECT d + 0.5 FROM 売上)"),
        "3"
    );
    assert_eq!(r("SELECT greatest(i, d) v FROM 売上 ORDER BY v"), "1.5|3.0");
    assert_eq!(
        r("SELECT lag(i, 1, d) OVER (ORDER BY i) v FROM 売上 ORDER BY v"),
        "1.0|1.5"
    );
    assert_eq!(r("SELECT SUM(i) + SUM(d) s FROM 売上"), "8.0");
}

#[test]
fn whole_numbers_keep_64_bits() {
    let long = |ty, v: &str| input(&[("a", ty)], &[&[v]]);
    // Whole numbers keep all of their 64 bits.
    let t = run_with(
        "SELECT a, a + 1 b, SUM(a) c FROM 売上 GROUP BY a",
        long(DataType::Integer, "9223372036854775806"),
        None,
        &[],
    );
    assert_eq!(
        text(&t.unwrap()),
        "9223372036854775806,9223372036854775807,9223372036854775806"
    );
}

#[test]
fn own_functions() {
    let f = [("税込(額)", "round(額 * 1.1, 2)"), ("倍(x)", "税込(x) * 2")];
    let r = |sql| run_with(sql, sales(), None, &f).map(|t| text(&t));
    assert_eq!(
        r("SELECT 税込(金額) a FROM 売上 WHERE 数量 = 2").unwrap(),
        "21.99"
    );
    assert_eq!(r("SELECT SUM(倍(金額)) a FROM 売上").unwrap(), "44.64");
    assert_eq!(
        r("SELECT 倍(SUM(金額)) a FROM 売上 WHERE 数量 < 3").unwrap(),
        "44.20"
    );
    let e = r("SELECT 税込み(金額) a FROM 売上").unwrap_err();
    assert!(e.contains("did you mean `税込`"), "{e}");
    let e = r("SELECT 税込(金額, 2) a FROM 売上").unwrap_err();
    assert!(e.contains("takes 1 value (額)"), "{e}");
}

#[test]
fn helpful_errors() {
    says("SELECT 支点 FROM 売上", "did you mean `支店`");
    says("SELECT 支店 FROM 売り上げ", "tables: input, 売上, 店舗");
    says("SELECT x.支店 FROM 売上", "no table `x`");
    says("SELECT summ(金額) FROM 売上", "did you mean `sum`");
    says(
        "SELECT 支店 AS a, 数量 AS a FROM 売上",
        "two columns called `a`",
    );
    says("SELECT \"東京\" FROM 売上", "single quotes");
    says("DELETE FROM 売上", "only a SELECT");
    says("SELECT 1; SELECT 2", "one SELECT");
    says("SELECT 支店 FROM 売上 WHERE 数量", "not a condition");
    says(
        "SELECT 支店 FROM 売上 u, 店舗 u",
        "two tables are called `u`",
    );
    says("SELECT load_extension('x')", "unknown function");
    says("SELECT 1 FROM sqlite_master", "no table");
    says("SELECT hop_dec('1')", "unknown function");
    says("SELECT 支店 FROM main.売上", "no schema");
}

#[test]
fn quotes_are_kept_apart() {
    assert_eq!(one("'it''s'"), "it's");
    assert_eq!(one("concat('it''s', ' p1')"), "it's p1");
    assert_eq!(one("'x; DROP TABLE t0'"), "x; DROP TABLE t0");
}

#[test]
fn deep_and_long_queries() {
    let sum = vec!["1"; 1500].join(" + ");
    let e = run_with(&format!("SELECT {sum} AS x"), sales(), None, &[]);
    // Either works or says so; it must not crash.
    if let Err(e) = e {
        assert!(e.contains("too long") || e.contains("nested"), "{e}");
    }
    let and = vec!["数量 > 0"; 450].join(" AND ");
    assert_eq!(
        q(&format!("SELECT COUNT(*) AS x FROM 売上 WHERE {and}")),
        "4"
    );
    let deep = format!("SELECT {}1{} AS x", "(".repeat(5000), ")".repeat(5000));
    assert!(run_with(&deep, sales(), None, &[]).is_err());
    let list: Vec<String> = (0..3000).map(|i| i.to_string()).collect();
    assert_eq!(
        q(&format!(
            "SELECT 数量 FROM 売上 WHERE 数量 IN ({})",
            list.join(",")
        )),
        "1|2|3|4"
    );
}

#[test]
fn stops_when_cancelled_or_dropped() {
    let rows = (0..3000).map(|i| vec![Value::Int(i)]).collect::<Vec<_>>();
    let schema = Schema::new(vec![Field::new("a", DataType::Integer)]);
    let start = |sql: &str| {
        let mut s = SqlStep::new(sql, &[], None).unwrap();
        s.output_schema(&schema).unwrap();
        for (i, values) in rows.iter().enumerate() {
            s.apply(Row {
                row: i as u64,
                values: values.clone(),
            })
            .unwrap();
        }
        s
    };
    let endless = "SELECT COUNT(*) n FROM input a, input b, input c, input d WHERE a.a + b.a = -1";
    let mut s = start(endless);
    let cancel = Arc::new(AtomicBool::new(false));
    s.set_control(Arc::default(), Some(cancel.clone()));
    let mut r = s.finish().unwrap();
    cancel.store(true, Ordering::Relaxed);
    let e = r.next().unwrap().unwrap_err().to_string();
    assert!(e.contains(crate::runner::CANCELLED), "{e}");
    drop(r);
    // Dropped early: returns at once instead of running on.
    let mut s = start("SELECT a.a FROM input a, input b, input c");
    let mut r = s.finish().unwrap();
    assert!(r.next().unwrap().is_ok());
    drop(r);
}

/// A plain `LIMIT` loads only the rows it can reach.
#[test]
fn limit_reads_the_first_rows() {
    for (sql, wanted) in [
        ("SELECT 数量 FROM 売上 LIMIT 2", Some(2)),
        ("SELECT 数量 FROM 売上 LIMIT 1 OFFSET 2", Some(3)),
        ("SELECT 数量 FROM 売上 WHERE 数量 > 1 LIMIT 2", None),
        ("SELECT 数量 FROM 売上 ORDER BY 数量 LIMIT 2", None),
        ("SELECT DISTINCT 支店 FROM 売上 LIMIT 2", None),
        ("SELECT COUNT(*) FROM 売上 LIMIT 2", None),
        ("SELECT 支店 FROM 売上 GROUP BY 支店 LIMIT 2", None),
        ("SELECT (SELECT 1) FROM 売上 LIMIT 2", None),
    ] {
        let mut s = SqlStep::new(sql, &[], None).unwrap();
        s.input_names(&["売上"], None);
        s.output_schema(&sales().schema).unwrap();
        assert_eq!(s.wanted, wanted, "{sql}");
    }
    assert_eq!(q("SELECT 数量 FROM 売上 LIMIT 1 OFFSET 2"), "3");
    assert_eq!(q("SELECT COUNT(*) FROM 売上 LIMIT 2"), "4");
}

#[test]
fn sums_never_overflow_silently() {
    let column = |values: Vec<String>| {
        let ty = DataType::Decimal {
            precision: 38,
            scale: 0,
        };
        Input {
            schema: Schema::new(vec![Field::new("a", ty)]),
            rows: values.iter().map(|v| vec![cell(v, ty)]).collect(),
        }
    };
    let run =
        |values: Vec<String>, sql: &str| run_with(sql, column(values), None, &[]).map(|t| text(&t));
    // 200 of these pass what 128 bits hold in units of 10^-10.
    let large = vec!["99999999999999999900000000".to_string(); 200];
    assert_eq!(
        run(large.clone(), "SELECT SUM(a), AVG(a) FROM 売上").unwrap(),
        "19999999999999999980000000000,99999999999999999900000000"
    );
    // And back down again, over a window.
    assert_eq!(
        run(
            large,
            "SELECT SUM(a) OVER (ROWS BETWEEN 1 PRECEDING AND CURRENT ROW) FROM 売上 LIMIT 3"
        )
        .unwrap(),
        "99999999999999999900000000|199999999999999999800000000|199999999999999999800000000"
    );
    let most = "99999999999999999999999999999999999999".to_string();
    let e = run(vec![most.clone(), most.clone()], "SELECT SUM(a) FROM 売上").unwrap_err();
    assert!(e.contains("38 at most"), "{e}");
    // What passes 38 digits on the way and comes back is still exact.
    assert_eq!(
        run(
            vec![most.clone(), most.clone(), format!("-{most}")],
            "SELECT SUM(a) FROM 売上"
        )
        .unwrap(),
        most
    );
}

#[test]
fn refused_queries_say_why() {
    let cases: &[(&str, &str)] = &[
        ("DELETE FROM 売上", "only a SELECT"),
        ("SELECT code FROM 売上 FETCH FIRST 1 ROWS ONLY", "use LIMIT"),
        (
            "WITH RECURSIVE t AS (SELECT 1 AS a) SELECT a FROM t",
            "WITH RECURSIVE",
        ),
        (
            "WITH t AS (SELECT 1 AS a), t AS (SELECT 2 AS a) SELECT a FROM t",
            "twice",
        ),
        ("SELECT code FROM 売上 LIMIT 'a'", "whole number"),
        (
            "SELECT code FROM 売上 UNION SELECT code, code FROM 売上",
            "columns",
        ),
        (
            "SELECT code FROM 売上 ORDER BY 3",
            "the result has 1 columns",
        ),
        ("SELECT DISTINCT ON (code) code FROM 売上", "DISTINCT ON"),
        ("SELECT code FROM 売上 GROUP BY 2", "GROUP BY"),
        ("SELECT sum(数量) AS s FROM 売上 GROUP BY 1", "aggregate"),
        ("SELECT code FROM 売上 HAVING code = 'x'", "HAVING needs"),
        ("SELECT DISTINCT code FROM 売上 ORDER BY 数量", "DISTINCT"),
        ("SELECT *", "needs a FROM"),
        ("SELECT code FROM nothing", "nothing"),
        ("SELECT codo FROM 売上", "did you mean `code`"),
        ("SELECT a.code FROM 売上 a LEFT JOIN 売上 b", "needs ON"),
        ("SELECT a.code FROM 売上 a JOIN 売上 a ON 1 = 1", "a"),
        (
            "SELECT a.code FROM 売上 a FULL JOIN 売上 b USING (code)",
            "FULL JOIN",
        ),
        (
            "SELECT a.code FROM 売上 a JOIN 売上 b USING (nope)",
            "no such column",
        ),
        (
            "SELECT a.code FROM 売上 a JOIN 売上 b ON count(*) > 0",
            "aggregate",
        ),
        (
            "SELECT code FROM 売上 WHERE INTERVAL '1' DAY IS NULL",
            "add_days",
        ),
        (
            "SELECT CAST(code AS varchar(3)) AS c FROM 売上",
            "length would not be applied",
        ),
        ("SELECT code FROM 売上 WHERE code IN ()", "IN"),
        (
            "SELECT code FROM 売上 WHERE code IN (SELECT code, code FROM 売上)",
            "one column",
        ),
        (
            "SELECT code FROM 売上 WHERE code IN (SELECT 数量 FROM 売上)",
            "convert one of them",
        ),
        (
            "SELECT code FROM 売上 WHERE code LIKE 'a' ESCAPE 'ab'",
            "ESCAPE",
        ),
        (
            "SELECT (SELECT code, code FROM 売上) AS c FROM 売上",
            "must give one",
        ),
        (
            "SELECT nothing_like_it(code) AS c FROM 売上",
            "the function",
        ),
        (
            "SELECT lag(DISTINCT code) OVER (ORDER BY code) AS c FROM 売上",
            "DISTINCT",
        ),
        ("SELECT sum(*) AS c FROM 売上", "write the column"),
        (
            "SELECT sum(row_number() OVER ()) AS c FROM 売上",
            "needs ORDER BY in its OVER",
        ),
        (
            "SELECT sum(row_number() OVER (ORDER BY code)) AS c FROM 売上",
            "window function",
        ),
        ("SELECT sum(数量, 2) AS c FROM 売上", "1 value"),
        ("SELECT sum(数量 ORDER BY code) AS c FROM 売上", "ORDER BY"),
        ("SELECT string_agg(code, code) AS c FROM 売上", "separator"),
        (
            "SELECT string_agg(DISTINCT code, '/') AS c FROM 売上",
            "comma",
        ),
        (
            "SELECT row_number() FILTER (WHERE 数量 > 1) OVER (ORDER BY code) AS c FROM 売上",
            "FILTER",
        ),
        (
            "SELECT sum(数量) OVER w AS c FROM 売上 WINDOW w AS (ORDER BY code)",
            "each OVER",
        ),
        (
            "SELECT sum(数量) OVER (ORDER BY 1) AS c FROM 売上",
            "name the column",
        ),
        (
            "SELECT sum(金額) OVER (ORDER BY 金額 RANGE BETWEEN 1 PRECEDING AND CURRENT ROW) AS c FROM 売上",
            "RANGE with a distance",
        ),
        ("SELECT instr(code) AS c FROM 売上", "2 values"),
        (
            "SELECT t.x FROM (SELECT code FROM 売上) AS t (x, y)",
            "names 2 columns",
        ),
    ];
    let mut wrong = Vec::new();
    for (sql, why) in cases {
        match run_with(sql, sales(), None, &[]) {
            Ok(out) => wrong.push(format!("{sql}\n    ran: {} rows", out.rows.len())),
            Err(e) if !e.contains(why) => wrong.push(format!("{sql}\n    {e}")),
            Err(_) => {}
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn less_common_forms() {
    for (sql, want) in [
        (
            "SELECT code FROM 売上 WHERE 数量 = 1 LIMIT 1 OFFSET 0",
            "001",
        ),
        ("SELECT code FROM 売上 ORDER BY 数量 OFFSET 3", "-"),
        (
            "SELECT code FROM 売上 INTERSECT SELECT code FROM 売上 WHERE 数量 = 3",
            "x",
        ),
        (
            "SELECT +数量 AS n, -(数量 + 1) AS m FROM 売上 WHERE 数量 = 1",
            "1,-2",
        ),
        (
            "SELECT ceil(金額) AS c, floor(金額) AS f FROM 売上 WHERE 数量 = 2",
            "20,19",
        ),
        (
            "SELECT substring(code FROM 2 FOR 1) AS s FROM 売上 WHERE 数量 = 1",
            "0",
        ),
        (
            "SELECT trim(LEADING FROM code) AS s FROM 売上 WHERE 数量 = 1",
            "001",
        ),
        (
            "SELECT trim(TRAILING FROM code) AS s FROM 売上 WHERE 数量 = 1",
            "001",
        ),
        (
            "SELECT position('0' IN code) AS p, strpos(code, '1') AS q FROM 売上 WHERE 数量 = 1",
            "1,3",
        ),
        (
            "SELECT greatest(数量, 2) AS g, least(数量, 2) AS l FROM 売上 WHERE 数量 = 3",
            "3,2",
        ),
        (
            "SELECT count(*) AS n FROM 売上 WHERE (数量 > 1) IS NOT FALSE",
            "3",
        ),
        (
            "SELECT count(*) AS n FROM 売上 WHERE (数量 > 1) IS NOT TRUE",
            "1",
        ),
        (
            "SELECT count(*) AS n FROM 売上 WHERE code IS NOT DISTINCT FROM 'x'",
            "1",
        ),
        (
            "SELECT ntile(2) OVER (ORDER BY 数量) AS t FROM 売上",
            "1|1|2|2",
        ),
        (
            "SELECT nth_value(code, 1) OVER (ORDER BY 数量 ROWS BETWEEN UNBOUNDED PRECEDING AND UNBOUNDED FOLLOWING) AS c FROM 売上",
            "001|001|001|001",
        ),
    ] {
        assert_eq!(q(sql), want, "{sql}");
    }
}

#[test]
fn more_refusals_and_forms() {
    let mut wrong = Vec::new();
    for (sql, why) in [
        ("SELECT nope AS n FROM 売上 GROUP BY ALL", ""),
        (
            "SELECT code FROM 売上 EXCEPT ALL SELECT code FROM 売上",
            "not supported",
        ),
        (
            "SELECT code, count(*) AS n FROM 売上 GROUP BY ROLLUP(code)",
            "ROLLUP",
        ),
        (
            "SELECT code FROM 売上 a GLOBAL JOIN 売上 b ON a.code = b.code",
            "GLOBAL",
        ),
        ("SELECT code FROM 売上 NATURAL JOIN 売上 b", "write ON"),
        ("SELECT code FROM generate_series(1, 2)", ""),
        ("SELECT db.売上.code FROM 売上", "table.column"),
        ("SELECT ~数量 AS n FROM 売上", "not supported"),
        ("SELECT CEIL(金額 TO DAY) AS c FROM 売上", "not supported"),
        (
            "SELECT code FROM 売上 WHERE code SIMILAR TO 'a'",
            "not supported",
        ),
        ("SELECT code FROM 売上 WHERE code IN UNNEST(code)", "IN"),
        ("SELECT code FROM 売上 WHERE 数量 & 1 = 1", "operator"),
        (
            "SELECT first_value(code) IGNORE NULLS OVER (ORDER BY code) AS c FROM 売上",
            "NULLS",
        ),
        ("SELECT sum((SELECT 1), 2) AS c FROM 売上", "value"),
        ("SELECT count(x => 1) AS c FROM 売上", "not supported"),
        ("SELECT count(ALL 売上.*) AS c FROM 売上", ""),
        ("SELECT round(金額, 1) OVER () AS c FROM 売上", "aggregate"),
        ("SELECT instr(code, code, 1, 1, 1) AS c FROM 売上", "values"),
        (
            "SELECT string_agg(code, ',' ORDER BY code) OVER (ORDER BY code) AS c FROM 売上",
            "",
        ),
        ("SELECT sum(数量) OVER (w) AS c FROM 売上", "window"),
        ("SELECT 1.5e3 AS n, TRUE AS t, 'a\0b' AS z FROM 売上", "NUL"),
        ("SELECT ?1 AS p FROM 売上", "parameter"),
        ("SELECT X'01' AS p FROM 売上", "not supported"),
    ] {
        match run_with(sql, sales(), None, &[]) {
            Ok(_) if why.is_empty() => {}
            Ok(out) => wrong.push(format!("{sql}\n    ran: {} rows", out.rows.len())),
            Err(e) if !e.contains(why) => wrong.push(format!("{sql}\n    {e}")),
            Err(_) => {}
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn casts_windows_and_comparisons_across_types() {
    for (select, want) in [
        ("CAST(数量 AS REAL)", "1|2|3|4"),
        ("CAST(NULL AS TEXT)", "-|-|-|-"),
        ("TRIM(BOTH FROM code)", "001|1|x|-"),
        ("string_agg(DISTINCT code)", "001,1,x"),
        ("cume_dist() OVER (ORDER BY 数量)", "0.25|0.5|0.75|1"),
        (
            "sum(数量) OVER (ORDER BY 数量 ROWS BETWEEN CURRENT ROW AND 1 FOLLOWING)",
            "3|5|7|4",
        ),
        ("sum(数量) OVER (ORDER BY 数量 ROWS 1 PRECEDING)", "1|3|5|7"),
        ("code IS NOT NULL", "true|true|true|false"),
        ("数量 = TRUE", "true|false|false|false"),
        ("FALSE = 数量", "false|false|false|false"),
        (
            "CAST('2026-01-01' AS DATE) <= CAST('2026-01-02' AS TIMESTAMP)",
            "true|true|true|true",
        ),
        ("CAST(金額 AS FLOAT) || ''", "0.1|19.99|0.2|-"),
        ("(数量 = 1) || ''", "true|false|false|false"),
    ] {
        assert_eq!(q(&format!("SELECT {select} x FROM 売上")), want, "{select}");
    }
    for (select, why) in [
        ("CAST(数量 AS BOOLEAN)", "not a valid boolean"),
        ("CAST(code AS smallint)", "not a valid integer"),
        ("CAST(金額 AS varchar(20))", "length would not be applied"),
        ("sum(数量) OVER w", "named window"),
        ("sum(sum(数量) OVER ()) OVER ()", "of a window function"),
        ("code IS TRUE", "not a condition"),
        ("abs(1, 2)", "takes 1 arguments"),
        ("coalesce()", "2 or more"),
        ("nothing(1)", "unknown function"),
        ("abs(*)", "not an aggregate"),
    ] {
        says(&format!("SELECT {select} x FROM 売上"), why);
    }
    for (sql, why) in [
        ("SELECT code FROM 売上 GROUP BY 9", "has 1 columns"),
        ("SELECT * FROM 売上 NATURAL JOIN 店", "did you mean `店舗`"),
        ("SELECT * FROM 売上 SEMI JOIN 店 ON TRUE", "not supported"),
        (
            "SELECT * FROM (売上 CROSS JOIN 売上)",
            "two tables are called",
        ),
        ("VALUES (code)", "write SELECT"),
        (
            "SELECT code FROM 売上 FOR UPDATE",
            "what follows the SELECT",
        ),
    ] {
        says(sql, why);
    }
}
