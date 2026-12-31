//! A stand-in Snowflake over HTTPS. The driver checks certificates against the
//! system roots, which only Linux lets a test replace (`SSL_CERT_FILE`).

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::{Arc, Mutex};

use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::{ServerConfig, ServerConnection, StreamOwned};
use serde_json::{Value, json};

/// What one statement returns: column names and types, then rows.
pub struct Table {
    columns: Vec<(&'static str, &'static str)>,
    rows: Vec<Vec<Value>>,
}

type Answer = dyn Fn(&str) -> Result<Table, String> + Send + Sync;

struct Server {
    s3: String,
    dir: tempfile::TempDir,
    port: u16,
    statements: Arc<Mutex<Vec<String>>>,
}

fn openssl(dir: &Path, args: &str) {
    let out = Command::new("openssl")
        .current_dir(dir)
        .args(args.split(' '))
        .output()
        .expect("openssl is installed");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A test CA and a certificate for `localhost` signed by it.
fn certificates(dir: &Path) {
    std::fs::write(
        dir.join("leaf.ext"),
        "subjectAltName=DNS:localhost\nbasicConstraints=CA:FALSE\nextendedKeyUsage=serverAuth\n",
    )
    .unwrap();
    openssl(
        dir,
        "req -x509 -newkey rsa:2048 -nodes -days 2 -subj /CN=test-ca -keyout ca.key -out ca.pem",
    );
    openssl(
        dir,
        "req -newkey rsa:2048 -nodes -subj /CN=localhost -keyout leaf.key -out leaf.csr",
    );
    openssl(
        dir,
        "x509 -req -in leaf.csr -CA ca.pem -CAkey ca.key -CAcreateserial -days 2 -extfile leaf.ext -out leaf.pem",
    );
}

fn reply(sql: &str, id: usize, answer: &Answer) -> Value {
    match answer(sql) {
        Ok(table) => {
            let types: Vec<Value> = table
                .columns
                .iter()
                .map(|(name, ty)| {
                    let text = *ty == "text";
                    json!({"name": name, "type": ty, "nullable": true,
                        "scale": if text { Value::Null } else { json!(0) },
                        "precision": if text { Value::Null } else { json!(38) },
                        "length": if text { json!(16_777_216) } else { Value::Null }})
                })
                .collect();
            json!({"success": true, "data": {
                "queryId": format!("query-{id}"), "rowtype": types, "rowset": table.rows,
                "returned": table.rows.len(), "total": table.rows.len(),
                "queryResultFormat": "json"}})
        }
        Err(message) => json!({"success": false, "code": "002003", "sqlState": "42S02",
            "message": message, "data": {"queryId": format!("query-{id}")}}),
    }
}

impl Server {
    fn start(answer: Arc<Answer>) -> Server {
        let dir = tempfile::tempdir().unwrap();
        certificates(dir.path());
        let certs: Vec<_> = CertificateDer::pem_file_iter(dir.path().join("leaf.pem"))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        let key = PrivateKeyDer::from_pem_file(dir.path().join("leaf.key")).unwrap();
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let config = Arc::new(
            ServerConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .unwrap()
                .with_no_client_auth()
                .with_single_cert(certs, key)
                .unwrap(),
        );
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let statements = Arc::new(Mutex::new(Vec::new()));
        let log = statements.clone();
        std::thread::spawn(move || {
            for socket in listener.incoming().flatten() {
                let (config, log, answer) = (config.clone(), log.clone(), answer.clone());
                std::thread::spawn(move || {
                    let tls = ServerConnection::new(config).unwrap();
                    let mut stream = BufReader::new(StreamOwned::new(tls, socket));
                    let (mut first, mut length) = (String::new(), 0);
                    if stream.read_line(&mut first).unwrap_or(0) == 0 {
                        return;
                    }
                    loop {
                        let mut line = String::new();
                        if stream.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                            break;
                        }
                        if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                            length = n.trim().parse().unwrap();
                        }
                    }
                    let mut body = vec![0; length];
                    if stream.read_exact(&mut body).is_err() {
                        return;
                    }
                    let body: Value = serde_json::from_slice(&body).unwrap_or_default();
                    let answer = if first.contains("login-request") {
                        json!({"success": true,
                            "data": {"token": "t", "masterToken": "m"}})
                    } else if first.contains("query-request") {
                        let sql = body["sqlText"].as_str().unwrap_or_default().to_string();
                        let id = {
                            let mut log = log.lock().unwrap();
                            log.push(sql.clone());
                            log.len()
                        };
                        reply(&sql, id, &*answer)
                    } else {
                        json!({"success": true})
                    };
                    let text = answer.to_string();
                    let stream = stream.get_mut();
                    let _ = write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\
                         Content-Length: {}\r\nConnection: close\r\n\r\n{text}",
                        text.len()
                    );
                    stream.conn.send_close_notify();
                    let _ = stream.flush();
                });
            }
        });
        Server {
            s3: crate::s3_stand_in::stand_in().0,
            dir,
            port,
            statements,
        }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn write(&self, name: &str, text: &str) {
        std::fs::write(self.path(name), text).unwrap();
    }

    /// Runs `hoppin` in the server's folder, signed in to this stand-in.
    fn hoppin(&self, args: &[&str]) -> (Option<i32>, String) {
        let out: Output = Command::new(env!("CARGO_BIN_EXE_hoppin"))
            .env("HOPPIN_SNOWFLAKE_PUSHDOWN", "1")
            .env("HOPPIN_SNOWFLAKE_AGGREGATE_PUSHDOWN", "1")
            .current_dir(self.dir.path())
            .args(args)
            .env("SSL_CERT_FILE", self.path("ca.pem"))
            .env("AWS_ENDPOINT_URL", &self.s3)
            .env("AWS_ALLOW_HTTP", "true")
            .env("AWS_ACCESS_KEY_ID", "k")
            .env("AWS_SECRET_ACCESS_KEY", "s")
            .env("AWS_REGION", "us-east-1")
            .env("NO_PROXY", "localhost,127.0.0.1")
            .env("HOPPIN_SNOWFLAKE_ACCOUNT", "acct")
            .env("HOPPIN_SNOWFLAKE_USER", "someone")
            .env("HOPPIN_SNOWFLAKE_PASSWORD", "secret")
            .env("HOPPIN_SNOWFLAKE_HOST", format!("localhost:{}", self.port))
            .env_remove("HTTPS_PROXY")
            .env_remove("https_proxy")
            .env_remove("ALL_PROXY")
            .env_remove("all_proxy")
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned()
            + &String::from_utf8_lossy(&out.stderr);
        (out.status.code(), text)
    }

    fn statements(&self) -> Vec<String> {
        self.statements.lock().unwrap().clone()
    }
}

