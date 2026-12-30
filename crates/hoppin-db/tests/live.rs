//! The same load scenarios on every backend.
//!
//! SQLite (in memory) always runs, so the main CI job catches regressions
//! without a server. PostgreSQL / MySQL / MariaDB run when their URL is set
//! (the Databases workflow starts them as service containers):
//!
//! ```text
//! HOPPIN_TEST_POSTGRES_URL=postgres://postgres:hoppin@localhost:5432/hoppin
//! HOPPIN_TEST_MYSQL_URL=mysql://root:hoppin@localhost:3306/hoppin
//! HOPPIN_TEST_MARIADB_URL=mariadb://root:hoppin@localhost:3307/hoppin
//! HOPPIN_TEST_ORACLE_URL=oracle://hoppin:hoppin@localhost:1521/FREEPDB1
//! HOPPIN_TEST_SQLSERVER_URL=sqlserver://sa:Hoppin_pw1@localhost:1433/hoppin?trust_server_certificate=true
//! ```

use hoppin_core::data::{
    DataError, DataType, Field, Item, Location, RecordSink, RecordSource, Rejected, Row, Schema,
    Value,
};
use hoppin_core::date::Date;
use hoppin_core::sql::{
    Dialect, LoadMeta, MergeMode, PeriodColumn, RunErrorKind, RunOptions, Target, plan_append,
    plan_append_direct, plan_merge, plan_replace, run_plan,
};
use hoppin_core::{MonthSet, Period};
use hoppin_db::{Db, Level};

/// The tests share tables, so they run one at a time.
static LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn urls() -> Vec<(&'static str, String)> {
    let mut all = vec![("sqlite", "sqlite::memory:".to_string())];
    all.extend(
        [
            ("postgres", "HOPPIN_TEST_POSTGRES_URL"),
            ("mysql", "HOPPIN_TEST_MYSQL_URL"),
            ("mariadb", "HOPPIN_TEST_MARIADB_URL"),
            ("sqlserver", "HOPPIN_TEST_SQLSERVER_URL"),
            ("oracle", "HOPPIN_TEST_ORACLE_URL"),
        ]
        .into_iter()
        .filter_map(|(name, var)| match std::env::var(var) {
            Ok(url) if !url.is_empty() => Some((name, url)),
            _ => {
                eprintln!("skipping {name}: {var} is not set");
                None
            }
        }),
    );
    all
}

struct Rows {
    schema: Schema,
    items: std::vec::IntoIter<Item>,
}

impl RecordSource for Rows {
    fn schema(&self) -> &Schema {
        &self.schema
    }
    fn next_item(&mut self) -> Result<Option<Item>, DataError> {
        Ok(self.items.next())
    }
    fn name(&self) -> String {
        "売上明細表_202611.csv".into()
    }
}

/// A source row: (対象月, 売上日, 店舗, 金額).
type SourceRow<'a> = (&'a str, (u16, u8, u8), &'a str, &'a str);

fn source(rows: &[SourceRow]) -> Rows {
    let items = rows
        .iter()
        .enumerate()
        .map(|(i, (ym, (y, m, d), shop, amount))| {
            Item::Row(Row {
                row: i as u64 + 2,
                values: vec![
                    Value::Text(ym.to_string()),
                    Value::Date(Date::new(*y, *m, *d).unwrap()),
                    Value::Text(shop.to_string()),
                    Value::decimal(amount).unwrap(),
                ],
            })
        })
        .collect::<Vec<_>>();
    Rows {
        schema: Schema::new(vec![
            Field::new("対象月", DataType::String),
            Field::new("売上日", DataType::Date),
            Field::new("店舗", DataType::String),
            Field::new(
                "金額",
                DataType::Decimal {
                    precision: 14,
                    scale: 2,
                },
            ),
        ]),
        items: items.into_iter(),
    }
}

#[derive(Default)]
struct Collect {
    schema: Schema,
    rows: Vec<Vec<Value>>,
}

impl RecordSink for Collect {
    fn begin(&mut self, schema: &Schema) -> Result<(), DataError> {
        self.schema = schema.clone();
        Ok(())
    }
    fn write(&mut self, row: &Row) -> Result<Option<String>, DataError> {
        self.rows.push(row.values.clone());
        Ok(None)
    }
    fn finish(&mut self) -> Result<(), DataError> {
        Ok(())
    }
}

const TABLE: &str = "売上明細";
const HISTORY: &str = "hoppin_load_history";

fn create_table(d: Dialect, table: &str, extra: &str) -> String {
    let t = d.quote_name(table);
    let tail = if d.is_mysql_family() {
        " ENGINE=InnoDB DEFAULT CHARSET=utf8mb4"
    } else {
        ""
    };
    // SQL Server: NVARCHAR holds CJK text whatever the collation.
    // Oracle: VARCHAR2(n CHAR) counts characters, not bytes.
    let (text, unit) = match d {
        Dialect::SqlServer => ("NVARCHAR", ""),
        Dialect::Oracle => ("VARCHAR2", " CHAR"),
        _ => ("VARCHAR", ""),
    };
    format!(
        "CREATE TABLE {t} (\
           {} {text}(6{unit}) NOT NULL, {} DATE NOT NULL, {} {text}(20{unit}) NOT NULL, \
           {} DECIMAL(14,2) NOT NULL{extra}){tail}",
        d.quote_ident("対象月"),
        d.quote_ident("売上日"),
        d.quote_ident("店舗"),
        d.quote_ident("金額"),
    )
}

async fn reset(db: &mut Db, extra: &str) {
    let d = db.dialect();
    for t in [TABLE, HISTORY] {
        db.execute(&format!("DROP TABLE IF EXISTS {}", d.quote_name(t)))
            .await
            .unwrap();
    }
    db.execute(&create_table(d, TABLE, extra)).await.unwrap();
    let t = d.quote_name(TABLE);
    let q = |x: &str| d.quote_str(x);
    db.execute(&format!(
        "INSERT INTO {t} VALUES \
         ('202610', '2026-10-31', {}, 100.00), \
         ('202611', '2026-11-01', {}, 999.99), \
         ('202611', '2026-11-02', {}, 1.00)",
        q("本店"),
        q("支店A"),
        q("支店B")
    ))
    .await
    .unwrap();
}

