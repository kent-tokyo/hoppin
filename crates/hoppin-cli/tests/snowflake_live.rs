//! Period replace on a real Snowflake account. Opt-in: these tests do
//! nothing unless `HOPPIN_TEST_SNOWFLAKE=1` is set together with the
//! connection variables `hoppin replace` reads (`HOPPIN_SNOWFLAKE_ACCOUNT`,
//! `_USER`, a key, password or token, `_WAREHOUSE`, `_DATABASE`, `_SCHEMA`).
//! They create a table named `HOPPIN_TEST_<pid>_<time>` in that schema and
//! drop it at the end (also when a check fails), and delete their rows from
//! `HOPPIN_LOAD_HISTORY`.
//!
//! The staged COPY test also needs `HOPPIN_TEST_SNOWFLAKE_STAGE` (an
//! external stage, `@DB.SCHEMA.STAGE`) and `HOPPIN_TEST_SNOWFLAKE_STAGE_URL`
//! (its `s3://` URL), with AWS credentials in the usual variables.
//!
//! Run: `HOPPIN_TEST_SNOWFLAKE=1 cargo test -p hoppin --test snowflake_live
//! -- --test-threads=1`. See docs/snowflake.md.

use std::path::PathBuf;
use std::process::Command;

use hoppin_snowflake::{Executor, SnowflakeConfig, SnowflakeSession};

fn enabled() -> Option<SnowflakeConfig> {
    if std::env::var("HOPPIN_TEST_SNOWFLAKE").as_deref() != Ok("1") {
        eprintln!("skipping: set HOPPIN_TEST_SNOWFLAKE=1 to run against a real account");
        return None;
    }
    let config = SnowflakeConfig::from_env().expect("HOPPIN_SNOWFLAKE_* settings");
    assert!(
        config.database.is_some() && config.schema.is_some(),
        "set HOPPIN_SNOWFLAKE_DATABASE and HOPPIN_SNOWFLAKE_SCHEMA for the test table"
    );
    Some(config)
}