fn table(columns: &[(&'static str, &'static str)], rows: Value) -> Result<Table, String> {
    Ok(Table {
        columns: columns.to_vec(),
        rows: serde_json::from_value(rows).unwrap(),
    })
}

/// A warehouse with a table `id NUMBER, ym VARCHAR` that does what it is told.
fn ordinary(sql: &str) -> Result<Table, String> {
    let text = |rows: Value| table(&[("A", "text")], rows);
    let number = |n: i64| table(&[("N", "fixed")], json!([[n.to_string()]]));
    if sql.contains("NOSUCH") {
        Err("object does not exist".into())
    } else if sql.contains("OBJECT_CONSTRUCT_KEEP_NULL('name'") {
        let id = json!({"name": "id", "type": "NUMBER", "precision": 38, "scale": 0,
            "length": null, "nullable": "YES"});
        let ym = json!({"name": "ym", "type": "TEXT", "precision": null, "scale": null,
            "length": 16_777_216, "nullable": "YES"});
        text(json!([[id.to_string()], [ym.to_string()]]))
    } else if sql.contains("CURRENT_ACCOUNT()") {
        let info = json!({"account": "a", "user": "u", "role": "r", "warehouse": "w",
            "database": "d", "schema": null});
        text(json!([[info.to_string()]]))
    } else if sql.contains("OBJECT_CONSTRUCT('n'") {
        let id = json!({"n": "id", "t": "NUMBER", "p": 38, "s": 0});
        let ym = json!({"n": "ym", "t": "TEXT", "p": null, "s": null});
        text(json!([[id.to_string()], [ym.to_string()]]))
    } else if sql.starts_with("DESCRIBE STAGE") {
        text(json!([["s3://b"]]))
    } else if sql.contains("SELECT fingerprint") {
        number(0)
    } else if sql.contains("ARRAY_CONSTRUCT(COLUMN_NAME") {
        text(json!([["[\"id\",\"NUMBER\"]"], ["[\"ym\",\"TEXT\"]"]]))
    } else if sql.starts_with("SELECT TABLE_TYPE") {
        text(json!([["BASE TABLE"]]))
    } else if sql.starts_with("DESCRIBE TABLE") {
        text(json!([
            ["[\"id\",\"NUMBER(38,0)\"]"],
            ["[\"ym\",\"VARCHAR(16777216)\"]"]
        ]))
    } else if sql.starts_with("SELECT * FROM") {
        table(
            &[("id", "fixed"), ("ym", "text")],
            json!([["1", "x"], ["2", "y"]]),
        )
    } else if sql.starts_with("SHOW PRIMARY KEYS") {
        text(json!([["id"]]))
    } else if sql.contains("COLUMN_NAME") {
        text(json!([["id"], ["ym"]]))
    } else if sql.starts_with("SELECT COUNT") && sql.contains(" NOT ") {
        number(0)
    } else if sql.starts_with("SELECT COUNT") {
        number(2)
    } else if sql.starts_with("SELECT CAST(") {
        number(3)
    } else if sql.starts_with("SELECT (SELECT") {
        number(0)
    } else if sql.starts_with("SELECT IFF") {
        number(0)
    } else {
        text(json!([["ok"]]))
    }
}

