//! What the Lean model of `formal/upsert/` is compared with: the statements
//! of an upsert run twice on SQLite.

use std::fmt::Write as _;

use hoppin_core::data::{DataError, DataType, Field, Item, RecordSource, Row, Schema, Value};
use hoppin_core::sql::{LoadMeta, MergeMode, RunOptions, Target, plan_merge, run_plan};
use hoppin_db::Db;

struct Rows(Schema, std::vec::IntoIter<Item>);

impl RecordSource for Rows {
    fn schema(&self) -> &Schema {
        &self.0
    }

    fn next_item(&mut self) -> Result<Option<Item>, DataError> {
        Ok(self.1.next())
    }

    fn name(&self) -> String {
        "rows".into()
    }
}

fn source(rows: &[(Option<u64>, u64)]) -> Rows {
    let field = |name: &str| Field {
        name: name.into(),
        ty: DataType::Integer,
        nullable: true,
    };
    let items = rows
        .iter()
        .enumerate()
        .map(|(i, (k, v))| {
            Item::Row(Row {
                row: i as u64,
                values: vec![
                    k.map_or(Value::Null, |k| Value::Int(k as i64)),
                    Value::Int(*v as i64),
                ],
            })
        })
        .collect::<Vec<_>>();
    Rows(Schema::new(vec![field("k"), field("v")]), items.into_iter())
}

fn show(rows: &[(Option<u64>, u64)]) -> String {
    rows.iter()
        .map(|(k, v)| format!("{}:{v}", k.map_or("-".to_string(), |k| k.to_string())))
        .collect::<Vec<_>>()
        .join(" ")
}

async fn table(db: &mut Db) -> String {
    db.query_text("SELECT k, v FROM t ORDER BY rowid")
        .await
        .unwrap()
        .iter()
        .map(|r| {
            format!(
                "{}:{}",
                r[0].as_deref().unwrap_or("-"),
                r[1].as_deref().unwrap_or("-")
            )
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[tokio::test]
async fn upsert_cases() {
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    let mut below = move |n: u64| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state % n
    };
    let mut db = Db::connect("sqlite::memory:").await.unwrap();
    let target = Target {
        table: "t".into(),
        columns: vec!["k".into(), "v".into()],
        history_table: "history".into(),
        sum_columns: vec![],
        max_change: None,
    };
    let mut cases = String::new();
    for n in 0..1500 {
        db.execute("DROP TABLE IF EXISTS t").await.unwrap();
        db.execute("CREATE TABLE t (k INTEGER, v INTEGER)")
            .await
            .unwrap();
        // 0 stands for an empty key. A key is in the source at most once.
        let before: Vec<(Option<u64>, u64)> = (0..below(5))
            .map(|_| (Some(below(6)).filter(|k| *k > 0), below(9)))
            .collect();
        for row in &before {
            let k = row.0.map_or("NULL".to_string(), |k| k.to_string());
            db.execute(&format!("INSERT INTO t VALUES ({k}, {})", row.1))
                .await
                .unwrap();
        }
        let mut input: Vec<(Option<u64>, u64)> = Vec::new();
        for _ in 0..1 + below(5) {
            let k = Some(below(6)).filter(|k| *k > 0);
            let v = below(9);
            if !input.iter().any(|r| r.0 == k) {
                input.push((k, v));
            }
        }
        let mut after = Vec::new();
        for run in 0..2 {
            let meta = LoadMeta::new(format!("run-{n}-{run}"));
            let plan = plan_merge(
                db.dialect(),
                &target,
                &meta,
                MergeMode::Upsert,
                &["k".to_string()],
                &[],
            )
            .unwrap();
            run_plan(&mut db, &plan, &mut source(&input), RunOptions::default())
                .await
                .unwrap();
            after.push(table(&mut db).await);
        }
        writeln!(
            cases,
            "{}\t{}\t{}\t{}",
            show(&before),
            show(&input),
            after[0],
            after[1]
        )
        .unwrap();
    }
    if let Ok(file) = std::env::var("HOPPIN_UPSERT_CASES") {
        std::fs::write(file, cases).unwrap();
    }
}
