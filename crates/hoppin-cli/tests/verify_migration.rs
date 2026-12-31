use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::process::Command;

#[test]
fn equal_row_counts_with_different_values_fail_the_verification() {
    let dir = tempfile::tempdir().unwrap();
    let write = |name: &str, text: &str| std::fs::write(dir.path().join(name), text).unwrap();
    let record = json!({"exit_code": 0, "report": {
        "ok": true, "kind": "pipeline", "status": "success",
        "rows_read": 1, "rows_written": 1, "rows_left_out": 0, "rows_rejected": 0, "steps": []
    }})
    .to_string();
    write("before.json", &record);
    write("after.json", &record);
    write("before.csv", "id,city\n1,東京\n");
    write("after.csv", "id,city\n1,京都\n");
    write(
        "checks.toml",
        "[runs]\nbefore = \"before.json\"\nafter = \"after.json\"\n\
         [[csv]]\nbefore = \"before.csv\"\nafter = \"after.csv\"\noptions = [\"--key\", \"id\"]\n",
    );
    let run = |file: &str| {
        Command::new(env!("CARGO_BIN_EXE_hoppin"))
            .args(["verify-migration", "--json"])
            .arg(dir.path().join(file))
            .output()
            .unwrap()
    };
    let out = run("checks.toml");
    assert_eq!(
        out.status.code(),
        Some(2),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(!text.contains("京都"), "{text}");
    let report: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(report["checks"][0]["verdict"], "passed");
    assert_eq!(report["checks"][1]["verdict"], "different");

    write("after.csv", "id,city\n1,東京\n");
    assert_eq!(run("checks.toml").status.code(), Some(0));

    write(
        "none.toml",
        "[runs]\nbefore = \"before.json\"\nafter = \"after.json\"\n",
    );
    assert_eq!(run("none.toml").status.code(), Some(1));
}

#[test]
fn database_outputs_are_compared_by_key() {
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.path().join("t.db").display());
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let sql = |statement: &str| {
        rt.block_on(async {
            let mut db = hoppin_db::Db::connect(&url).await.unwrap();
            db.query_text(statement).await.unwrap();
        })
    };
    sql("CREATE TABLE old (id INTEGER, city TEXT)");
    sql("CREATE TABLE new (id INTEGER, city TEXT)");
    sql("INSERT INTO old VALUES (1, '東京'), (2, NULL)");
    sql("INSERT INTO new VALUES (2, NULL), (1, '東京')");
    let record = json!({"exit_code": 0, "report": {
        "ok": true, "kind": "pipeline", "status": "success",
        "rows_read": 2, "rows_written": 2, "rows_left_out": 0, "rows_rejected": 0, "steps": []
    }})
    .to_string();
    std::fs::write(dir.path().join("run.json"), record).unwrap();
    std::fs::write(
        dir.path().join("checks.toml"),
        "[runs]\nbefore = \"run.json\"\nafter = \"run.json\"\n\
         [[db]]\nkey = [\"id\"]\n\
         before = { url = \"sqlite://t.db\", table = \"old\" }\n\
         after = { url = \"sqlite://t.db\", query = \"SELECT id, city FROM new\" }\n",
    )
    .unwrap();
    let run = || {
        let out = Command::new(env!("CARGO_BIN_EXE_hoppin"))
            .args(["verify-migration", "--json"])
            .arg(dir.path().join("checks.toml"))
            .output()
            .unwrap();
        (
            out.status.code(),
            String::from_utf8(out.stdout).unwrap(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    };
    let (code, out, err) = run();
    assert_eq!(code, Some(0), "{out}{err}");
    // NULL and an empty string are different values.
    sql("UPDATE new SET city = '' WHERE id = 2");
    let (code, out, err) = run();
    assert_eq!(code, Some(2), "{out}{err}");
    assert!(!out.contains("東京"), "{out}");
    sql("DROP TABLE new");
    let (code, out, err) = run();
    assert_eq!(code, Some(1), "{out}{err}");
}

#[test]
fn workbooks_are_compared_cell_by_cell() {
    let dir = tempfile::tempdir().unwrap();
    let book = |name: &str, rows: &str| {
        let def = dir.path().join(format!("{name}.toml"));
        std::fs::write(
            &def,
            format!(
                "[[steps]]\nname = \"g\"\ntype = \"data-grid\"\ncolumns = [\"city\", \"n\"]\nrows = {rows}\n\n\
                 [[steps]]\nname = \"o\"\ntype = \"excel-output\"\nfile = '{}'\n",
                dir.path().join(format!("{name}.xlsx")).display()
            ),
        )
        .unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_hoppin"))
            .arg("run")
            .arg(&def)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    book("old", r#"[["東京", "1"], ["大阪", "2"]]"#);
    book("same", r#"[["東京", "1"], ["大阪", "2"]]"#);
    book(
        "changed",
        r#"[["京都", "1"], ["大阪", "2"], ["天津", "3"]]"#,
    );
    let record = json!({"exit_code": 0, "report": {
        "ok": true, "kind": "pipeline", "status": "success",
        "rows_read": 2, "rows_written": 2, "rows_left_out": 0, "rows_rejected": 0, "steps": []
    }})
    .to_string();
    std::fs::write(dir.path().join("run.json"), record).unwrap();
    let verify = |after: &str| {
        std::fs::write(
            dir.path().join("checks.toml"),
            format!(
                "[runs]\nbefore = \"run.json\"\nafter = \"run.json\"\n\
                 [[excel]]\nbefore = \"old.xlsx\"\nafter = \"{after}\"\n"
            ),
        )
        .unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_hoppin"))
            .args(["verify-migration", "--json"])
            .arg(dir.path().join("checks.toml"))
            .output()
            .unwrap();
        (out.status.code(), String::from_utf8(out.stdout).unwrap())
    };
    let (code, out) = verify("same.xlsx");
    assert_eq!(code, Some(0), "{out}");
    let (code, out) = verify("changed.xlsx");
    assert_eq!(code, Some(2), "{out}");
    assert!(!out.contains("京都"), "{out}");
    let report: Value = serde_json::from_str(&out).unwrap();
    // One changed cell and the two cells of the added row.
    assert_eq!(report["checks"][1]["report"]["different_cells"], 3, "{out}");
    assert_eq!(verify("none.xlsx").0, Some(1));
}

#[test]
fn the_report_keeps_counts_and_digests_but_no_value() {
    let dir = tempfile::tempdir().unwrap();
    let write = |name: &str, text: &str| std::fs::write(dir.path().join(name), text).unwrap();
    let record = json!({"exit_code": 0, "report": {
        "ok": true, "kind": "pipeline", "status": "success",
        "rows_read": 2, "rows_written": 2, "rows_left_out": 0, "rows_rejected": 0, "steps": []
    }})
    .to_string();
    write("before.json", &record);
    write("after.json", &record);
    write("before.csv", "id,city\n1,東京\n2,大阪\n");
    write("after.csv", "id,city\n1,京都\n2,大阪\n");
    write(
        "checks.toml",
        "[runs]\nbefore = \"before.json\"\nafter = \"after.json\"\n\
         [[csv]]\nbefore = \"before.csv\"\nafter = \"after.csv\"\noptions = [\"--key\", \"id\"]\n",
    );
    let run = |report: &str| {
        Command::new(env!("CARGO_BIN_EXE_hoppin"))
            .args(["verify-migration", "--report", report, "checks.toml"])
            .current_dir(dir.path())
            .output()
            .unwrap()
    };
    assert_eq!(run("report.md").status.code(), Some(2));
    let report = std::fs::read_to_string(dir.path().join("report.md")).unwrap();
    assert!(report.contains("Verdict: **different**"), "{report}");
    let row = "| csv[0] | before.csv | after.csv | different | 2 | 2 | 1 |";
    assert!(report.contains(row), "{report}");
    // The SHA-256 of before.csv as written above.
    let digest = Sha256::digest("id,city\n1,東京\n2,大阪\n".as_bytes());
    let digest: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    assert!(report.contains(&digest), "{report}");
    assert!(
        !report.contains("京都") && !report.contains("東京"),
        "{report}"
    );

    // The report does not replace what it compares.
    let out = run("before.csv");
    assert_eq!(out.status.code(), Some(1));
    let kept = std::fs::read_to_string(dir.path().join("before.csv")).unwrap();
    assert!(kept.contains("東京"));
}
