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

#[test]
fn copy_existing_stage_files() {
    let Some(config) = enabled() else { return };
    let (Ok(stage), Ok(stage_url)) = (
        std::env::var("HOPPIN_TEST_SNOWFLAKE_STAGE"),
        std::env::var("HOPPIN_TEST_SNOWFLAKE_STAGE_URL"),
    ) else {
        return;
    };
    let t = Table::create(config, "existing-stage");
    let name = t.plain.rsplit('.').next().unwrap().to_ascii_lowercase();
    let prefix = format!("existing-copy-{name}");
    let file = t.file("existing.csv", "202612,2026-12-01,東京,12.30\n");
    let object = format!("{}/{prefix}/existing.csv", stage_url.trim_end_matches('/'));
    struct Cleanup(String);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = Command::new("aws").args(["s3", "rm", &self.0]).output();
        }
    }
    let _cleanup = Cleanup(object.clone());
    let upload = Command::new("aws")
        .args(["s3", "cp", &file, &object])
        .output()
        .unwrap();
    assert!(
        upload.status.success(),
        "{}",
        String::from_utf8_lossy(&upload.stderr)
    );
    let source = format!("{}/{prefix}/", stage.trim_end_matches('/'));
    let (code, out, err) = hoppin(&[
        "snowflake-copy",
        "--table",
        &t.plain,
        "--stage",
        &source,
        "--format",
        "csv",
        "--file",
        "existing.csv",
        "--execute",
    ]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(out.contains("LOADED"), "{out}");
    assert_eq!(t.rows("202612"), 1);
    assert_eq!(t.cents(), 1230);
    assert_eq!(
        t.number(&format!(
            "SELECT COUNT(*) FROM {} WHERE \"CUSTOMER\" = '東京'",
            t.quoted
        )),
        1
    );
    let second = t.file("valid.csv", "202611,2026-11-01,大阪,4.00\n");
    let invalid = t.file("invalid.csv", "202611,not-a-date,京都,3.00\n");
    let valid_object = format!("{}/{prefix}/valid.csv", stage_url.trim_end_matches('/'));
    let invalid_object = format!("{}/{prefix}/invalid.csv", stage_url.trim_end_matches('/'));
    let _valid_cleanup = Cleanup(valid_object.clone());
    let _invalid_cleanup = Cleanup(invalid_object.clone());
    for (local, remote) in [(&second, &valid_object), (&invalid, &invalid_object)] {
        let output = Command::new("aws")
            .args(["s3", "cp", local, remote])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    let (code, out, err) = hoppin(&[
        "snowflake-copy",
        "--table",
        &t.plain,
        "--stage",
        &source,
        "--format",
        "csv",
        "--file",
        "valid.csv",
        "--validate",
        "--execute",
    ]);
    assert_eq!(code, Some(0), "clean validation must succeed: {out}{err}");
    assert_eq!(t.rows("202611"), 0);
    let (code, out, err) = hoppin(&[
        "snowflake-copy",
        "--table",
        &t.plain,
        "--stage",
        &source,
        "--format",
        "csv",
        "--file",
        "invalid.csv",
        "--validate",
        "--execute",
    ]);
    assert_eq!(code, Some(1), "{out}{err}");
    assert!(out.to_lowercase().contains("date"), "{out}");
    assert_eq!(t.rows("202611"), 0, "validation must not load rows");
    let (code, out, err) = hoppin(&[
        "snowflake-copy",
        "--table",
        &t.plain,
        "--stage",
        &source,
        "--format",
        "csv",
        "--file",
        "valid.csv",
        "--file",
        "invalid.csv",
        "--execute",
    ]);
    assert_ne!(code, Some(0), "{out}{err}");
    assert_eq!(
        t.rows("202611"),
        0,
        "a failed COPY must not load the valid file"
    );
    assert_eq!(t.rows("202612"), 1);
    let mixed = t.file(
        "mixed.csv",
        "202611,2026-11-02,神戸,5.00\n202611,invalid-date,京都,3.00\n",
    );
    let mixed_object = format!("{}/{prefix}/mixed.csv", stage_url.trim_end_matches('/'));
    let _mixed_cleanup = Cleanup(mixed_object.clone());
    let upload = Command::new("aws")
        .args(["s3", "cp", &mixed, &mixed_object])
        .output()
        .unwrap();
    assert!(
        upload.status.success(),
        "{}",
        String::from_utf8_lossy(&upload.stderr)
    );
    let (code, out, err) = hoppin(&[
        "snowflake-copy",
        "--table",
        &t.plain,
        "--stage",
        &source,
        "--format",
        "csv",
        "--file",
        "mixed.csv",
        "--on-error",
        "continue",
        "--execute",
    ]);
    assert_eq!(code, Some(1), "partial loads must be signalled: {out}{err}");
    assert!(out.contains("PARTIALLY_LOADED"), "{out}");
    assert_eq!(t.rows("202611"), 1);
    let (code, out, err) = hoppin(&[
        "snowflake-copy",
        "--table",
        &t.plain,
        "--stage",
        &source,
        "--format",
        "csv",
        "--file",
        "mixed.csv",
        "--validate",
        "--execute",
    ]);
    assert_eq!(
        code,
        Some(1),
        "validation after a partial load must report errors: {out}{err}"
    );
    assert!(out.to_lowercase().contains("date"), "{out}");
    assert_eq!(t.rows("202611"), 1);
    let skipped = t.file(
        "skip.csv",
        "202611,2026-11-03,神戸,8.00\n202611,invalid-date,京都,3.00\n",
    );
    let skipped_object = format!("{}/{prefix}/skip.csv", stage_url.trim_end_matches('/'));
    let _skipped_cleanup = Cleanup(skipped_object.clone());
    let upload = Command::new("aws")
        .args(["s3", "cp", &skipped, &skipped_object])
        .output()
        .unwrap();
    assert!(
        upload.status.success(),
        "{}",
        String::from_utf8_lossy(&upload.stderr)
    );
    let (code, out, err) = hoppin(&[
        "snowflake-copy",
        "--table",
        &t.plain,
        "--stage",
        &source,
        "--format",
        "csv",
        "--file",
        "skip.csv",
        "--on-error",
        "skip-file",
        "--execute",
    ]);
    assert_eq!(code, Some(1), "skipped files must be signalled: {out}{err}");
    assert_eq!(
        t.rows("202611"),
        1,
        "skip-file must leave the entire file unloaded"
    );
}

#[test]
fn copy_existing_json_and_parquet_files() {
    let Some(config) = enabled() else { return };
    if std::env::var("HOPPIN_TEST_PYARROW").as_deref() != Ok("1") {
        return;
    }
    let (Ok(stage), Ok(stage_url)) = (
        std::env::var("HOPPIN_TEST_SNOWFLAKE_STAGE"),
        std::env::var("HOPPIN_TEST_SNOWFLAKE_STAGE_URL"),
    ) else {
        return;
    };
    let t = Table::create(config, "stage-formats");
    t.sql(&[&format!(
        "ALTER TABLE {} ADD COLUMN \"PAYLOAD\" VARIANT",
        t.quoted
    )]);
    for column in ["TARGET_MONTH", "SALE_DATE", "CUSTOMER", "AMOUNT"] {
        t.sql(&[&format!(
            "ALTER TABLE {} DROP COLUMN \"{column}\"",
            t.quoted
        )]);
    }
    let name = t.plain.rsplit('.').next().unwrap().to_ascii_lowercase();
    let prefix = format!("formats-copy-{name}");
    let json = t.file("record.json", "{\"city\":\"東京\",\"amount\":42}\n");
    let parquet = t.dir.join("record.parquet");
    let generated = Command::new("python3").args(["-c", "import pyarrow as pa, pyarrow.parquet as pq, sys; pq.write_table(pa.table({'city':['大阪'], 'amount':[57]}), sys.argv[1])", parquet.to_str().unwrap()]).output().unwrap();
    assert!(
        generated.status.success(),
        "{}",
        String::from_utf8_lossy(&generated.stderr)
    );
    struct Cleanup(String);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = Command::new("aws").args(["s3", "rm", &self.0]).output();
        }
    }
    let source = format!("{}/{prefix}/", stage.trim_end_matches('/'));
    for (file, kind) in [(&json, "json"), (&parquet.display().to_string(), "parquet")] {
        let base = std::path::Path::new(file)
            .file_name()
            .unwrap()
            .to_str()
            .unwrap();
        let object = format!("{}/{prefix}/{base}", stage_url.trim_end_matches('/'));
        let _cleanup = Cleanup(object.clone());
        let upload = Command::new("aws")
            .args(["s3", "cp", file, &object])
            .output()
            .unwrap();
        assert!(
            upload.status.success(),
            "{}",
            String::from_utf8_lossy(&upload.stderr)
        );
        let (code, out, err) = hoppin(&[
            "snowflake-copy",
            "--table",
            &t.plain,
            "--stage",
            &source,
            "--format",
            kind,
            "--file",
            base,
            "--execute",
        ]);
        assert_eq!(code, Some(0), "{out}{err}");
        assert!(out.contains("LOADED"), "{out}");
    }
    assert_eq!(
        t.number(&format!(
            "SELECT COUNT(*) FROM {} WHERE \"PAYLOAD\":city::STRING IN ('東京', '大阪')",
            t.quoted
        )),
        2
    );
}