fn hoppin(args: &[&str]) -> (Option<i32>, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .args(args)
        .output()
        .unwrap();
    (
        out.status.code(),
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

fn block_on<T>(f: impl std::future::Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(f)
}

/// A test table, dropped (with its load history rows) when the test ends.
struct Table {
    config: SnowflakeConfig,
    /// `"DB"."SCHEMA"."HOPPIN_TEST_…"`.
    quoted: String,
    /// `DB.SCHEMA.HOPPIN_TEST_…` for `--table`.
    plain: String,
    history: String,
    dir: PathBuf,
}

impl Table {
    fn create(config: SnowflakeConfig, what: &str) -> Table {
        let (db, schema) = (
            config.database.clone().unwrap(),
            config.schema.clone().unwrap(),
        );
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis();
        let name = format!("HOPPIN_TEST_{}_{stamp}", std::process::id());
        let dir = std::env::temp_dir().join(format!("hoppin-sf-{what}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let t = Table {
            quoted: format!("\"{db}\".\"{schema}\".\"{name}\""),
            plain: format!("{db}.{schema}.{name}"),
            history: format!("\"{db}\".\"{schema}\".\"HOPPIN_LOAD_HISTORY\""),
            config,
            dir,
        };
        t.sql(&[&format!(
            "CREATE TABLE {} (\"TARGET_MONTH\" VARCHAR, \"SALE_DATE\" DATE, \"CUSTOMER\" VARCHAR, \"AMOUNT\" NUMBER(14,2))",
            t.quoted
        )]);
        t
    }

    fn session(&self) -> SnowflakeSession {
        block_on(hoppin_snowflake::connect(&self.config)).expect("connect to Snowflake")
    }

    fn sql(&self, statements: &[&str]) {
        let mut s = self.session();
        block_on(async {
            for q in statements {
                s.execute(q).await.unwrap_or_else(|e| panic!("{q}: {e}"));
            }
        });
    }

    fn number(&self, query: &str) -> i64 {
        let mut s = self.session();
        block_on(s.query_i64(query)).unwrap_or_else(|e| panic!("{query}: {e}"))
    }

    /// Rows of a month, and the total of AMOUNT × 100 over the table.
    fn rows(&self, month: &str) -> i64 {
        self.number(&format!(
            "SELECT COUNT(*) FROM {} WHERE \"TARGET_MONTH\" = '{month}'",
            self.quoted
        ))
    }

    fn cents(&self) -> i64 {
        self.number(&format!(
            "SELECT COALESCE(SUM(\"AMOUNT\") * 100, 0)::NUMBER FROM {}",
            self.quoted
        ))
    }

    fn file(&self, name: &str, text: &str) -> String {
        let p = self.dir.join(name);
        std::fs::write(&p, text).unwrap();
        p.display().to_string()
    }

    fn replace(&self, extra: &[&str], files: &[&str]) -> (Option<i32>, String, String) {
        let mut args = vec![
            "replace",
            "--execute",
            "--table",
            &self.plain,
            "--month-column",
            "TARGET_MONTH",
            "--columns",
            "TARGET_MONTH,SALE_DATE,CUSTOMER,AMOUNT",
            "--sum-columns",
            "AMOUNT",
            "--period",
            "202611,202612",
        ];
        args.extend_from_slice(extra);
        args.extend_from_slice(files);
        hoppin(&args)
    }
}

impl Drop for Table {
    fn drop(&mut self) {
        let mut s = self.session();
        let name = self
            .plain
            .rsplit('.')
            .next()
            .unwrap_or_default()
            .to_string();
        block_on(async {
            let _ = s
                .execute(&format!("DROP TABLE IF EXISTS {}", self.quoted))
                .await;
            let _ = s
                .execute(&format!(
                    "DELETE FROM {} WHERE target_table LIKE '%{name}%'",
                    self.history
                ))
                .await;
        });
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn files(t: &Table) -> Vec<String> {
    vec![
        t.file(
            "売上_202611.csv",
            "TARGET_MONTH,SALE_DATE,CUSTOMER,AMOUNT\n202611,2026-11-04,東京商事,1200.50\n202611,2026-11-05,大阪物産,-300\n",
        ),
        t.file(
            "売上_202612.csv",
            "TARGET_MONTH,SALE_DATE,CUSTOMER,AMOUNT\n202612,2026-12-01,株式会社𠮷野,500\n",
        ),
    ]
}

/// Months in the files are replaced, other months are left alone, a second
/// run changes nothing, and a failed check leaves the table as it was.
#[test]
fn period_replace_round_trip() {
    let Some(config) = enabled() else { return };
    let t = Table::create(config, "replace");
    t.sql(&[&format!(
        "INSERT INTO {} VALUES ('202610', '2026-10-31', '残す', 10), ('202611', '2026-11-01', '古い行', 99)",
        t.quoted
    )]);
    let f = files(&t);
    let f: Vec<&str> = f.iter().map(String::as_str).collect();
    let (code, out, err) = t.replace(&[], &f);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(
        (t.rows("202610"), t.rows("202611"), t.rows("202612")),
        (1, 2, 1)
    );
    assert_eq!(t.cents(), 1000 + 120050 - 30000 + 50000);
    assert_eq!(
        t.number(&format!(
            "SELECT COUNT(*) FROM {} WHERE \"CUSTOMER\" = '株式会社𠮷野'",
            t.quoted
        )),
        1,
        "CJK text beyond U+FFFF survives"
    );

    // The same files again: same result.
    let (code, out, err) = t.replace(&[], &f);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(
        (t.rows("202610"), t.rows("202611"), t.rows("202612")),
        (1, 2, 1)
    );

    // A file the checks reject: nothing changes.
    let bad = t.file(
        "売上_202611.csv",
        "TARGET_MONTH,SALE_DATE,CUSTOMER,AMOUNT\n202611,2026-11-04,東京商事,abc\n",
    );
    let (code, out, err) = t.replace(&[], &[&bad, f[1]]);
    assert_ne!(code, Some(0), "{out}{err}");
    assert_eq!(
        (t.rows("202610"), t.rows("202611"), t.rows("202612")),
        (1, 2, 1)
    );
    assert_eq!(t.cents(), 1000 + 120050 - 30000 + 50000);
    let history = t.number(&format!(
        "SELECT COUNT(*) FROM {} WHERE target_table LIKE '%{}%'",
        t.history,
        t.plain.rsplit('.').next().unwrap()
    ));
    assert!(history >= 2, "load history rows: {history}");
}

/// The same load through an external stage (`--stage`): files are uploaded
/// to S3 and loaded with COPY INTO.
#[test]
fn staged_copy() {
    let Some(config) = enabled() else { return };
    let (Ok(stage), Ok(url)) = (
        std::env::var("HOPPIN_TEST_SNOWFLAKE_STAGE"),
        std::env::var("HOPPIN_TEST_SNOWFLAKE_STAGE_URL"),
    ) else {
        eprintln!("skipping: HOPPIN_TEST_SNOWFLAKE_STAGE and _STAGE_URL are not set");
        return;
    };
    let t = Table::create(config, "stage");
    let f = files(&t);
    let f: Vec<&str> = f.iter().map(String::as_str).collect();
    let (code, out, err) = t.replace(&["--stage", &stage, "--stage-url", &url], &f);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!((t.rows("202611"), t.rows("202612")), (2, 1));
    assert_eq!(t.cents(), 120050 - 30000 + 50000);
}