const LOAD: [&str; 12] = [
    "replace",
    "--table",
    "DB.S.T",
    "--month-column",
    "ym",
    "--columns",
    "id,ym",
    "--period",
    "202611",
    "--execute",
    "--job",
    "nightly",
];

fn load(server: &Server, extra: &[&str]) -> (Option<i32>, String) {
    let mut args = LOAD.to_vec();
    args.extend_from_slice(extra);
    server.hoppin(&args)
}

/// A period replace, from the files to the history table.
#[test]
fn replace_runs_against_the_warehouse() {
    let server = Server::start(Arc::new(ordinary));
    server.write("s_202611.csv", "id,ym\n1,202611\n2,202611\n");
    server.write("bad_202611.csv", "id,ym\nx,202611\n");
    for (extra, code, says) in [
        (&["s_202611.csv"][..], 0, "2 rows"),
        (
            &[
                "--sum-columns",
                "id",
                "--max-change",
                "10",
                "--profile",
                "--profile-output",
                "p.json",
                "s_202611.csv",
            ],
            0,
            "old \u{2192} new",
        ),
        (&["--skip-unchanged", "s_202611.csv"], 0, "2 rows"),
        (
            &["--decimal", "comma", "--sum-columns", "id", "s_202611.csv"],
            0,
            "2 rows",
        ),
        (
            &[
                "--stage",
                "@DB.S.ST",
                "--stage-url",
                "s3://b",
                "s_202611.csv",
            ],
            0,
            "2 rows",
        ),
        (&["bad_202611.csv"], 1, "is not a number"),
        (
            &["--existing-work-table", "DB.S.W", "s_202611.csv"],
            1,
            "work table must be empty",
        ),
        (
            &["--add-column", "ym2=file", "s_202611.csv"],
            1,
            "not found in table",
        ),
    ] {
        let mut args = LOAD.to_vec();
        args.extend_from_slice(extra);
        let (got, out) = server.hoppin(&args);
        assert_eq!(got, Some(code), "{extra:?}\n{out}");
        assert!(out.contains(says), "{extra:?}\n{out}");
    }
    assert!(server.path("p.json").is_file());
    let sent = server.statements();
    assert!(sent.iter().any(|s| s.starts_with("BEGIN")), "{sent:#?}");
    assert!(sent.iter().any(|s| s == "ROLLBACK"), "{sent:#?}");
}