fn target() -> Target {
    Target {
        table: TABLE.into(),
        columns: vec![
            "対象月".into(),
            "売上日".into(),
            "店舗".into(),
            "金額".into(),
        ],
        history_table: HISTORY.into(),
        sum_columns: vec!["金額".into()],
        max_change: None,
    }
}

fn meta(id: &str) -> LoadMeta {
    LoadMeta {
        load_id: id.into(),
        source_files: vec![r"C:\data\売上明細表_202611.csv".into()],
        ..LoadMeta::default()
    }
}

fn november() -> MonthSet {
    Period::month(2026, 11).unwrap().into()
}

async fn table_rows(db: &mut Db) -> Vec<Vec<Option<String>>> {
    let d = db.dialect();
    db.query_text(&format!(
        "SELECT {}, {}, {}, {} FROM {} ORDER BY 2, 3",
        d.quote_ident("対象月"),
        d.quote_ident("売上日"),
        d.quote_ident("店舗"),
        amount_text(d, &d.quote_ident("金額")),
        d.quote_name(TABLE)
    ))
    .await
    .unwrap()
}

/// An amount as text with two decimals (SQLite keeps DECIMAL as REAL).
fn amount_text(d: Dialect, col: &str) -> String {
    if d == Dialect::Sqlite {
        format!("printf('%.2f', {col})")
    } else if d == Dialect::Oracle {
        // Oracle's TO_CHAR drops trailing zeros and the leading 0.
        format!("TO_CHAR({col}, 'FM99999999999999999990.00')")
    } else {
        d.year_month_of_text(col)
    }
}

async fn history(db: &mut Db) -> Vec<Vec<Option<String>>> {
    db.query_text(&format!(
        "SELECT load_id, periods, status, {}, source_files, error \
         FROM {} ORDER BY loaded_at",
        db.dialect().year_month_of_text("row_count"),
        db.dialect().quote_name(HISTORY)
    ))
    .await
    .unwrap()
}

fn s(v: &Option<String>) -> &str {
    v.as_deref().unwrap_or("NULL")
}

#[tokio::test]
async fn period_replace_with_cjk_text() {
    let _guard = LOCK.lock().await;
    for (name, url) in urls() {
        let mut db = Db::connect(&url).await.unwrap();
        assert_eq!(
            db.dialect().to_string().to_lowercase().replace(' ', ""),
            name.replace("postgres", "postgresql")
        );
        reset(&mut db, "").await;
        let plan = plan_replace(
            db.dialect(),
            &target(),
            &PeriodColumn::YearMonthText("対象月".into()),
            &november(),
            &meta("run-1"),
        )
        .unwrap();
        // 𠮷 (4 bytes in UTF-8), Korean and Traditional Chinese.
        let mut src = source(&[
            ("202611", (2026, 11, 3), "𠮷野家 新宿店", "12345678.90"),
            ("202611", (2026, 11, 4), "서울 지점", "0.01"),
            ("202611", (2026, 11, 30), "臺北門市", "-5.00"),
        ]);
        let opts = RunOptions {
            batch_rows: 2,
            ..RunOptions::default()
        };
        let report = run_plan(&mut db, &plan, &mut src, opts).await.unwrap();
        assert_eq!(report.rows, 3, "{name}");

        let rows = table_rows(&mut db).await;
        let got: Vec<(&str, &str, &str)> = rows
            .iter()
            .map(|r| (s(&r[0]), s(&r[2]), s(&r[3])))
            .collect();
        assert_eq!(
            got,
            [
                ("202610", "本店", "100.00"),
                ("202611", "𠮷野家 新宿店", "12345678.90"),
                ("202611", "서울 지점", "0.01"),
                ("202611", "臺北門市", "-5.00"),
            ],
            "{name}"
        );
        let h = history(&mut db).await;
        assert_eq!(h.len(), 1, "{name}");
        assert_eq!(
            (s(&h[0][0]), s(&h[0][1]), s(&h[0][2]), s(&h[0][3])),
            ("run-1", "202611", "success", "3")
        );
        // Windows paths survive each database's literal rules.
        assert_eq!(s(&h[0][4]), r"C:\data\売上明細表_202611.csv", "{name}");

        // Running the same load again gives the same table (no doubles).
        let plan = plan_replace(
            db.dialect(),
            &target(),
            &PeriodColumn::Date("売上日".into()),
            &november(),
            &meta("run-2"),
        )
        .unwrap();
        let mut src = source(&[
            ("202611", (2026, 11, 3), "𠮷野家 新宿店", "12345678.90"),
            ("202611", (2026, 11, 4), "서울 지점", "0.01"),
            ("202611", (2026, 11, 30), "臺北門市", "-5.00"),
        ]);
        run_plan(&mut db, &plan, &mut src, RunOptions::default())
            .await
            .unwrap();
        assert_eq!(table_rows(&mut db).await, rows, "{name}");
    }
}

#[tokio::test]
async fn failed_checks_leave_the_target_unchanged() {
    let _guard = LOCK.lock().await;
    for (name, url) in urls() {
        let mut db = Db::connect(&url).await.unwrap();
        reset(&mut db, "").await;
        let before = table_rows(&mut db).await;
        let plan = plan_replace(
            db.dialect(),
            &target(),
            &PeriodColumn::YearMonthText("対象月".into()),
            &november(),
            &meta("run-bad"),
        )
        .unwrap();
        // A December row in the November file.
        let mut src = source(&[
            ("202611", (2026, 11, 3), "本店", "1"),
            ("202612", (2026, 12, 1), "本店", "2"),
        ]);
        let e = run_plan(&mut db, &plan, &mut src, RunOptions::default())
            .await
            .unwrap_err();
        assert!(
            matches!(e.kind, RunErrorKind::Check { value: 1, .. }),
            "{name}: {e}"
        );
        assert!(!e.rolled_back);
        assert_eq!(table_rows(&mut db).await, before, "{name}");
        let h = history(&mut db).await;
        assert_eq!(s(&h[0][2]), "failed", "{name}");
        assert!(s(&h[0][5]).contains("outside the months"), "{name}");
    }
}