/// Uses a disposable table, format and S3 prefix. Each assertion opens a new
/// Snowflake session, so rolled-back rows are checked from outside the writer.
#[test]
fn staged_multi_file_replace_preserves_target_on_failure() {
    let Some(config) = enabled() else { return };
    let (Ok(stage), Ok(stage_url)) = (
        std::env::var("HOPPIN_TEST_SNOWFLAKE_STAGE"),
        std::env::var("HOPPIN_TEST_SNOWFLAKE_STAGE_URL"),
    ) else {
        eprintln!("skipping: staged replacement requires the test stage and S3 URL");
        return;
    };
    let table = Table::create(config, "atomic-multifile");
    let unique = table.plain.rsplit('.').next().unwrap();
    let run_id = format!("run-{unique}");
    let stage_folder = format!("{}/{run_id}", stage.trim_end_matches('/'));
    let s3_folder = format!("{}/{run_id}", stage_url.trim_end_matches('/'));
    let format_plain = format!(
        "{}.{}.{}_HEADER",
        table.config.database.as_deref().unwrap(),
        table.config.schema.as_deref().unwrap(),
        unique
    );
    let format_quoted = format!(
        "\"{}\".\"{}\".\"{}_HEADER\"",
        table.config.database.as_deref().unwrap(),
        table.config.schema.as_deref().unwrap(),
        unique
    );
    struct Cleanup {
        config: SnowflakeConfig,
        format: String,
        prefix: String,
    }
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = Command::new("aws")
                .args(["s3", "rm", &self.prefix, "--recursive"])
                .output();
            if let Ok(mut session) = block_on(hoppin_snowflake::connect(&self.config)) {
                let _ = block_on(
                    session.execute(&format!("DROP FILE FORMAT IF EXISTS {}", self.format)),
                );
            }
        }
    }
    let _cleanup = Cleanup {
        config: table.config.clone(),
        format: format_quoted.clone(),
        prefix: s3_folder.clone(),
    };
    table.sql(&[
        &format!("CREATE FILE FORMAT {format_quoted} TYPE = CSV PARSE_HEADER = FALSE SKIP_HEADER = 0 FIELD_OPTIONALLY_ENCLOSED_BY = '\"' ESCAPE_UNENCLOSED_FIELD = NONE EMPTY_FIELD_AS_NULL = FALSE NULL_IF = () ERROR_ON_COLUMN_COUNT_MISMATCH = TRUE"),
        &format!("INSERT INTO {} VALUES ('202612', '2026-12-01', 'old-a', 10), ('202612', '2026-12-02', 'old-b', 20)", table.quoted),
    ]);
    let header = "TARGET_MONTH,SALE_DATE,CUSTOMER,AMOUNT\n";
    let first = format!("{header}202612,2026-12-03,new-a,1\n");
    let second = format!("{header}202612,2026-12-04,new-b,2\n");
    let bad = format!("{header}202612,not-a-date,new-b,2\n");
    let upload = |name: &str, contents: &str| {
        let local = table.file(name, contents);
        let object = format!("{s3_folder}/{name}");
        let result = Command::new("aws")
            .args(["s3", "cp", &local, &object])
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
    };
    upload("first.csv", &first);
    let manifest_path = table.dir.join("manifest.toml");
    let workflow_path = table.dir.join("workflow.toml");
    std::fs::write(&workflow_path, "[[actions]]\nname = 'replace'\ntype = 'snowflake-replace-staged'\nfile = 'manifest.toml'\n").unwrap();
    let write_manifest = |normalization: &str| {
        std::fs::write(
            &manifest_path,
            format!(
                r#"
target = {:?}
stage = {:?}
run-id = {:?}
header-format = {:?}
columns = ["TARGET_MONTH", "SALE_DATE", "CUSTOMER", "AMOUNT"]
scope-columns = ["TARGET_MONTH"]
scopes = [["202612"]]
normalize-set = {:?}
[[files]]
name = "first.csv"
rows = 1
[[files]]
name = "second.csv"
rows = 1
"#,
                table.plain, stage_folder, run_id, format_plain, normalization
            ),
        )
        .unwrap();
    };
    let run = || hoppin(&["run", "--json", workflow_path.to_str().unwrap()]);
    let old = || {
        assert_eq!(table.rows("202612"), 2);
        assert_eq!(table.cents(), 3000);
    };
    write_manifest("\"CUSTOMER\" = TRIM(\"CUSTOMER\")");
    let (code, out, err) = run();
    assert_ne!(code, Some(0), "missing file: {out}{err}");
    old();
    upload("second.csv", header);
    let (code, out, err) = run();
    assert_ne!(code, Some(0), "empty data: {out}{err}");
    old();
    upload("second.csv", &bad);
    let (code, out, err) = run();
    assert_ne!(code, Some(0), "second COPY: {out}{err}");
    old();
    upload("second.csv", &second);
    write_manifest("\"AMOUNT\" = 1 / 0");
    let (code, out, err) = run();
    assert_ne!(code, Some(0), "normalization: {out}{err}");
    old();
    write_manifest("\"CUSTOMER\" = TRIM(\"CUSTOMER\")");
    let (code, out, err) = run();
    assert_eq!(code, Some(0), "success: {out}{err}");
    assert_eq!(table.rows("202612"), 2);
    assert_eq!(table.cents(), 300);
}