#[test]
fn check_schema_and_copy_commands() {
    let server = Server::start(Arc::new(ordinary));
    let check = [
        "snowflake-check",
        "--table",
        "DB.S.T",
        "--stage",
        "@DB.S.ST",
        "--stage-url",
        "s3://b/f",
    ];
    let schema = [
        "snowflake-schema",
        "--table",
        "DB.S.T",
        "--column",
        "id=NUMBER",
    ];
    let copy = [
        "snowflake-copy",
        "--table",
        "DB.S.T",
        "--stage",
        "@DB.S.ST",
        "--format",
        "csv",
        "--file",
        "a.csv",
    ];
    for (args, code, says) in [
        (check.to_vec(), 1, "expected s3://b"),
        (schema.to_vec(), 0, "No schema changes needed"),
        (
            [&schema[..], &["--execute"]].concat(),
            0,
            "No schema changes needed",
        ),
        (copy.to_vec(), 0, "PURGE = FALSE"),
        ([&copy[..], &["--execute"]].concat(), 0, "ok"),
        ([&copy[..], &["--validate", "--execute"]].concat(), 1, "ok"),
        (
            vec![
                "db",
                "export",
                "--url",
                "snowflake://",
                "--table",
                "DB.S.T",
                "--output",
                "e.csv",
            ],
            0,
            "rows",
        ),
    ] {
        let (got, out) = server.hoppin(&args);
        assert_eq!(got, Some(code), "{args:?}\n{out}");
        assert!(out.contains(says), "{args:?}\n{out}");
    }
    let sent = server.statements();
    assert!(
        sent.iter().any(|s| s.contains("VALIDATION_MODE")),
        "{sent:#?}"
    );
}

/// Steps and actions that reach the warehouse from `hoppin run`.
#[test]
fn pipelines_and_workflows_run_against_the_warehouse() {
    let server = Server::start(Arc::new(one_row));
    let input = "[[steps]]\nname = \"in\"\ntype = \"db-input\"\nurl = \"snowflake://\"\ntable = \"DB.S.T\"\n";
    let grid = "[[steps]]\nname = \"g\"\ntype = \"data-grid\"\ncolumns = [\"id\", \"ym\"]\nrows = [[\"1\", \"x\"]]\n";
    let out = |table: &str, extra: &str| {
        format!(
            "[[steps]]\nname = \"out\"\ntype = \"db-output\"\nurl = \"snowflake://\"\ntable = \"{table}\"\n{extra}\n"
        )
    };
    let csv = "[[steps]]\nname = \"c\"\ntype = \"csv-output\"\nfile = \"o.csv\"\n";
    let to_t = |extra: &str| format!("{grid}{}", out("DB.S.T", extra));
    let warehouse = |operation: &str| {
        format!(
            "name = \"w\"\n[[actions]]\nname = \"a\"\ntype = \"snowflake-warehouse\"\nwarehouse = \"W\"\n{operation}\n"
        )
    };
    let cases = [
        (format!("{input}{}", out("DB.S.U", "")), 0, "projection executed in Snowflake"),
        (
            format!("{input}[[steps]]\nname = \"by\"\ntype = \"group-by\"\ngroup = [\"ym\"]\naggregates = {{ id = \"sum(id)\" }}\n{}", out("DB.S.U", "")),
            0,
            "DB.S.U",
        ),
        (to_t("mode = \"upsert\"\nkeys = [\"id\"]"), 0, "1 written"),
        (to_t("mode = \"update\"\nkeys = [\"id\"]\nupdate = [\"ym\"]"), 1, "no matching key"),
        (to_t("mode = \"delete\"\nkeys = [\"id\"]"), 0, "1 written"),
        (to_t("mode = \"insert-new\"\nkeys = [\"id\"]"), 0, "1 written"),
        (to_t("truncate = true\nmin-rows = 1"), 0, "1 written"),
        (to_t("truncate = true\nmin-rows = 9"), 1, "at least 9 rows"),
        (to_t("replace-by = [\"ym\"]"), 0, "1 written"),
        (to_t("work-table = \"DB.S.W\""), 0, "1 written"),
        (to_t("stage = \"@DB.S.ST\"\nstage-url = \"s3://b\""), 0, "1 written"),
        (format!("{grid}{}", out("DB.S.NOSUCH", "")), 1, "object does not exist"),
        (
            format!("{grid}[[steps]]\nname = \"l\"\ntype = \"db-lookup\"\nurl = \"snowflake://\"\ntable = \"DB.S.T\"\nkeys = {{ id = \"id\" }}\nvalues = {{ ym = \"found\" }}\n{csv}"),
            1,
            "no row would match",
        ),
        (
            format!("{grid}[[steps]]\nname = \"q\"\ntype = \"db-query\"\nurl = \"snowflake://\"\nquery = \"DELETE FROM t WHERE id = ?\"\nexecute = true\nparams = [\"id\"]\n{csv}"),
            0,
            "1 written",
        ),
        (format!("{input}incremental = \"id\"\n{csv}"), 0, "o.csv"),
        (warehouse("operation = \"resume\""), 0, "resume W"),
        (warehouse("operation = \"suspend\""), 0, "suspend W"),
        (warehouse("operation = \"resize\"\nsize = \"XSMALL\""), 0, "resize W"),
        (warehouse("operation = \"status\""), 0, "success"),
        (
            "name = \"w\"\n[[actions]]\nname = \"a\"\ntype = \"sql\"\nurl = \"snowflake://\"\nsql = \"DELETE FROM t\"\n[[actions]]\nname = \"c\"\ntype = \"check-db\"\nurls = [\"snowflake://\"]\n[[actions]]\nname = \"n\"\ntype = \"row-count\"\nurl = \"snowflake://\"\ntable = \"DB.S.T\"\nis = \"greater\"\nto = 0\n[[hops]]\nfrom = \"a\"\nto = \"c\"\n[[hops]]\nfrom = \"c\"\nto = \"n\"\n".to_string(),
            0,
            "3 actions",
        ),
    ];
    for (toml, code, says) in cases {
        server.write("p.toml", &toml);
        let (got, out) = server.hoppin(&["run", "p.toml"]);
        assert_eq!(got, Some(code), "{toml}\n{out}");
        assert!(out.contains(says), "{toml}\n{out}");
    }
}