#[tokio::test]
async fn error_inside_the_transaction_rolls_back_the_delete() {
    let _guard = LOCK.lock().await;
    for (name, url) in urls() {
        let mut db = Db::connect(&url).await.unwrap();
        let d = db.dialect();
        // A unique key across months: the new November row collides with
        // October, after November has already been deleted.
        reset(&mut db, &format!(", UNIQUE ({})", d.quote_ident("店舗"))).await;
        let before = table_rows(&mut db).await;
        let plan = plan_replace(
            d,
            &target(),
            &PeriodColumn::YearMonthText("対象月".into()),
            &november(),
            &meta("run-dup"),
        )
        .unwrap();
        let mut src = source(&[("202611", (2026, 11, 3), "本店", "1")]);
        let e = run_plan(&mut db, &plan, &mut src, RunOptions::default())
            .await
            .unwrap_err();
        assert!(matches!(e.kind, RunErrorKind::Sql(_)), "{name}: {e}");
        assert!(e.rolled_back, "{name}: {e}");
        assert_eq!(table_rows(&mut db).await, before, "{name}");
    }
}

#[tokio::test]
async fn direct_append_and_rollback() {
    let _guard = LOCK.lock().await;
    let mut tgt = target();
    tgt.sum_columns.clear();
    for (name, url) in urls() {
        let mut db = Db::connect(&url).await.unwrap();
        let d = db.dialect();
        reset(&mut db, &format!(", UNIQUE ({})", d.quote_ident("店舗"))).await;
        let before = table_rows(&mut db).await;
        // Characters COPY and literal inserts must escape.
        let shop = "タブ\t改行\n\\'q'\"d\"𠮷";
        let plan = plan_append_direct(db.dialect(), &tgt, &meta("run-d"), false).unwrap();
        let mut src = source(&[
            ("202612", (2026, 12, 1), shop, "1.50"),
            ("202612", (2026, 12, 2), "支店", "-0.01"),
        ]);
        let r = run_plan(&mut db, &plan, &mut src, RunOptions::default())
            .await
            .unwrap();
        assert_eq!(r.rows, 2, "{name}");
        let rows = table_rows(&mut db).await;
        assert_eq!(rows.len(), before.len() + 2, "{name}");
        assert!(rows.iter().any(|r| s(&r[2]) == shop), "{name}: {rows:?}");
        let h = history(&mut db).await;
        let last = h.last().unwrap();
        assert_eq!((s(&last[0]), s(&last[2])), ("run-d", "success"), "{name}");

        // The second row breaks the unique key after the old rows were
        // deleted and the first row inserted: everything rolls back.
        let before = table_rows(&mut db).await;
        let plan = plan_append_direct(db.dialect(), &tgt, &meta("run-e"), true).unwrap();
        let mut src = source(&[
            ("202612", (2026, 12, 3), "本店", "5"),
            ("202612", (2026, 12, 4), "本店", "6"),
        ]);
        let e = run_plan(&mut db, &plan, &mut src, RunOptions::default())
            .await
            .unwrap_err();
        assert!(e.rolled_back, "{name}: {e}");
        assert_eq!(table_rows(&mut db).await, before, "{name}");
    }
}

#[tokio::test]
async fn upsert_update_delete() {
    let _guard = LOCK.lock().await;
    let keys = vec!["店舗".to_string()];
    for (name, url) in urls() {
        let mut db = Db::connect(&url).await.unwrap();
        let d = db.dialect();
        reset(&mut db, "").await;
        let run = |mode, update: Vec<String>, rows: Vec<SourceRow>, id: &'static str| {
            let plan = plan_merge(d, &target(), &meta(id), mode, &keys, &update).unwrap();
            (plan, source(&rows))
        };
        let shop = |rows: &[Vec<Option<String>>]| -> Vec<String> {
            rows.iter()
                .map(|r| format!("{} {} {} {}", s(&r[0]), s(&r[1]), s(&r[2]), s(&r[3])))
                .collect()
        };

        // Upsert: 支店A is updated, 新店 is added.
        let (plan, mut src) = run(
            MergeMode::Upsert,
            vec![],
            vec![
                ("202611", (2026, 11, 5), "支店A", "5"),
                ("202612", (2026, 12, 1), "新店", "7"),
            ],
            "run-u",
        );
        run_plan(&mut db, &plan, &mut src, RunOptions::default())
            .await
            .unwrap();
        assert_eq!(
            shop(&table_rows(&mut db).await),
            [
                "202610 2026-10-31 本店 100.00",
                "202611 2026-11-02 支店B 1.00",
                "202611 2026-11-05 支店A 5.00",
                "202612 2026-12-01 新店 7.00",
            ],
            "{name}"
        );
        let h = history(&mut db).await;
        let row = h.iter().find(|r| s(&r[0]) == "run-u").unwrap();
        assert_eq!((s(&row[1]), s(&row[2])), ("(upsert)", "success"), "{name}");

        // Update of one column only.
        let (plan, mut src) = run(
            MergeMode::Update,
            vec!["金額".into()],
            vec![("209901", (2099, 1, 1), "本店", "123.45")],
            "run-p",
        );
        run_plan(&mut db, &plan, &mut src, RunOptions::default())
            .await
            .unwrap();
        assert!(
            shop(&table_rows(&mut db).await).contains(&"202610 2026-10-31 本店 123.45".to_string()),
            "{name}"
        );

        // Update with a key the table does not have, or a key twice: nothing changes.
        let before = table_rows(&mut db).await;
        for (rows, want) in [
            (
                vec![("202611", (2026, 11, 1), "不明", "1")],
                "no matching key",
            ),
            (
                vec![
                    ("202611", (2026, 11, 1), "本店", "1"),
                    ("202611", (2026, 11, 2), "本店", "2"),
                ],
                "more than once",
            ),
        ] {
            let (plan, mut src) = run(MergeMode::Update, vec![], rows, "run-x");
            let e = run_plan(&mut db, &plan, &mut src, RunOptions::default())
                .await
                .unwrap_err();
            assert!(e.to_string().contains(want), "{name}: {e}");
            assert_eq!(table_rows(&mut db).await, before, "{name}");
        }

        // Delete by key.
        let (plan, mut src) = run(
            MergeMode::Delete,
            vec![],
            vec![("000000", (2000, 1, 1), "支店B", "0")],
            "run-del",
        );
        run_plan(&mut db, &plan, &mut src, RunOptions::default())
            .await
            .unwrap();
        let rows = shop(&table_rows(&mut db).await);
        assert_eq!(rows.len(), 3, "{name}: {rows:?}");
        assert!(!rows.iter().any(|r| r.contains("支店B")), "{name}");
    }
}

