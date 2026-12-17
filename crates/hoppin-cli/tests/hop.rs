//! `hoppin hop analyze` on the sample Hop project in `fixtures/hop`.

use std::path::PathBuf;
use std::process::Command;

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/hop/sales-project")
}

fn hoppin(args: &[&str]) -> (bool, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .args(args)
        .output()
        .unwrap();
    (
        out.status.success(),
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

#[test]
fn analyze_text() {
    let dir = fixture();
    let (ok, out, err) = hoppin(&["hop", "analyze", dir.to_str().unwrap()]);
    assert!(ok, "{err}");
    assert!(out.contains("Pipelines            2"), "{out}");
    assert!(out.contains("with a Hoppin equivalent  8 (80.0%)"), "{out}");
    assert!(
        out.contains("pipelines/01-load-sales.hpl  [ready after Phase 1]"),
        "{out}"
    );
    assert!(
        out.contains("Phase 3: 商品マスター照合 (MergeJoin), 月次集計 (GroupBy)"),
        "{out}"
    );
    assert!(out.contains("connection \"legacy\" (ORACLE)"), "{out}");
    assert!(
        out.contains("03-inventory.hpl, which does not exist"),
        "{out}"
    );
    assert!(out.contains("${OUTPUT_DIR}"), "{out}");
}

#[test]
fn analyze_json_and_env_file() {
    let dir = fixture();
    let env = std::env::temp_dir().join(format!("hoppin-hop-env-{}.json", std::process::id()));
    std::fs::write(
        &env,
        r#"{"variables":[{"name":"OUTPUT_DIR","value":"/out"}]}"#,
    )
    .unwrap();
    let (ok, out, err) = hoppin(&[
        "hop",
        "analyze",
        "--json",
        "--env",
        env.to_str().unwrap(),
        dir.join("pipelines/02-monthly-summary.hpl")
            .to_str()
            .unwrap(),
    ]);
    let _ = std::fs::remove_file(&env);
    assert!(ok, "{err}");
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["summary"]["pipelines"], 1);
    assert_eq!(v["files"][0]["ready_after"], 5);
    assert_eq!(
        v["files"][0]["warnings"].as_array().unwrap().len(),
        0,
        "{out}"
    );
    assert_eq!(v["project"]["has_config"], true);
}

#[test]
fn friendly_errors() {
    let (ok, _, err) = hoppin(&["hop", "analyze"]);
    assert!(
        !ok && err.contains("hoppin hop analyze ./hop-project"),
        "{err}"
    );
    let (ok, _, err) = hoppin(&["hop", "analyze", "/no/such/folder"]);
    assert!(!ok && err.contains("does not exist"), "{err}");
    let (ok, _, err) = hoppin(&["hop", "compare", "x.hpl"]);
    assert!(!ok && err.contains("not available yet"), "{err}");
    let (ok, out, _) = hoppin(&["hop", "--help"]);
    assert!(ok && out.contains("hoppin hop analyze"));
}

fn temp_copy(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hoppin-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/hop/convert");
    for e in std::fs::read_dir(src).unwrap() {
        let e = e.unwrap();
        std::fs::copy(e.path(), dir.join(e.file_name())).unwrap();
    }
    dir
}

#[test]
fn import_then_run() {
    let dir = temp_copy("import");
    let hpl = dir.join("売上変換.hpl");
    let (ok, out, err) = hoppin(&["hop", "import", hpl.to_str().unwrap()]);
    assert!(ok, "{err}");
    assert!(out.contains("(6 steps)"), "{out}");
    let toml = dir.join("売上変換.hoppin.toml");
    let text = std::fs::read_to_string(&toml).unwrap();
    assert!(
        text.contains(r#"condition = '(金額 >= 0) and (区分 in ("通常", "返品"))'"#),
        "{text}"
    );
    assert!(text.contains(r#"file = "out/売上_${YM}.csv""#), "{text}");

    // A second import keeps the file unless --force.
    let (ok, _, err) = hoppin(&["hop", "import", hpl.to_str().unwrap()]);
    assert!(!ok && err.contains("--force"), "{err}");

    let (ok, out, err) = hoppin(&["run", "--check", toml.to_str().unwrap()]);
    assert!(ok, "{err}");
    assert!(
        out.contains(
            "取込区分 (constant): SALES_NO string, AMOUNT string, 区分 string, 取込区分 string"
        ),
        "{out}"
    );
    assert!(!dir.join("out").exists());

    let out_csv = dir.join("out/売上_202611.csv");
    let res = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .args(["run", toml.to_str().unwrap()])
        .output()
        .unwrap();
    let stdout = String::from_utf8(res.stdout).unwrap();
    let stderr = String::from_utf8(res.stderr).unwrap();
    assert_eq!(res.status.code(), Some(2), "{stdout}{stderr}");
    assert!(
        stdout.contains("6 rows read, 2 written, 3 left out by filters, 1 rejected"),
        "{stdout}"
    );
    assert!(
        stderr.contains("row 6: column `金額` is `abc`, not a number"),
        "{stderr}"
    );
    assert_eq!(
        std::fs::read_to_string(&out_csv).unwrap(),
        "SALES_NO,AMOUNT,区分,取込区分\nS-0001,\"12,000\",通常,月次\nS-0006,1980,通常,月次\n"
    );

    let (ok, _, err) = hoppin(&["run", "--param", "YM=202612", toml.to_str().unwrap()]);
    assert!(
        !ok && err.contains("売上_202612.csv: the file does not exist"),
        "{err}"
    );
    let (ok, _, err) = hoppin(&["run", "--param", "ym=1", toml.to_str().unwrap()]);
    assert!(
        !ok && err.contains("unknown parameter ym (did you mean YM?)"),
        "{err}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn import_explains_what_is_missing() {
    let dir = fixture();
    let (ok, _, err) = hoppin(&[
        "hop",
        "import",
        dir.join("pipelines/02-monthly-summary.hpl")
            .to_str()
            .unwrap(),
    ]);
    assert!(!ok, "{err}");
    assert!(
        err.contains("need the graph engine (roadmap Phase 2)"),
        "{err}"
    );
    let (ok, _, err) = hoppin(&["hop", "import", dir.join("main.hwf").to_str().unwrap()]);
    assert!(
        !ok && err.contains("workflow engine (roadmap Phase 4)"),
        "{err}"
    );
}

/// TableOutput / TableInput through a SQLite connection of the project.
#[test]
fn import_database_steps() {
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/hop/db-project");
    let dir = std::env::temp_dir().join(format!("hoppin-hop-db-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    copy_dir(&src, &dir);
    let url = format!("sqlite://{}?mode=rwc", dir.join("sales.db").display());
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let mut db = hoppin_db::Db::connect(&url).await.unwrap();
            db.execute("CREATE TABLE sales (sales_no TEXT, amount INTEGER)")
                .await
                .unwrap();
            db.execute("INSERT INTO sales VALUES ('OLD', 1)")
                .await
                .unwrap();
        });
    let p = |n: &str| dir.join(n).to_str().unwrap().to_string();

    let (ok, _, err) = hoppin(&["hop", "import", &p("売上登録.hpl")]);
    assert!(ok, "{err}");
    let text = std::fs::read_to_string(dir.join("売上登録.hoppin.toml")).unwrap();
    assert!(
        text.contains(r#"LOCAL_URL = "sqlite://${DB_FILE}""#),
        "{text}"
    );
    assert!(
        text.contains(r#"DB_FILE = "${PROJECT_HOME}/sales.db""#),
        "{text}"
    );
    assert!(text.contains("truncate = true"), "{text}");
    let (ok, out, err) = hoppin(&["run", &p("売上登録.hoppin.toml")]);
    assert!(ok, "{out}{err}");
    assert!(out.contains("3 rows read, 3 written"), "{out}");

    let (ok, _, err) = hoppin(&["hop", "import", &p("売上抽出.hpl")]);
    assert!(ok, "{err}");
    let (ok, out, err) = hoppin(&["run", "--param", "MIN=1", &p("売上抽出.hoppin.toml")]);
    assert!(ok, "{out}{err}");
    // OLD was removed by the truncate; ▲300 was loaded as -300.
    assert_eq!(
        std::fs::read_to_string(dir.join("out/抽出.csv")).unwrap(),
        "sales_no,amount\nS-0001,12000\nS-0003,1980\n"
    );

    // An encrypted password stays out of the file.
    let (ok, out, err) = hoppin(&["hop", "import", &p("本番抽出.hpl")]);
    assert!(ok, "{err}");
    assert!(out.contains("set DWH_URL with the password"), "{out}");
    let text = std::fs::read_to_string(dir.join("本番抽出.hoppin.toml")).unwrap();
    assert!(
        text.contains(r#"DWH_URL = "postgres://etl@db.example.internal:5432/dwh""#),
        "{text}"
    );
    assert!(!text.contains("Encrypted"), "{text}");

    let (ok, _, err) = hoppin(&["hop", "import", &p("旧システム.hpl")]);
    assert!(
        !ok && err.contains("connection `legacy` is ORACLE"),
        "{err}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

fn copy_dir(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        if e.file_type().unwrap().is_dir() {
            copy_dir(&e.path(), &to.join(e.file_name()));
        } else {
            std::fs::copy(e.path(), to.join(e.file_name())).unwrap();
        }
    }
}