/// A COPY is answered with its report: two rows from `a.csv`.
#[test]
fn guarded_copies_commit_or_roll_back() {
    let server = Server::start(Arc::new(|sql| {
        if sql.starts_with("COPY") && !sql.contains("NOSUCH") {
            table(
                &[
                    ("file", "text"),
                    ("status", "text"),
                    ("rows_parsed", "fixed"),
                    ("rows_loaded", "fixed"),
                    ("errors_seen", "fixed"),
                ],
                json!([["a.csv", "LOADED", "2", "2", "0"]]),
            )
        } else {
            ordinary(sql)
        }
    }));
    let copy = |table: &str, extra: &[&str]| {
        let mut args = vec![
            "snowflake-copy",
            "--table",
            table,
            "--stage",
            "@DB.S.ST",
            "--format",
            "csv",
            "--file",
            "a.csv",
            "--execute",
        ];
        args.extend_from_slice(extra);
        server.hoppin(&args)
    };
    for (table, extra, code, says) in [
        ("DB.S.T", &["--json"][..], 0, "\"status\":\"loaded\""),
        (
            "DB.S.T",
            &["--min-rows", "1", "--json"],
            0,
            "\"committed\":true",
        ),
        ("DB.S.T", &["--expected-rows", "a.csv=2"], 0, "loaded"),
        (
            "DB.S.T",
            &["--expected-rows", "a.csv=3", "--json"],
            1,
            "\"committed\":false",
        ),
        ("DB.S.T", &["--min-rows", "9"], 1, "a.csv"),
        ("DB.S.NOSUCH", &["--json"], 1, "\"status\":\"error\""),
        (
            "DB.S.NOSUCH",
            &["--min-rows", "1"],
            1,
            "object does not exist",
        ),
        (
            "DB.S.T",
            &["--expected-rows", "b.csv=1"],
            1,
            "not specified by --file",
        ),
        (
            "DB.S.T",
            &["--expected-rows", "a.csv=0"],
            1,
            "positive integer",
        ),
    ] {
        let (got, out) = copy(table, extra);
        assert_eq!(got, Some(code), "{extra:?}\n{out}");
        assert!(out.contains(says), "{extra:?}\n{out}");
    }
    let sent = server.statements();
    assert!(sent.iter().any(|s| s == "COMMIT"), "{sent:#?}");
    assert!(sent.iter().any(|s| s == "ROLLBACK"), "{sent:#?}");
}