#[tokio::test]
async fn create_table_like_another() {
    let _guard = LOCK.lock().await;
    for (name, url) in urls() {
        let mut db = Db::connect(&url).await.unwrap();
        let d = db.dialect();
        reset(&mut db, "").await;
        let defs = db.column_defs(TABLE).await.unwrap();
        let names: Vec<&str> = defs.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["対象月", "売上日", "店舗", "金額"], "{name}");
        assert_eq!(defs[2].length, Some(20), "{name}: {defs:?}");
        assert!(!defs[0].nullable, "{name}");
        let copy = "hoppin_test_copy";
        db.execute(&format!("DROP TABLE IF EXISTS {}", d.quote_name(copy)))
            .await
            .unwrap();
        let sql = hoppin_db::create_table(d, copy, &defs, &["店舗".to_string()]);
        db.execute(&sql).await.unwrap();
        let again = db.column_defs(copy).await.unwrap();
        for (a, b) in defs.iter().zip(&again) {
            assert_eq!(
                (&a.name, a.ty, a.length),
                (&b.name, b.ty, b.length),
                "{name}: {sql}"
            );
        }
        db.execute(&format!("DROP TABLE {}", d.quote_name(copy)))
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn append_and_read_back() {
    let _guard = LOCK.lock().await;
    for (name, url) in urls() {
        let mut db = Db::connect(&url).await.unwrap();
        reset(&mut db, "").await;
        let plan = plan_append(db.dialect(), &target(), &meta("run-a")).unwrap();
        let mut src = source(&[("202612", (2026, 12, 24), "한국 매장 🎄", "9999999.99")]);
        run_plan(&mut db, &plan, &mut src, RunOptions::default())
            .await
            .unwrap();

        let mut sink = Collect::default();
        let sql = format!(
            "{} WHERE {} = '202612'",
            db.select_all(TABLE),
            db.dialect().quote_ident("対象月")
        );
        let r = db.copy_query(&sql, &mut sink).await.unwrap();
        assert_eq!(r.rows, 1, "{name}");
        assert_eq!(
            sink.schema.names().collect::<Vec<_>>(),
            ["対象月", "売上日", "店舗", "金額"]
        );
        assert_eq!(
            sink.rows[0],
            vec![
                Value::Text("202612".into()),
                Value::Date(Date::new(2026, 12, 24).unwrap()),
                Value::Text("한국 매장 🎄".into()),
                Value::Decimal("9999999.99".into()),
            ],
            "{name}"
        );
        assert_eq!(s(&history(&mut db).await[0][1]), "(append)");
    }
}

#[tokio::test]
async fn check_reports_cjk_settings() {
    let _guard = LOCK.lock().await;
    for (name, url) in urls() {
        let mut db = Db::connect(&url).await.unwrap();
        reset(&mut db, "").await;
        let f = db.check(Some(TABLE)).await.unwrap();
        let text = f
            .iter()
            .map(|x| x.to_string())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(f.iter().all(|x| x.level < Level::Warn), "{name}:\n{text}");
        let missing = db.check(Some("存在しない表")).await.unwrap();
        assert!(missing.iter().any(|x| x.level == Level::Error), "{name}");

        if db.dialect().is_mysql_family() {
            let d = db.dialect();
            let t = d.quote_name("旧表");
            db.execute(&format!("DROP TABLE IF EXISTS {t}"))
                .await
                .unwrap();
            db.execute(&format!(
                "CREATE TABLE {t} (name VARCHAR(10)) ENGINE=MyISAM DEFAULT CHARSET=utf8mb3"
            ))
            .await
            .unwrap();
            let f = db.check(Some("旧表")).await.unwrap();
            let text = f
                .iter()
                .map(|x| x.to_string())
                .collect::<Vec<_>>()
                .join("\n");
            assert!(text.contains("engine MyISAM"), "{name}:\n{text}");
            assert!(text.contains("name (utf8mb3)"), "{name}:\n{text}");
            // Strict mode: 𠮷 in a utf8mb3 column is an error, not '?'.
            let e = db
                .execute(&format!("INSERT INTO {t} VALUES ('𠮷野家')"))
                .await
                .unwrap_err();
            assert!(e.0.contains("Incorrect string value"), "{name}: {e}");
            // Period replace refuses a table without transactions.
            let tgt = Target {
                table: "旧表".into(),
                columns: vec!["name".into()],
                history_table: HISTORY.into(),
                sum_columns: vec![],
                max_change: None,
            };
            let plan = plan_append(d, &tgt, &meta("run-m")).unwrap();
            let mut src = Rows {
                schema: Schema::new(vec![Field::new("name", DataType::String)]),
                items: vec![Item::Row(Row {
                    row: 2,
                    values: vec![Value::Text("x".into())],
                })]
                .into_iter(),
            };
            let e = run_plan(&mut db, &plan, &mut src, RunOptions::default())
                .await
                .unwrap_err();
            assert!(e.to_string().contains("not InnoDB"), "{name}: {e}");
            db.execute(&format!("DROP TABLE {t}")).await.unwrap();
        }
    }
}

#[tokio::test]
async fn rejected_rows_and_bad_values_stop_before_loading() {
    let _guard = LOCK.lock().await;
    for (name, url) in urls() {
        let mut db = Db::connect(&url).await.unwrap();
        reset(&mut db, "").await;
        let before = table_rows(&mut db).await;
        let plan = plan_append(db.dialect(), &target(), &meta("run-r")).unwrap();
        // 21 characters do not fit VARCHAR(20): an error, never a silent cut.
        // (SQLite does not enforce VARCHAR lengths.)
        if db.dialect() != Dialect::Sqlite {
            let mut src = source(&[("202612", (2026, 12, 1), &"あ".repeat(21), "1")]);
            let e = run_plan(&mut db, &plan, &mut src, RunOptions::default())
                .await
                .unwrap_err();
            assert!(!e.rolled_back, "{name}");
            assert_eq!(table_rows(&mut db).await, before, "{name}");
        }

        let mut src = source(&[("202612", (2026, 12, 1), "本店", "1")]);
        let mut items: Vec<Item> = src.items.by_ref().collect();
        items.push(Item::Rejected(Rejected {
            location: Location::file("売上.csv").with_row(3),
            reason: "金額 is not a number".into(),
            raw: vec![],
        }));
        src.items = items.into_iter();
        let e = run_plan(&mut db, &plan, &mut src, RunOptions::default())
            .await
            .unwrap_err();
        assert!(
            e.to_string().contains("金額 is not a number"),
            "{name}: {e}"
        );
        assert_eq!(table_rows(&mut db).await, before, "{name}");
    }
}

#[tokio::test]
async fn postgres_numeric_and_types_are_exact() {
    let _guard = LOCK.lock().await;
    for (name, url) in urls() {
        if name != "postgres" {
            continue;
        }
        let mut db = Db::connect(&url).await.unwrap();
        let mut sink = Collect::default();
        db.copy_query(
            "SELECT 123456789012345678901234567890.123456789::numeric AS n, \
             true AS b, '2026-11-04 09:30:00.5'::timestamp AS ts, \
             NULL::text AS z, '令和'::text AS era, 'infinity'::date AS inf",
            &mut sink,
        )
        .await
        .unwrap();
        let r = &sink.rows[0];
        assert_eq!(
            r[0],
            Value::Decimal("123456789012345678901234567890.123456789".into())
        );
        assert_eq!(r[1], Value::Bool(true));
        assert!(matches!(r[2], Value::Timestamp(t) if t.nanos == 500_000_000));
        assert_eq!(r[3], Value::Null);
        assert_eq!(r[4], Value::Text("令和".into()));
        assert_eq!(r[5], Value::Text("infinity".into()));
    }
}

#[tokio::test]
async fn month_without_source_rows_aborts() {
    let _guard = LOCK.lock().await;
    for (name, url) in urls() {
        let mut db = Db::connect(&url).await.unwrap();
        reset(&mut db, "").await;
        let before = table_rows(&mut db).await;
        let plan = plan_replace(
            db.dialect(),
            &target(),
            &PeriodColumn::YearMonthText("対象月".into()),
            &november(),
            &meta("run-empty"),
        )
        .unwrap();
        let e = run_plan(&mut db, &plan, &mut source(&[]), RunOptions::default())
            .await
            .unwrap_err();
        assert!(
            matches!(&e.kind, RunErrorKind::Check { reason, .. } if reason.contains("no rows")),
            "{name}: {e}"
        );
        assert!(!e.rolled_back);
        assert_eq!(table_rows(&mut db).await, before, "{name}");
    }
}

/// A trigger doubles amounts on insert, so the target's total no longer
/// matches the source: the reconciliation fails after DELETE and INSERT,
/// and the rollback restores the old November rows.
#[tokio::test]
async fn total_mismatch_rolls_back() {
    let _guard = LOCK.lock().await;
    for (name, url) in urls() {
        let mut db = Db::connect(&url).await.unwrap();
        let d = db.dialect();
        reset(&mut db, "").await;
        let t = d.quote_name(TABLE);
        let amount = d.quote_ident("金額");
        let trigger = match d {
            Dialect::Postgres => format!(
                "CREATE OR REPLACE FUNCTION hoppin_double() RETURNS trigger AS $$ \
                 BEGIN NEW.{amount} := NEW.{amount} * 2; RETURN NEW; END $$ LANGUAGE plpgsql; \
                 CREATE TRIGGER hoppin_double BEFORE INSERT ON {t} \
                 FOR EACH ROW EXECUTE FUNCTION hoppin_double()"
            ),
            Dialect::SqlServer => format!(
                "CREATE TRIGGER hoppin_double ON {t} AFTER INSERT AS \
                 UPDATE {t} SET {amount} = {t}.{amount} * 2 FROM inserted i \
                 WHERE {t}.{} = i.{} AND {t}.{} = i.{}",
                d.quote_ident("売上日"),
                d.quote_ident("売上日"),
                d.quote_ident("店舗"),
                d.quote_ident("店舗")
            ),
            Dialect::Oracle => format!(
                "CREATE OR REPLACE TRIGGER hoppin_double BEFORE INSERT ON {t} \
                 FOR EACH ROW BEGIN :NEW.{amount} := :NEW.{amount} * 2; END;"
            ),
            Dialect::Sqlite => format!(
                "CREATE TRIGGER hoppin_double AFTER INSERT ON {t} BEGIN \
                 UPDATE {t} SET {amount} = {amount} * 2 WHERE rowid = NEW.rowid; END"
            ),
            _ => format!(
                "CREATE TRIGGER hoppin_double BEFORE INSERT ON {t} \
                 FOR EACH ROW SET NEW.{amount} = NEW.{amount} * 2"
            ),
        };
        db.execute(&trigger).await.unwrap();
        let before = table_rows(&mut db).await;
        let plan = plan_replace(
            d,
            &target(),
            &PeriodColumn::YearMonthText("対象月".into()),
            &november(),
            &meta("run-sum"),
        )
        .unwrap();
        let mut src = source(&[("202611", (2026, 11, 3), "𠮷野家", "10.00")]);
        let e = run_plan(&mut db, &plan, &mut src, RunOptions::default())
            .await
            .unwrap_err();
        assert!(
            matches!(&e.kind, RunErrorKind::Check { reason, .. } if reason.contains("total of 金額")),
            "{name}: {e}"
        );
        assert!(e.rolled_back, "{name}");
        assert_eq!(table_rows(&mut db).await, before, "{name}");
        let h = history(&mut db).await;
        assert_eq!(s(&h[0][2]), "failed", "{name}");
    }
}

/// `--on-missing delete` with no file at all: the month is only deleted.
#[tokio::test]
async fn delete_only() {
    let _guard = LOCK.lock().await;
    for (name, url) in urls() {
        let mut db = Db::connect(&url).await.unwrap();
        reset(&mut db, "").await;
        let m = LoadMeta {
            cleared: vec![Period::month(2026, 11).unwrap()],
            ..meta("run-del")
        };
        let plan = plan_replace(
            db.dialect(),
            &target(),
            &PeriodColumn::Date("売上日".into()),
            &MonthSet::new([]),
            &m,
        )
        .unwrap();
        run_plan(&mut db, &plan, &mut source(&[]), RunOptions::default())
            .await
            .unwrap();
        let rows = table_rows(&mut db).await;
        assert_eq!(rows.len(), 1, "{name}");
        assert_eq!((s(&rows[0][0]), s(&rows[0][3])), ("202610", "100.00"));
        let h = history(&mut db).await;
        assert_eq!((s(&h[0][2]), s(&h[0][3])), ("success", "0"), "{name}");
    }
}

/// November rows with amounts written as business files write them.
fn text_amounts(amounts: &[&str]) -> Rows {
    let mut src = source(&[]);
    src.items = amounts
        .iter()
        .enumerate()
        .map(|(i, a)| {
            Item::Row(Row {
                row: i as u64 + 2,
                values: vec![
                    Value::Text("202611".into()),
                    Value::Date(Date::new(2026, 11, 3).unwrap()),
                    Value::Text(format!("店{i}")),
                    Value::Text(a.to_string()),
                ],
            })
        })
        .collect::<Vec<_>>()
        .into_iter();
    src
}

async fn november_total(db: &mut Db) -> String {
    let d = db.dialect();
    let rows = db
        .query_text(&format!(
            "SELECT {} FROM (SELECT SUM({}) AS t FROM {} WHERE {} = '202611') s",
            amount_text(d, "t"),
            d.quote_ident("金額"),
            d.quote_name(TABLE),
            d.quote_ident("対象月"),
        ))
        .await
        .unwrap();
    s(&rows[0][0]).to_string()
}

/// `1,234.00` and `▲234` in a sum column load as numbers, so the total is
/// 1,000 on every database (SQLite used to store the text and sum it as 1).
#[tokio::test]
async fn formatted_amounts_total_exactly() {
    let _guard = LOCK.lock().await;
    for (name, url) in urls() {
        let mut db = Db::connect(&url).await.unwrap();
        reset(&mut db, "").await;
        for (i, amounts) in [
            ["1234.00", "-234"],
            ["1,234.00", "-234"],
            ["1234.00", "▲234"],
            ["1,234.00", "▲234"],
        ]
        .iter()
        .enumerate()
        {
            let plan = plan_replace(
                db.dialect(),
                &target(),
                &PeriodColumn::YearMonthText("対象月".into()),
                &november(),
                &meta(&format!("run-fmt-{i}")),
            )
            .unwrap();
            run_plan(
                &mut db,
                &plan,
                &mut text_amounts(amounts),
                RunOptions::default(),
            )
            .await
            .unwrap_or_else(|e| panic!("{name} {amounts:?}: {e}"));
            assert_eq!(
                november_total(&mut db).await,
                "1000.00",
                "{name} {amounts:?}"
            );
        }
        // Text that is not a number never reaches the table.
        let before = table_rows(&mut db).await;
        let plan = plan_replace(
            db.dialect(),
            &target(),
            &PeriodColumn::YearMonthText("対象月".into()),
            &november(),
            &meta("run-fmt-bad"),
        )
        .unwrap();
        let e = run_plan(
            &mut db,
            &plan,
            &mut text_amounts(&["1,234", "12円"]),
            RunOptions::default(),
        )
        .await
        .unwrap_err();
        assert!(
            e.to_string().contains("\"12円\" is not a number"),
            "{name}: {e}"
        );
        assert!(!e.rolled_back, "{name}");
        assert_eq!(table_rows(&mut db).await, before, "{name}");
    }
}

/// A value the database rounds (1.005 into DECIMAL(14,2)) makes the stage
/// total differ from the source total: the run stops before the target is
/// touched. SQLite keeps DECIMAL as REAL and does not round.
#[tokio::test]
async fn rounded_amounts_stop_the_load() {
    let _guard = LOCK.lock().await;
    for (name, url) in urls() {
        let mut db = Db::connect(&url).await.unwrap();
        if db.dialect() == Dialect::Sqlite {
            continue;
        }
        reset(&mut db, "").await;
        let before = table_rows(&mut db).await;
        let plan = plan_replace(
            db.dialect(),
            &target(),
            &PeriodColumn::YearMonthText("対象月".into()),
            &november(),
            &meta("run-round"),
        )
        .unwrap();
        let e = run_plan(
            &mut db,
            &plan,
            &mut source(&[("202611", (2026, 11, 3), "本店", "1.005")]),
            RunOptions::default(),
        )
        .await
        .unwrap_err();
        assert!(
            e.to_string()
                .contains("in the stage does not match the source files (source total 1.005)"),
            "{name}: {e}"
        );
        assert!(!e.rolled_back, "{name}");
        assert_eq!(table_rows(&mut db).await, before, "{name}");
    }
}

#[tokio::test]
async fn column_types_of_the_target() {
    use hoppin_core::sql::ColumnType;
    let _guard = LOCK.lock().await;
    for (name, url) in urls() {
        let mut db = Db::connect(&url).await.unwrap();
        reset(&mut db, "").await;
        let types = db.column_types(TABLE).await.unwrap();
        assert_eq!(
            types,
            [
                ("対象月".to_string(), ColumnType::Other),
                ("売上日".to_string(), ColumnType::Date),
                ("店舗".to_string(), ColumnType::Other),
                (
                    "金額".to_string(),
                    ColumnType::Decimal {
                        precision: Some(14),
                        scale: Some(2)
                    }
                ),
            ],
            "{name}"
        );
        assert!(
            db.column_types("no_such_table").await.unwrap().is_empty(),
            "{name}"
        );
    }
}

/// High-precision amounts (the 0.1.2 review): converted by the target's
/// column type, they load digit for digit on every database, trailing
/// zeros or not, and an extra significant digit is refused instead of
/// rounded to 15 digits.
#[tokio::test]
async fn high_precision_amounts_load_exactly() {
    use hoppin_core::sql::{ColumnType, coerce};
    let _guard = LOCK.lock().await;
    for (name, url) in urls() {
        let mut db = Db::connect(&url).await.unwrap();
        reset(&mut db, "").await;
        let types = db.column_types(TABLE).await.unwrap();
        let ty = types.iter().find(|(c, _)| c == "金額").unwrap().1;
        assert!(matches!(ty, ColumnType::Decimal { .. }), "{name}");
        // DECIMAL(14,2): 12 digits before the point.
        for (i, (raw, want)) in [
            ("123456789012.34", "123456789012.34"),
            ("123456789012.340", "123456789012.34"),
            ("100000000000.010", "100000000000.01"),
            ("-123,456,789,012.30", "-123456789012.30"),
        ]
        .iter()
        .enumerate()
        {
            let Value::Decimal(n) = coerce(ty, raw).unwrap() else {
                panic!("{name} {raw}");
            };
            let plan = plan_replace(
                db.dialect(),
                &target(),
                &PeriodColumn::YearMonthText("対象月".into()),
                &november(),
                &meta(&format!("run-hp-{i}")),
            )
            .unwrap();
            let mut src = source(&[]);
            src.items = vec![Item::Row(Row {
                row: 2,
                values: vec![
                    Value::Text("202611".into()),
                    Value::Date(Date::new(2026, 11, 3).unwrap()),
                    Value::Text("本店".into()),
                    Value::Decimal(n),
                ],
            })]
            .into_iter();
            run_plan(&mut db, &plan, &mut src, RunOptions::default())
                .await
                .unwrap_or_else(|e| panic!("{name} {raw}: {e}"));
            assert_eq!(november_total(&mut db).await, *want, "{name} {raw}");
        }
        for bad in [
            "123456789012.345",
            "0.30000000000000004",
            "1234567890123.00",
        ] {
            assert!(coerce(ty, bad).is_err(), "{name} {bad}");
        }
    }
}

#[tokio::test]
async fn max_change_stops_a_truncated_month() {
    let _guard = LOCK.lock().await;
    let four = [
        ("202611", (2026, 11, 3), "本店", "100.00"),
        ("202611", (2026, 11, 4), "新宿店", "100.00"),
        ("202611", (2026, 11, 5), "서울 지점", "100.00"),
        ("202611", (2026, 11, 6), "臺北門市", "100.00"),
    ];
    let guarded = |pct| Target {
        max_change: Some(pct),
        ..target()
    };
    for (name, url) in urls() {
        let mut db = Db::connect(&url).await.unwrap();
        reset(&mut db, "").await;
        let d = db.dialect();
        let plan = plan_replace(
            d,
            &target(),
            &PeriodColumn::YearMonthText("対象月".into()),
            &november(),
            &meta("run-1"),
        )
        .unwrap();
        run_plan(&mut db, &plan, &mut source(&four), RunOptions::default())
            .await
            .unwrap();
        let before = table_rows(&mut db).await;

        // A truncated November file: 4 rows → 1, 400.00 → 100.00.
        let plan = plan_replace(
            d,
            &guarded(30),
            &PeriodColumn::YearMonthText("対象月".into()),
            &november(),
            &meta("run-truncated"),
        )
        .unwrap();
        let e = run_plan(
            &mut db,
            &plan,
            &mut source(&four[..1]),
            RunOptions::default(),
        )
        .await
        .unwrap_err();
        assert!(
            matches!(e.kind, RunErrorKind::TooMuchChange(_)),
            "{name}: {e}"
        );
        let msg = e.to_string();
        assert!(
            msg.contains("202611  rows  4 → 1  (-75.0%)"),
            "{name}: {msg}"
        );
        assert!(
            msg.contains("202611  金額  400 → 100  (-75.0%)"),
            "{name}: {msg}"
        );
        assert!(msg.contains("--max-change 75"), "{name}: {msg}");
        assert!(!e.rolled_back, "{name}");
        assert_eq!(table_rows(&mut db).await, before, "{name}");
        let h = history(&mut db).await;
        assert_eq!(s(&h.last().unwrap()[2]), "failed", "{name}");

        // Within the limit (+10% on the total), on a date period column.
        let more: Vec<SourceRow> = four
            .iter()
            .map(|&(ym, day, shop, _)| (ym, day, shop, "110.00"))
            .collect();
        let plan = plan_replace(
            d,
            &guarded(30),
            &PeriodColumn::Date("売上日".into()),
            &november(),
            &meta("run-ok"),
        )
        .unwrap();
        let report = run_plan(&mut db, &plan, &mut source(&more), RunOptions::default())
            .await
            .unwrap();
        let got: Vec<(String, i64, i64, Option<i64>)> = report
            .comparisons
            .iter()
            .map(|c| (c.measure.to_string(), c.old, c.new, c.change_bp))
            .collect();
        assert_eq!(
            got,
            [
                ("rows".to_string(), 4, 4, Some(0)),
                ("金額".to_string(), 400, 440, Some(1000)),
            ],
            "{name}"
        );

        // A month not in the table yet is loaded without comparison.
        let december: MonthSet = Period::month(2026, 12).unwrap().into();
        let plan = plan_replace(
            d,
            &guarded(0),
            &PeriodColumn::YearMonthText("対象月".into()),
            &december,
            &meta("run-new"),
        )
        .unwrap();
        let report = run_plan(
            &mut db,
            &plan,
            &mut source(&[("202612", (2026, 12, 1), "本店", "5.00")]),
            RunOptions::default(),
        )
        .await
        .unwrap();
        assert!(
            report.comparisons.iter().all(|c| c.change_bp.is_none()),
            "{name}: {:?}",
            report.comparisons
        );
    }
}

#[tokio::test]
async fn formal_replace_multiset_and_rerun() {
    use std::fmt::Write as _;
    let _guard = LOCK.lock().await;
    let mut db = Db::connect("sqlite::memory:").await.unwrap();
    let mut cases = String::new();
    for mask in 0u8..8 {
        reset(&mut db, "").await;
        if mask & 4 != 0 {
            db.execute("INSERT INTO \"売上明細\" VALUES ('202610', '2026-10-31', '本店', 100.00)")
                .await
                .unwrap();
        }
        let before = table_rows(&mut db).await;
        let mut left = vec![("202611", (2026, 11, 3), "3", "10.00")];
        if mask & 1 != 0 {
            left.push(left[0]);
        }
        let mut right = vec![("202612", (2026, 12, 4), "4", "20.00")];
        if mask & 2 != 0 {
            right.push(right[0]);
        }
        let plan_left = plan_replace(
            db.dialect(),
            &target(),
            &PeriodColumn::YearMonthText("対象月".into()),
            &november(),
            &meta("left"),
        )
        .unwrap();
        let december = MonthSet::new([Period::month(2026, 12).unwrap()]);
        let plan_right = plan_replace(
            db.dialect(),
            &target(),
            &PeriodColumn::YearMonthText("対象月".into()),
            &december,
            &meta("right"),
        )
        .unwrap();
        let record = |cases: &mut String, phase: &str, rows: &[Vec<Option<String>>]| {
            write!(cases, "{mask} {phase}").unwrap();
            for row in rows {
                let value = match s(&row[2]) {
                    "本店" => 0,
                    "支店A" => 1,
                    "支店B" => 2,
                    "3" => 3,
                    "4" => 4,
                    x => panic!("unexpected shop {x}"),
                };
                write!(cases, " {}:{value}", s(&row[0])).unwrap();
            }
            writeln!(cases).unwrap();
        };
        record(&mut cases, "old", &before);
        run_plan(
            &mut db,
            &plan_left,
            &mut source(&left),
            RunOptions::default(),
        )
        .await
        .unwrap();
        let first = table_rows(&mut db).await;
        record(&mut cases, "left", &first);
        run_plan(
            &mut db,
            &plan_left,
            &mut source(&left),
            RunOptions::default(),
        )
        .await
        .unwrap();
        assert_eq!(table_rows(&mut db).await, first, "repeat mask={mask}");
        run_plan(
            &mut db,
            &plan_right,
            &mut source(&right),
            RunOptions::default(),
        )
        .await
        .unwrap();
        let left_right = table_rows(&mut db).await;
        record(&mut cases, "both", &left_right);
        reset(&mut db, "").await;
        if mask & 4 != 0 {
            db.execute("INSERT INTO \"売上明細\" VALUES ('202610', '2026-10-31', '本店', 100.00)")
                .await
                .unwrap();
        }
        run_plan(
            &mut db,
            &plan_right,
            &mut source(&right),
            RunOptions::default(),
        )
        .await
        .unwrap();
        run_plan(
            &mut db,
            &plan_left,
            &mut source(&left),
            RunOptions::default(),
        )
        .await
        .unwrap();
        assert_eq!(table_rows(&mut db).await, left_right, "order mask={mask}");
        assert_eq!(
            first.iter().filter(|r| s(&r[0]) == "202610").count(),
            if mask & 4 != 0 { 2 } else { 1 }
        );
        assert_eq!(first.iter().filter(|r| s(&r[2]) == "3").count(), left.len());
    }
    if let Some(path) = std::env::var_os("HOPPIN_REPLACE_CASES") {
        std::fs::write(path, cases).unwrap();
    }
}

/// A fraction of a second the column would round is refused, so the column's
/// precision has to be read from the database.
#[tokio::test]
async fn second_fractions_of_date_time_columns_are_known() {
    use hoppin_core::sql::ColumnType;
    let _guard = LOCK.lock().await;
    for (name, url) in urls() {
        let mut db = Db::connect(&url).await.unwrap();
        let (declared, expected) = match db.dialect() {
            Dialect::MySql => ("DATETIME(3)", ColumnType::Timestamp { fraction: Some(3) }),
            Dialect::Postgres => ("TIMESTAMP(3)", ColumnType::Timestamp { fraction: Some(3) }),
            // Loaded as written (an offset is dropped by the server), with
            // the fraction checked.
            Dialect::SqlServer => ("datetime2(3)", ColumnType::TextTime { fraction: 3 }),
            _ => continue,
        };
        db.execute("DROP TABLE IF EXISTS hoppin_fraction")
            .await
            .unwrap();
        db.execute(&format!("CREATE TABLE hoppin_fraction (at {declared})"))
            .await
            .unwrap();
        let types = db.column_types("hoppin_fraction").await.unwrap();
        assert_eq!(types, [("at".to_string(), expected)], "{name}");
        db.execute("DROP TABLE hoppin_fraction").await.unwrap();
    }
}