/// The options that change what is read, and a load that is already there.
#[test]
fn replace_options_and_an_unchanged_load() {
    let server = Server::start(Arc::new(|sql| {
        if sql.contains("SELECT fingerprint") {
            table(&[("N", "fixed")], json!([["1"]]))
        } else {
            ordinary(sql)
        }
    }));
    server.write("s_202611.csv", "id,ym\n1,202611\n2,202611\nx,total\n");
    server.write("s_202611.dat", "id,ym\n");
    for (extra, code, says) in [
        (
            &["--skip-unchanged", "s_202611.csv"][..],
            0,
            "unchanged since the last load",
        ),
        (&["--skip-rows", "ym=total", "s_202611.csv"], 0, "2 rows"),
        (&["s_202611.dat"], 1, "not a file type"),
    ] {
        let mut args = LOAD.to_vec();
        args.extend_from_slice(extra);
        let (got, out) = server.hoppin(&args);
        assert_eq!(got, Some(code), "{extra:?}\n{out}");
        assert!(out.contains(says), "{extra:?}\n{out}");
    }
    let mut dry = LOAD.to_vec();
    dry.retain(|a| *a != "--execute");
    dry.push("s_202611.csv");
    let (got, out) = server.hoppin(&dry);
    assert_eq!(got, Some(0), "{out}");
    assert!(out.contains("dry run"), "{out}");
}

/// Staged files replace exactly the tuples their manifest names.
#[test]
fn a_staged_replacement_checks_every_count() {
    let whole = std::sync::atomic::AtomicUsize::new(0);
    let server = Server::start(Arc::new(move |sql| {
        let number = |n: i64| table(&[("N", "fixed")], json!([[n.to_string()]]));
        if sql.starts_with("LIST") {
            table(&[("size", "text")], json!([["10"]]))
        } else if sql.starts_with("SELECT t.$1") {
            table(
                &[("A", "text"), ("B", "text"), ("C", "text")],
                json!([["id", "ym", null]]),
            )
        } else if sql.contains("CURRENT_TRANSACTION") {
            number(7)
        } else if sql.starts_with("COPY") {
            table(
                &[
                    ("file", "text"),
                    ("status", "text"),
                    ("rows_parsed", "fixed"),
                    ("rows_loaded", "fixed"),
                    ("errors_seen", "fixed"),
                ],
                json!([["a.csv", "LOADED", "1", "1", "0"]]),
            )
        } else if sql.starts_with("SELECT COUNT") && !sql.contains("WHERE") {
            // The work table is empty before the COPY and holds one row after.
            number(i64::from(
                whole.fetch_add(1, std::sync::atomic::Ordering::SeqCst) > 0,
            ))
        } else if sql.starts_with("SELECT COUNT") {
            number(1)
        } else {
            ordinary(sql)
        }
    }));
    server.write(
        "m.toml",
        "target = \"DB.S.T\"\nstage = \"@DB.S.ST/run1\"\nrun-id = \"run1\"\n\
         header-format = \"DB.S.F\"\ncolumns = [\"id\", \"ym\"]\nscope-columns = [\"ym\"]\n\
         scopes = [[\"202611\"]]\nfiles = [{ name = \"a.csv\", rows = 1 }]\n\
         normalize-set = '\"ym\" = TRIM(\"ym\")'\n",
    );
    server.write(
        "w.toml",
        "name = \"w\"\n[[actions]]\nname = \"a\"\ntype = \"snowflake-replace-staged\"\nfile = \"m.toml\"\n",
    );
    let (code, out) = server.hoppin(&["run", "w.toml"]);
    assert_eq!(code, Some(0), "{out}");
    assert!(out.contains("a.csv: 1 rows"), "{out}");
    let sent = server.statements();
    assert!(
        sent.iter().any(|s| s.starts_with("DELETE FROM \"DB\"")),
        "{sent:#?}"
    );
    assert_eq!(sent.last().map(String::as_str), Some("COMMIT"), "{sent:#?}");
    // A second run finds the work table already holding rows and changes nothing.
    let (code, out) = server.hoppin(&["run", "w.toml"]);
    assert_eq!(code, Some(1), "{out}");
    assert!(out.contains("work table must be empty"), "{out}");
}

/// The same warehouse for a load of one row.
fn one_row(sql: &str) -> Result<Table, String> {
    let number = |n: i64| table(&[("N", "fixed")], json!([[n.to_string()]]));
    if sql.contains("NOSUCH") || sql.contains("OBJECT_CONSTRUCT") || sql.contains("ARRAY_CONSTRUCT")
    {
        ordinary(sql)
    } else if sql.contains("HAVING")
        || sql.contains("IS NULL")
        || sql.ends_with("\"DB\".\"S\".\"W\"")
    {
        number(0)
    } else if sql.starts_with("SELECT COUNT")
        || sql.starts_with("INSERT")
        || sql.starts_with("COPY")
    {
        number(1)
    } else {
        ordinary(sql)
    }
}
