//! `hoppin hop analyze` on the sample Hop project in `fixtures/hop`.

mod common;

use common::hoppin_ok as hoppin;

use std::path::PathBuf;
use std::process::Command;

// These transform checks compare records independently of the platform separator.
fn read_csv(path: impl AsRef<std::path::Path>) -> String {
    std::fs::read_to_string(path).unwrap().replace("\r\n", "\n")
}

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/hop/sales-project")
}

#[test]
fn analyze_text() {
    let dir = fixture();
    let (ok, out, err) = hoppin(&["hop", "analyze", dir.to_str().unwrap()]);
    assert!(ok, "{err}");
    assert!(out.contains("Pipelines            2"), "{out}");
    assert!(
        out.contains("with a Hoppin equivalent  10 (100.0%)"),
        "{out}"
    );
    assert!(
        out.contains("pipelines/01-load-sales.hpl  [Ready with warnings]")
            && out.contains("Excel reader SAX_POI"),
        "{out}"
    );
    assert!(
        out.contains("02-monthly-summary.hpl  [Partial]")
            && out.contains("main.hwf  [Unsupported]")
            && out.contains("roadmap Phases 1-7 released")
            && !out.contains("Phases 1 and 2 are released"),
        "{out}"
    );
    assert!(!out.contains("Phase 3:"), "{out}");
    assert!(
        out.contains("connection `legacy` is GOOGLEBIGQUERY"),
        "{out}"
    );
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
    let (ok, _, err) = hoppin(&["hop", "compair", "x.hpl"]);
    assert!(!ok && err.contains("did you mean `compare`?"), "{err}");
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
fn import_guard_csv_applies_to_child_and_preserves_existing_output_on_empty() {
    let dir = std::env::temp_dir().join(format!("hoppin-guard-import-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("source.csv"), "code\n").unwrap();
    std::fs::write(dir.join("out.csv"), "old\n").unwrap();
    std::fs::write(dir.join("child.hpl"), r#"<pipeline><info><name>child</name></info>
      <order><hop><from>input</from><to>output</to><enabled>Y</enabled></hop></order>
      <transform><name>input</name><type>TextFileInput2</type><header>Y</header><separator>,</separator>
        <file><name>source.csv</name></file>
        <fields><field><name>code</name><type>String</type></field></fields></transform>
      <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header>
        <file><name>out.csv</name><extention/></file></transform></pipeline>"#).unwrap();
    std::fs::write(dir.join("main.hwf"), r#"<workflow><name>main</name><actions>
      <action><name>Start</name><type>SPECIAL</type><start>Y</start></action>
      <action><name>child</name><type>PIPELINE</type><filename>child.hpl</filename>
        <run_configuration>local</run_configuration><wait_until_finished>Y</wait_until_finished></action>
      </actions><hops><hop><from>Start</from><to>child</to><enabled>Y</enabled><unconditional>Y</unconditional></hop>
      </hops></workflow>"#).unwrap();
    let (ok, out, err) = hoppin(&[
        "hop",
        "import",
        "--guard-csv",
        "--json",
        dir.to_str().unwrap(),
    ]);
    assert!(ok, "{out} {err}");
    let pipeline = std::fs::read_to_string(dir.join("child.hoppin.toml")).unwrap();
    let workflow = std::fs::read_to_string(dir.join("main.hoppin.toml")).unwrap();
    assert!(pipeline.contains("min-rows = 1"), "{pipeline}");
    assert!(workflow.contains("fail-on-rejected = true"), "{workflow}");
    let (ok, _, _) = hoppin(&["run", dir.join("main.hoppin.toml").to_str().unwrap()]);
    assert!(!ok);
    assert_eq!(
        std::fs::read_to_string(dir.join("out.csv")).unwrap(),
        "old\n"
    );
    let child = dir.join("child.hpl");
    let input = std::fs::read_to_string(&child).unwrap()
        .replace("<to>output</to>", "<to>cast</to>")
        .replace("</order>", r#"<hop><from>cast</from><to>output</to><enabled>Y</enabled></hop></order>"#)
        .replace("<transform><name>output</name>", r#"<transform><name>cast</name><type>ScriptValueMod</type>
          <jsScripts><jsScript><jsScript_type>0</jsScript_type><jsScript_script>code = code;</jsScript_script></jsScript></jsScripts>
          <fields><field><name>code</name><rename>code</rename><type>Integer</type><replace>Y</replace></field></fields></transform>
          <transform><name>output</name>"#);
    std::fs::write(&child, input).unwrap();
    std::fs::write(
        dir.join("source.csv"),
        format!("code\n{}bad\n", "1\n".repeat(99)),
    )
    .unwrap();
    let (ok, out, err) = hoppin(&[
        "hop",
        "import",
        "--force",
        "--guard-csv",
        "--json",
        dir.to_str().unwrap(),
    ]);
    assert!(ok, "{out} {err}");
    let (ok, _, _) = hoppin(&["run", dir.join("main.hoppin.toml").to_str().unwrap()]);
    assert!(!ok);
    assert_eq!(
        std::fs::read_to_string(dir.join("out.csv")).unwrap(),
        "old\n"
    );
    let (ok, _, _) = hoppin(&["run", dir.join("child.hoppin.toml").to_str().unwrap()]);
    assert!(!ok);
    assert_eq!(
        std::fs::read_to_string(dir.join("out.csv")).unwrap(),
        "old\n"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn guarded_import_does_not_write_any_files_when_one_definition_fails() {
    let dir = std::env::temp_dir().join(format!("hoppin-guard-preflight-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("a.hpl"),
        r#"<pipeline><info><name>good</name></info>
      <transform><name>source</name><type>RowGenerator</type><limit>1</limit>
      <fields><field><name>code</name><type>String</type><nullif>old</nullif></field></fields>
      </transform></pipeline>"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("z.hpl"),
        r#"<pipeline><info><name>bad</name></info>
      <transform><name>unsupported</name><type>UnsupportedTransform</type></transform></pipeline>"#,
    )
    .unwrap();
    std::fs::write(dir.join("a.hoppin.toml"), "previous definition").unwrap();
    let (ok, out, err) = hoppin(&[
        "hop",
        "import",
        "--guard-csv",
        "--force",
        "--json",
        dir.to_str().unwrap(),
    ]);
    assert!(!ok, "{out} {err}");
    let report: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(report["files"][0]["status"], "not_written");
    assert_eq!(
        std::fs::read_to_string(dir.join("a.hoppin.toml")).unwrap(),
        "previous definition"
    );
    assert!(!dir.join("z.hoppin.toml").exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn guarded_import_rejects_unresolved_child() {
    let dir = std::env::temp_dir().join(format!("hoppin-guard-unresolved-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let workflow = dir.join("main.hwf");
    std::fs::write(&workflow, r#"<workflow><name>main</name><actions>
      <action><name>Start</name><type>SPECIAL</type><start>Y</start></action>
      <action><name>child</name><type>PIPELINE</type><filename>${UNKNOWN_FOLDER}/child.hpl</filename>
      <run_configuration>local</run_configuration><wait_until_finished>Y</wait_until_finished></action>
      </actions><hops><hop><from>Start</from><to>child</to><enabled>Y</enabled><unconditional>Y</unconditional></hop></hops></workflow>"#).unwrap();
    let (ok, out, err) = hoppin(&[
        "hop",
        "import",
        "--guard-csv",
        "--json",
        workflow.to_str().unwrap(),
    ]);
    assert!(!ok, "{out} {err}");
    assert!(
        out.contains("requires every child definition to be resolved"),
        "{out}"
    );
    assert!(!dir.join("main.hoppin.toml").exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn import_then_run() {
    let dir = temp_copy("import");
    let hpl = dir.join("売上変換.hpl");
    let (ok, out, err) = hoppin(&["hop", "import", hpl.to_str().unwrap()]);
    assert!(ok, "{err}");
    assert!(out.contains("(9 steps)"), "{out}");
    let toml = dir.join("売上変換.hoppin.toml");
    let text = std::fs::read_to_string(&toml).unwrap();
    assert!(
        text.contains(r#"condition = '((金額 >= 0) and (区分 in ("通常", "返品")))'"#),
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
            "取込区分 (constant): SALES_NO string, AMOUNT integer, 区分 string, 取込区分 string"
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
        stderr.contains("売上CSV (types), row 6, column 金額: `abc` is not a valid integer"),
        "{stderr}"
    );
    assert_eq!(
        std::fs::read_to_string(&out_csv).unwrap(),
        "SALES_NO,AMOUNT,区分,取込区分\nS-0001,12000,通常,月次\nS-0006,1980,通常,月次\n"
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
        err.contains("商品マスター (TableInput): connection `legacy` is GOOGLEBIGQUERY")
            && !err.contains("MergeJoin"),
        "{err}"
    );
    let (ok, _, err) = hoppin(&["hop", "import", dir.join("main.hwf").to_str().unwrap()]);
    assert!(
        !ok && err.contains("失敗通知 (EVAL): needs a rewrite (JavaScript)"),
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
            db.execute(
                "CREATE TABLE dim_kind (kind_tk INTEGER, version INTEGER, date_from TEXT, date_to TEXT, kind TEXT)",
            )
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
    // The project folder is the definition's own folder, not a fixed path.
    assert!(text.contains(r#"PROJECT_HOME = "${HOPPIN_DIR}""#), "{text}");
    assert!(text.contains("truncate = true"), "{text}");
    let (ok, out, err) = hoppin(&["run", &p("売上登録.hoppin.toml")]);
    assert!(ok, "{out}{err}");
    assert!(out.contains("3 rows read, 3 written"), "{out}");

    // A MySQL bulk loader becomes db-output (adds the rows: 3 + 3).
    let (ok, out, err) = hoppin(&["hop", "import", &p("売上一括登録.hpl")]);
    assert!(ok && out.contains("bulk loads use db-output"), "{out}{err}");
    let text = std::fs::read_to_string(dir.join("売上一括登録.hoppin.toml")).unwrap();
    assert!(text.contains("type = \"db-output\""), "{text}");
    assert!(!text.contains("truncate = true"), "{text}");
    let (ok, out, err) = hoppin(&["run", &p("売上一括登録.hoppin.toml")]);
    assert!(ok && out.contains("3 rows read, 3 written"), "{out}{err}");
    let (ok, out, err) = hoppin(&["run", &p("売上登録.hoppin.toml")]);
    assert!(ok, "{out}{err}");

    // Insert / update by key: running it twice changes nothing more.
    let (ok, out, err) = hoppin(&["hop", "import", &p("売上更新.hpl")]);
    assert!(ok && out.contains("upsert by key"), "{out}{err}");
    let text = std::fs::read_to_string(dir.join("売上更新.hoppin.toml")).unwrap();
    assert!(
        text.contains("mode = \"upsert\"\nkeys = [\"sales_no\"]\nupdate = [\"amount\"]"),
        "{text}"
    );
    for _ in 0..2 {
        let (ok, out, err) = hoppin(&["run", &p("売上更新.hoppin.toml")]);
        assert!(ok && out.contains("3 rows read, 3 written"), "{out}{err}");
    }

    let (ok, _, err) = hoppin(&["hop", "import", &p("売上抽出.hpl")]);
    assert!(ok, "{err}");
    let (ok, out, err) = hoppin(&["run", "--param", "MIN=1", &p("売上抽出.hoppin.toml")]);
    assert!(ok, "{out}{err}");
    // OLD was removed by the truncate; ▲300 was loaded as -300.
    assert_eq!(
        read_csv(dir.join("out/抽出.csv")),
        "sales_no,amount\nS-0001,12000\nS-0003,1980\n"
    );

    // A database lookup reads the table once; the default fits the column
    // type, so `未登録` stops the run before it starts.
    let (ok, _, err) = hoppin(&["hop", "import", &p("売上照会.hpl")]);
    assert!(ok, "{err}");
    let text = std::fs::read_to_string(dir.join("売上照会.hoppin.toml")).unwrap();
    assert!(text.contains("type = \"db-lookup\""), "{text}");
    let (ok, out, err) = hoppin(&["run", &p("売上照会.hoppin.toml")]);
    assert!(
        !ok && err.contains("登録金額") && err.contains("default"),
        "{out}{err}"
    );
    std::fs::write(
        dir.join("売上照会.hoppin.toml"),
        text.replace("未登録", "0"),
    )
    .unwrap();
    let (ok, out, err) = hoppin(&["run", &p("売上照会.hoppin.toml")]);
    assert!(ok, "{out}{err}");
    assert_eq!(
        read_csv(dir.join("out/照会.csv")),
        "伝票番号,区分,金額,登録金額\nS-0001,通常,\"12,000\",12000\nS-0002,返品,▲300,-300\nS-0003,通常,1980,1980\n"
    );

    // A dimension gets one version per new key; the run writes them.
    let (ok, _, err) = hoppin(&["hop", "import", &p("区分ディメンション.hpl")]);
    assert!(ok, "{err}");
    let text = std::fs::read_to_string(dir.join("区分ディメンション.hoppin.toml")).unwrap();
    assert!(text.contains("type = \"dimension\""), "{text}");
    for _ in 0..2 {
        let (ok, out, err) = hoppin(&["run", &p("区分ディメンション.hoppin.toml")]);
        assert!(ok, "{out}{err}");
        assert_eq!(
            read_csv(dir.join("out/区分.csv")),
            "伝票番号,区分,金額,区分キー\nS-0001,通常,\"12,000\",1\nS-0002,返品,▲300,2\nS-0003,通常,1980,1\n"
        );
    }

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

    // Delete by key empties the table; the extract then finds nothing.
    let (ok, out, err) = hoppin(&["hop", "import", &p("売上削除.hpl")]);
    assert!(ok, "{out}{err}");
    let (ok, out, err) = hoppin(&["run", &p("売上削除.hoppin.toml")]);
    assert!(ok, "{out}{err}");
    let (ok, out, err) = hoppin(&["run", "--param", "MIN=1", &p("売上抽出.hoppin.toml")]);
    assert!(ok, "{out}{err}");
    // As Hop, the header is written although no row came.
    assert_eq!(read_csv(dir.join("out/抽出.csv")), "sales_no,amount\n");

    let (ok, _, err) = hoppin(&["hop", "import", &p("旧システム.hpl")]);
    assert!(
        !ok && err.contains("connection `legacy` is GOOGLEBIGQUERY"),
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

#[test]
fn compare_with_hop_output() {
    let dir = temp_copy("compare");
    let hpl = dir.join("売上変換.hpl");
    let hop_out = dir.join("hop.csv");
    // Both Hop and Hoppin emit numeric fields as plain numbers.
    std::fs::write(
        &hop_out,
        "SALES_NO,AMOUNT,区分,取込区分\nS-0001,12000,通常,月次\nS-0006,1980,通常,月次\n",
    )
    .unwrap();
    let args = |extra: &[&str]| {
        let mut a = vec!["hop", "compare", "--hop-output", hop_out.to_str().unwrap()];
        a.extend_from_slice(extra);
        a.push(hpl.to_str().unwrap());
        a.iter().map(|s| s.to_string()).collect::<Vec<_>>()
    };
    let run = |a: Vec<String>| {
        let o = Command::new(env!("CARGO_BIN_EXE_hoppin"))
            .args(a)
            .output()
            .unwrap();
        (
            o.status.code(),
            String::from_utf8(o.stdout).unwrap() + &String::from_utf8(o.stderr).unwrap(),
        )
    };
    let (code, out) = run(args(&[]));
    assert_eq!(code, Some(0), "{out}");
    assert!(out.contains("same: every row matches"), "{out}");
    // Hop's own output file is not touched; Hoppin wrote elsewhere.
    assert!(!dir.join("out").exists());

    std::fs::write(
        &hop_out,
        "SALES_NO,AMOUNT,区分,取込区分\nS-0006,1980,通常,月次\nS-0001,12001,通常,月次\n",
    )
    .unwrap();
    let (code, out) = run(args(&[]));
    assert_eq!(code, Some(2), "{out}");
    assert!(out.contains("2 row(s) differ"), "{out}");
    assert!(out.contains("try --ignore-order"), "{out}");
    let (code, out) = run(args(&["--ignore-order"]));
    assert_eq!(code, Some(2), "{out}");
    assert!(
        out.contains(r#"row 1, column `AMOUNT`: "12001" vs "12000""#),
        "{out}"
    );

    let (ok, _, err) = hoppin(&["hop", "compare", hpl.to_str().unwrap()]);
    assert!(!ok && err.contains("--hop-output"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `--hop`: runs hop-run.sh (here a stand-in script) with the parameters.
#[cfg(unix)]
#[test]
fn compare_runs_hop() {
    use std::os::unix::fs::PermissionsExt;
    let dir = temp_copy("compare-run");
    let hop = dir.join("hop");
    std::fs::create_dir_all(&hop).unwrap();
    let script = hop.join("hop-run.sh");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\necho \"$@\" > '{args}'\nmkdir -p '{out}'\nprintf 'SALES_NO,AMOUNT,区分,取込区分\\nS-0001,12000,通常,月次\\nS-0006,1980,通常,月次\\n' > '{out}/売上_202611.csv'\n",
            args = dir.join("args.txt").display(),
            out = dir.join("out").display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let hpl = dir.join("売上変換.hpl");
    let o = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .args([
            "hop",
            "compare",
            "--hop",
            hop.to_str().unwrap(),
            "--param",
            "YM=202611",
            hpl.to_str().unwrap(),
            "--",
            "-j",
            "sales",
        ])
        .output()
        .unwrap();
    let out = String::from_utf8(o.stdout).unwrap() + &String::from_utf8(o.stderr).unwrap();
    assert_eq!(o.status.code(), Some(0), "{out}");
    let args = std::fs::read_to_string(dir.join("args.txt")).unwrap();
    assert!(
        args.contains("--runconfig=local --parameters=YM=202611 -j sales"),
        "{args}"
    );
    assert!(args.contains("売上変換.hpl"), "{args}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Filter routes (true / false), an error route and a copy branch.
#[test]
fn import_branches_and_routes() {
    let dir = temp_copy("branches");
    let hpl = dir.join("売上振分.hpl");
    let (ok, _, err) = hoppin(&["hop", "import", hpl.to_str().unwrap()]);
    assert!(ok, "{err}");
    let text = std::fs::read_to_string(dir.join("売上振分.hoppin.toml")).unwrap();
    assert!(text.contains("when = \"false\""), "{text}");
    assert!(text.contains("when = \"error\""), "{text}");
    assert!(!text.contains("send = "), "{text}");
    let (ok, out, err) = hoppin(&["run", dir.join("売上振分.hoppin.toml").to_str().unwrap()]);
    assert!(ok, "{out}{err}");
    assert!(
        out.contains("金額チェック (filter): 6 in, 3 out, 2 to false route, 1 to error route"),
        "{out}"
    );
    let read = |f: &str| read_csv(dir.join("out").join(f));
    assert_eq!(read("通常.csv").lines().count(), 4);
    assert_eq!(read("マイナス.csv").lines().count(), 3);
    assert_eq!(read("控え.csv").lines().count(), 7);
    // Hop's error field names.
    let errors = read("エラー.csv");
    assert!(
        errors.starts_with("伝票番号,区分,金額,備考,errors,error_text,error_field\n"),
        "{errors}"
    );
    assert!(
        errors.contains("S-0005,返品,abc,金額が数字でない,1,\"column `金額` is `abc`"),
        "{errors}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn import_value_transforms() {
    let dir = temp_copy("calc");
    let hpl = dir.join("売上計算.hpl");
    let (ok, _, err) = hoppin(&["hop", "import", hpl.to_str().unwrap()]);
    assert!(ok, "{err}");
    let toml = dir.join("売上計算.hoppin.toml");
    let text = std::fs::read_to_string(&toml).unwrap();
    assert!(text.contains(r#""税込" = "round(税込計算)""#), "{text}");
    assert!(text.contains(r#"columns = ["税率", "税込計算"]"#), "{text}");
    let (ok, out, err) = hoppin(&["run", toml.to_str().unwrap()]);
    assert!(ok, "{out}{err}");
    assert_eq!(
        read_csv(dir.join("out/計算_202611.csv")),
        "伝票番号,区分,数量,単価,売上日,備考,金額,税込,月末,区分CD,番号\n\
         S-0001,通常,3,\"1,200\",2026/11/04,なし,3600.0,3960.0,2026/11/30 00:00:00.000,01,1\n\
         S-0002,返品,1,-500,2026/11/15,至急,-500.0,-550.0,2026/11/30 00:00:00.000,02,2\n\
         S-0003,サンプル,2,0,2026/11/30,なし,0.0,0.0,2026/11/30 00:00:00.000,99,3\n"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn import_join_and_lookup() {
    let dir = temp_copy("join");
    let hpl = dir.join("売上照合.hpl");
    let (ok, _, err) = hoppin(&["hop", "import", hpl.to_str().unwrap()]);
    assert!(ok, "{err}");
    let toml = dir.join("売上照合.hoppin.toml");
    let text = std::fs::read_to_string(&toml).unwrap();
    assert!(
        text.contains("type = \"join\"") && text.contains("how = \"left\""),
        "{text}"
    );
    assert!(
        text.contains("defaults = { 部署名 = \"未設定\" }")
            || text.contains("\"部署名\" = \"未設定\""),
        "{text}"
    );
    let (ok, out, err) = hoppin(&["run", toml.to_str().unwrap()]);
    assert!(ok, "{out}{err}");
    assert_eq!(
        read_csv(dir.join("out/照合_202611.csv")),
        "伝票番号,区分,数量,単価,売上日,備考,伝票番号_1,担当,部署名\n\
         S-0001, 通常 ,3,\"1,200\",2026/11/04,,S-0001,佐藤,営業1課\n\
         S-0002,返品,1,-500,2026/11/15,至急,,,未設定\n\
         S-0003,サンプル,2,0,2026/11/30,,S-0003,鈴木,未設定\n"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn import_switch_and_append() {
    let dir = temp_copy("switch");
    let hpl = dir.join("売上区分振分.hpl");
    let (ok, _, err) = hoppin(&["hop", "import", hpl.to_str().unwrap()]);
    assert!(ok, "{err}");
    let toml = dir.join("売上区分振分.hoppin.toml");
    let text = std::fs::read_to_string(&toml).unwrap();
    assert!(
        text.contains("type = \"switch\"") && !text.contains("distribute"),
        "{text}"
    );
    let (ok, out, err) = hoppin(&["run", toml.to_str().unwrap()]);
    assert!(ok, "{out}{err}");
    assert_eq!(
        read_csv(dir.join("out/売上返品_202611.csv")),
        "伝票番号,区分,数量,単価,売上日,備考\n\
         S-0002,返品,1,-500,2026/11/15,至急\n\
         S-0001,通常,3,\"1,200\",2026/11/04,\n"
    );
    assert_eq!(
        read_csv(dir.join("out/その他_202611.csv")),
        "伝票番号,区分,数量,単価,売上日,備考\nS-0003,サンプル,2,0,2026/11/30,\n"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn import_validator() {
    let dir = temp_copy("validate");
    let hpl = dir.join("売上検証.hpl");
    let (ok, _, err) = hoppin(&["hop", "import", hpl.to_str().unwrap()]);
    assert!(ok, "{err}");
    let toml = dir.join("売上検証.hoppin.toml");
    let (ok, out, err) = hoppin(&["run", toml.to_str().unwrap()]);
    assert!(ok, "{out}{err}");
    assert_eq!(
        read_csv(dir.join("out/検証済_202611.csv")),
        "伝票番号,区分,数量,単価,売上日,備考\n\
         S-0002,返品,1,-500,2026/11/15,至急\n\
         S-0003,サンプル,2,0,2026/11/30,\n"
    );
    let errors = read_csv(dir.join("out/検証エラー_202611.csv"));
    assert!(
        errors.contains("S-0001, 通常 ,3,\"1,200\",2026/11/04,,1,数量は 1〜2,数量,QTY_RANGE"),
        "{errors}"
    );
    // Hop's error field names replace ours; a validation without a code
    // gives an empty one.
    assert!(
        errors.starts_with(
            "伝票番号,区分,数量,単価,売上日,備考,errors,error_text,error_field,error_code\n"
        ),
        "{errors}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn import_split_and_sequence() {
    let dir = temp_copy("split");
    let hpl = dir.join("顧客分割.hpl");
    let (ok, _, err) = hoppin(&["hop", "import", hpl.to_str().unwrap()]);
    assert!(ok, "{err}");
    let toml = dir.join("顧客分割.hoppin.toml");
    let (ok, out, err) = hoppin(&["run", toml.to_str().unwrap()]);
    assert!(ok, "{out}{err}");
    assert_eq!(
        read_csv(dir.join("out/顧客分割.csv")),
        "顧客,都道府県,市区町村,タグ名,タグ番号,行番号,顧客内\n\
         C1,東京都,千代田区,法人,1,1,1\n\
         C1,東京都,千代田区,優良,2,2,2\n\
         C2,大阪府,大阪市,個人,1,3,1\n"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn import_pivot_and_unpivot() {
    let dir = temp_copy("pivot");
    let hpl = dir.join("月別売上横持ち.hpl");
    let (ok, _, err) = hoppin(&["hop", "import", hpl.to_str().unwrap()]);
    assert!(ok, "{err}");
    let toml = dir.join("月別売上横持ち.hoppin.toml");
    let (ok, out, err) = hoppin(&["run", toml.to_str().unwrap()]);
    assert!(ok, "{out}{err}");
    assert_eq!(
        read_csv(dir.join("out/月別売上横持ち.csv")),
        "顧客,支店,4月,5月\nA,新宿,150,70\nB,大阪,30,\n"
    );
    assert_eq!(
        read_csv(dir.join("out/月別売上縦持ち.csv")),
        "顧客,支店,月,金額\nA,新宿,4月,150\nA,新宿,5月,70\nB,大阪,4月,30\nB,大阪,5月,\n"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn import_lag_and_lead() {
    let dir = temp_copy("window");
    let hpl = dir.join("売上推移.hpl");
    let (ok, _, err) = hoppin(&["hop", "import", hpl.to_str().unwrap()]);
    assert!(ok, "{err}");
    let toml = dir.join("売上推移.hoppin.toml");
    let (ok, out, err) = hoppin(&["run", toml.to_str().unwrap()]);
    assert!(ok, "{out}{err}");
    assert_eq!(
        read_csv(dir.join("out/売上推移.csv")),
        "顧客,支店,月,金額,前回金額,次の月\n\
         A,東京,4月,100,,4月\n\
         A,東京,4月,50,100,5月\n\
         A,新宿,5月,70,50,\n\
         B,大阪,4月,30,,\n"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn import_merge_rows_diff() {
    let dir = temp_copy("diff");
    let hpl = dir.join("商品差分.hpl");
    let (ok, _, err) = hoppin(&["hop", "import", hpl.to_str().unwrap()]);
    assert!(ok, "{err}");
    let toml = dir.join("商品差分.hoppin.toml");
    let (ok, out, err) = hoppin(&["run", toml.to_str().unwrap()]);
    assert!(ok, "{out}{err}");
    assert_eq!(
        read_csv(dir.join("out/商品差分.csv")),
        "コード,商品名,単価,区分\n\
         P1,りんご,100,identical\n\
         P2,みかん,80,deleted\n\
         P3,ぶどう,320,changed\n\
         P4,もも,250,new\n"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A workflow and the pipeline it runs, imported together and run.
#[test]
fn import_workflow_then_run() {
    let dir = temp_copy("import-wf");
    let hwf = dir.join("月次処理.hwf");
    let (ok, out, err) = hoppin(&["hop", "import", hwf.to_str().unwrap()]);
    assert!(ok, "{err}");
    assert!(
        out.contains("(6 actions)") && out.contains("(9 steps)"),
        "{out}"
    );
    let toml = dir.join("月次処理.hoppin.toml");
    let text = std::fs::read_to_string(&toml).unwrap();
    for want in [
        r#"file = "売上変換.hoppin.toml""#,
        r#"files = "売上_*.csv""#,
        r#"to = "done""#,
        r#"text = "月次処理: 売上_${YM}.csv がありません""#,
        r#"when = "failure""#,
    ] {
        assert!(text.contains(want), "{want}\n{text}");
    }
    assert!(dir.join("売上変換.hoppin.toml").exists());

    let (ok, out, err) = hoppin(&["run", toml.to_str().unwrap()]);
    assert!(ok, "{out}\n{err}");
    assert!(dir.join("out/売上_202611.csv").exists());
    assert!(dir.join("done/売上_202611.csv").exists());

    let (ok, _, err) = hoppin(&["run", toml.to_str().unwrap(), "--param", "YM=209901"]);
    assert!(
        !ok && err.contains("売上_209901.csv がないため中止"),
        "{err}"
    );

    // A second import keeps the pipeline it already wrote.
    let (ok, out, err) = hoppin(&["hop", "import", "--force", hwf.to_str().unwrap()]);
    assert!(ok, "{err}");
    assert!(out.contains("(6 actions)"), "{out}");
}

/// MySQL bulk loader REPLACE / IGNORE: upsert / insert-new on the table's
/// primary key (SQLite stands in for MySQL).
#[test]
fn import_bulk_loader_replace_and_ignore() {
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/hop/db-project");
    let dir = std::env::temp_dir().join(format!("hoppin-hop-bulk-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    copy_dir(&src, &dir);
    let url = format!("sqlite://{}?mode=rwc", dir.join("sales.db").display());
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let sql = |statement: &str| -> Vec<Vec<Option<String>>> {
        rt.block_on(async {
            let mut db = hoppin_db::Db::connect(&url).await.unwrap();
            db.query_text(statement).await.unwrap()
        })
    };
    let p = |n: &str| dir.join(n).to_str().unwrap().to_string();
    let original = std::fs::read_to_string(dir.join("売上一括登録.hpl")).unwrap();
    for (flag, mode, s0001) in [
        ("replace", "upsert", "12000"),
        ("ignore", "insert-new", "1"),
    ] {
        sql("DROP TABLE IF EXISTS sales");
        sql("CREATE TABLE sales (sales_no TEXT PRIMARY KEY, amount INTEGER)");
        sql("INSERT INTO sales VALUES ('S-0001', 1)");
        let name = format!("bulk_{flag}.hpl");
        std::fs::write(
            dir.join(&name),
            original.replace(
                &format!("<{flag}>N</{flag}>"),
                &format!("<{flag}>Y</{flag}>"),
            ),
        )
        .unwrap();
        let (ok, out, err) = hoppin(&["hop", "import", &p(&name)]);
        assert!(
            ok && out.contains(&format!("mode = \"{mode}\"")),
            "{out}{err}"
        );
        let toml = p(&name.replace(".hpl", ".hoppin.toml"));
        let text = std::fs::read_to_string(&toml).unwrap();
        assert!(text.contains(&format!("mode = \"{mode}\"\n")), "{text}");
        assert!(!text.contains("keys ="), "{text}");
        // Twice: the second run finds every key already there.
        for _ in 0..2 {
            let (ok, out, err) = hoppin(&["run", &toml]);
            assert!(ok, "{out}{err}");
        }
        let rows =
            sql("SELECT COUNT(*), MAX(CASE WHEN sales_no = 'S-0001' THEN amount END) FROM sales");
        assert_eq!(
            rows[0],
            vec![Some("3".to_string()), Some(s0001.to_string())],
            "{flag}"
        );
    }
    // No primary key: says how to fix it.
    sql("DROP TABLE sales");
    sql("CREATE TABLE sales (sales_no TEXT, amount INTEGER)");
    let (ok, out, err) = hoppin(&["run", &p("bulk_ignore.hoppin.toml")]);
    assert!(
        !ok && err.contains("primary key of sales, but it has none"),
        "{out}{err}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// Data grid, Generate rows, Abort, Write to log and Detect empty stream.
#[test]
fn import_test_data_and_abort() {
    let dir = temp_copy("grid");
    let hpl = dir.join("テストデータ.hpl");
    let (ok, out, err) = hoppin(&["hop", "import", hpl.to_str().unwrap()]);
    assert!(ok, "{out}{err}");
    let toml = dir.join("テストデータ.hoppin.toml");
    let text = std::fs::read_to_string(&toml).unwrap();
    assert!(
        text.contains("type = \"data-grid\"") && text.contains("repeat = 3"),
        "{text}"
    );
    let (ok, out, err) = hoppin(&["run", toml.to_str().unwrap()]);
    assert!(ok, "{out}{err}");
    // An empty amount is NULL: not below 0, so it is kept.
    assert_eq!(
        read_csv(dir.join("out/店舗.csv")),
        "店舗,金額\n東京,1200\n大阪,800\n🧪名古屋,\n"
    );
    assert_eq!(
        read_csv(dir.join("out/生成.csv")),
        "区分,件数\nテスト,5\nテスト,5\nテスト,5\n"
    );
    assert!(
        err.contains("ログ: 店舗の行")
            && err.contains("ログ: 店舗=大阪")
            && !err.contains("名古屋"),
        "{err}"
    );
    // A negative amount reaches the Abort: nothing is written.
    std::fs::remove_dir_all(dir.join("out")).unwrap();
    std::fs::write(&toml, text.replace("\"800\"", "\"-800\"")).unwrap();
    let (ok, out, err) = hoppin(&["run", toml.to_str().unwrap()]);
    assert!(!ok, "{out}");
    assert!(
        err.contains("step `マイナスは中止` stopped the run: 金額がマイナスの行があります"),
        "{err}"
    );
    assert!(!dir.join("out/店舗.csv").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn import_file_names_and_variables() {
    let dir = temp_copy("files");
    let hpl = dir.join("ファイル一覧.hpl");
    let (ok, out, err) = hoppin(&["hop", "import", hpl.to_str().unwrap()]);
    assert!(ok, "{out}{err}");
    let toml = dir.join("ファイル一覧.hoppin.toml");
    let text = std::fs::read_to_string(&toml).unwrap();
    assert!(
        text.contains("type = \"file-list\"") && text.contains("pattern = \"商品_*.csv\""),
        "{text}"
    );
    let (ok, out, err) = hoppin(&["run", toml.to_str().unwrap(), "--param", "区分=臨時"]);
    assert!(ok, "{out}{err}");
    assert_eq!(
        read_csv(dir.join("out/一覧.csv")),
        "ファイル,区分\n商品_新.csv,臨時\n商品_旧.csv,臨時\n"
    );
    assert_eq!(read_csv(dir.join("out/変数.csv")), "区分,件数\n臨時,3\n");
    // No match and fail-if-none: a clear error.
    std::fs::write(&toml, text.replace("商品_*.csv", "無い_*.csv")).unwrap();
    let (ok, out, err) = hoppin(&["run", toml.to_str().unwrap()]);
    assert!(!ok, "{out}");
    assert!(
        err.contains("CSV一覧") && err.contains("無い_*.csv"),
        "{err}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn import_simple_javascript() {
    let dir = temp_copy("js");
    let hpl = dir.join("スクリプト.hpl");
    let (ok, out, err) = hoppin(&["hop", "import", hpl.to_str().unwrap()]);
    assert!(ok, "{out}{err}");
    assert!(out.contains("translated into calc expressions"), "{out}");
    let toml = dir.join("スクリプト.hoppin.toml");
    let (ok, out, err) = hoppin(&["run", toml.to_str().unwrap()]);
    assert!(ok, "{out}{err}");
    assert_eq!(
        read_csv(dir.join("out/スクリプト.csv")),
        "姓,名,数量,単価,氏名,金額,区分\n山田,太郎,3,500,山田 太郎,1500,大口\n李,小龍,1,800,李 小龍,800,通常\n"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn import_xml_data() {
    let dir = temp_copy("xml");
    let hpl = dir.join("XML読込.hpl");
    let (ok, out, err) = hoppin(&["hop", "import", hpl.to_str().unwrap()]);
    assert!(ok, "{out}{err}");
    let toml = dir.join("XML読込.hoppin.toml");
    let text = std::fs::read_to_string(&toml).unwrap();
    assert!(
        text.contains("type = \"xml-input\"") && text.contains(r#""番号" = "@番号""#),
        "{text}"
    );
    let (ok, out, err) = hoppin(&["run", toml.to_str().unwrap()]);
    assert!(ok, "{out}{err}");
    assert_eq!(
        read_csv(dir.join("out/注文.csv")),
        "番号,状態,顧客,都市,金額\n1001,出荷済,山田 & 李,東京,1500\n1002,受付,<株式会社>,,800\n"
    );
    // A path the step cannot follow: the message says what is supported.
    std::fs::write(&toml, text.replace("\"住所/都市\"", "\"../都市\"")).unwrap();
    let (ok, out, err) = hoppin(&["run", toml.to_str().unwrap()]);
    assert!(!ok, "{out}");
    assert!(err.contains("`..`"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn import_pipeline_executor() {
    let dir = temp_copy("executor");
    for f in ["月別実行.hpl", "月別子.hpl"] {
        let (ok, out, err) = hoppin(&["hop", "import", dir.join(f).to_str().unwrap()]);
        assert!(ok, "{out}{err}");
        if f == "月別実行.hpl" {
            assert!(out.contains("import 月別子.hpl too"), "{out}");
        }
    }
    let toml = dir.join("月別実行.hoppin.toml");
    let (ok, out, err) = hoppin(&["run", toml.to_str().unwrap()]);
    assert!(ok, "{out}{err}");
    for ym in ["202611", "202612"] {
        assert_eq!(
            read_csv(dir.join(format!("out/月別_{ym}.csv"))),
            format!("年月,部門\n{ym},営業\n")
        );
    }
    assert_eq!(
        read_csv(dir.join("out/結果.csv")),
        "月,ExecutionResult,ExecutionNrErrors\n202611,Y,0\n202612,Y,0\n"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// Hop's REST client makes one request when only a hop leads on from it.
#[test]
fn a_rest_client_without_input_is_imported_as_one_request() {
    let dir = std::env::temp_dir().join(format!("hoppin-rest-once-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let hpl = dir.join("once.hpl");
    std::fs::write(
        &hpl,
        "<pipeline><info><name>once</name></info>\
         <order><hop><from>rest</from><to>end</to><enabled>Y</enabled></hop></order>\
         <transform><name>rest</name><type>Rest</type><url>http://127.0.0.1:9/x</url>\
         <method>GET</method><result><name>body</name></result></transform>\
         <transform><name>end</name><type>Dummy</type></transform></pipeline>",
    )
    .unwrap();
    let (ok, out, err) = hoppin(&["hop", "import", hpl.to_str().unwrap()]);
    assert!(ok, "{out}{err}");
    let toml = std::fs::read_to_string(dir.join("once.hoppin.toml")).unwrap();
    assert!(
        toml.contains("\"rest (once)\"") && toml.contains("\"rest (result)\""),
        "{toml}"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

/// A Database lookup with `<=` is asked per row, and its first row is used.
#[test]
fn a_range_lookup_is_imported_as_a_query_per_row() {
    let dir = std::env::temp_dir().join(format!("hoppin-range-lookup-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("metadata/rdbms")).unwrap();
    std::fs::write(
        dir.join("metadata/rdbms/lk.json"),
        r#"{"name":"lk","rdbms":{"SQLITE":{"databaseName":"/tmp/x.db"}}}"#,
    )
    .unwrap();
    let hpl = dir.join("range.hpl");
    std::fs::write(
        &hpl,
        "<pipeline><info><name>range</name></info>\
         <order><hop><from>g</from><to>look</to><enabled>Y</enabled></hop></order>\
         <transform><name>g</name><type>DataGrid</type><fields><field><name>day</name>\
         <type>Integer</type></field></fields><data><line><item>7</item></line></data></transform>\
         <transform><name>look</name><type>DBLookup</type><connection>lk</connection><lookup>\
         <table>rates</table><orderby>since DESC</orderby>\
         <key><name>day</name><field>since</field><condition>&lt;=</condition></key>\
         <value><name>rate</name><rename>found</rename></value></lookup></transform></pipeline>",
    )
    .unwrap();
    let (ok, out, err) = hoppin(&["hop", "import", hpl.to_str().unwrap()]);
    assert!(ok, "{out}{err}");
    let toml = std::fs::read_to_string(dir.join("range.hoppin.toml")).unwrap();
    assert!(
        toml.contains("WHERE since <= ? ORDER BY since DESC") && toml.contains("first-row = true"),
        "{toml}"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

/// A Hop project with a pipeline unit test (golden data set) run by a
/// workflow: the import brings the workflow, the test and the pipeline.
#[test]
fn import_and_run_unit_tests() {
    let dir = std::env::temp_dir().join(format!("hoppin-unit-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    copy_dir(
        &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/hop/unit-test"),
        &dir,
    );
    let (ok, out, err) = hoppin(&[
        "hop",
        "import",
        dir.join("月次テスト.hwf").to_str().unwrap(),
    ]);
    assert!(ok, "{out}{err}");
    let test = dir.join("metadata/unit-test/売上集計 UNIT.test.toml");
    let text = std::fs::read_to_string(&test)
        .unwrap_or_else(|e| panic!("{}: {e}\n{out}{err}", test.display()));
    assert!(
        text.contains(r#"pipeline = "../../売上集計.hoppin.toml""#)
            && text.contains(r#"columns = { "金額" = "売上金額" }"#),
        "{text}"
    );
    assert!(dir.join("売上集計.hoppin.toml").exists(), "{out}");
    let wf = dir.join("月次テスト.hoppin.toml");
    let (ok, out, err) = hoppin(&["run", wf.to_str().unwrap()]);
    assert!(ok, "{out}{err}");
    assert!(out.contains("1 test(s) passed"), "{out}");
    // A wrong expected value: `hoppin test` names the row and column, and
    // the workflow fails.
    let golden = dir.join("datasets/golden-売上.csv");
    let csv = std::fs::read_to_string(&golden).unwrap();
    std::fs::write(&golden, csv.replace("東京,1500.0", "東京,1600")).unwrap();
    let (ok, out, _) = hoppin(&["test", dir.join("metadata").to_str().unwrap()]);
    assert!(!ok);
    assert!(
        out.contains("FAIL 売上集計 UNIT")
            && out.contains(r#"row 2, column 金額: got 1500, expected "1600""#),
        "{out}"
    );
    let (ok, out, err) = hoppin(&["run", wf.to_str().unwrap()]);
    assert!(!ok, "{out}{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Fixes found with Hop's own unit tests: a CSV without a header row gets
/// Hop's field names (a BOM in the name dropped), a field selected twice
/// under two names is copied, two replacements in one field both apply,
/// and dates with a format mask are read with it.
#[test]
fn import_details_from_hop_tests() {
    let dir = temp_copy("details");
    let hpl = dir.join("取込補正.hpl");
    let (ok, out, err) = hoppin(&["hop", "import", hpl.to_str().unwrap()]);
    assert!(ok, "{out}{err}");
    let toml = dir.join("取込補正.hoppin.toml");
    let (ok, out, err) = hoppin(&["run", toml.to_str().unwrap()]);
    assert!(ok, "{out}{err}");
    assert_eq!(
        read_csv(dir.join("out/補正.csv")),
        "コード,日付1,日付2\nB-1,2026/11/04,2026/11/04\nB-2,2026/11/05,2026/11/05\n"
    );
    assert_eq!(
        read_csv(dir.join("out/日付.csv")),
        "日,日時\n13/05/2021,2021/05/10 17:38:07\n"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A text file input that reads a folder with a file mask: every matching
/// file, in name order.
#[test]
fn import_file_mask() {
    let dir = temp_copy("mask");
    std::fs::write(
        dir.join("売上_202612.csv"),
        "伝票番号,区分,金額,備考\nS-0101,通常,800,\n",
    )
    .unwrap();
    let hpl = dir.join("まとめ読込.hpl");
    let (ok, out, err) = hoppin(&["hop", "import", hpl.to_str().unwrap()]);
    assert!(!ok && format!("{out}{err}").contains("declared fields"));
    let source = std::fs::read_to_string(&hpl).unwrap()
        .replacen("</transform>", "<fields><field><name>伝票番号</name><type>String</type></field><field><name>区分</name><type>String</type></field><field><name>金額</name><type>String</type></field><field><name>備考</name><type>String</type></field></fields></transform>", 1);
    std::fs::write(&hpl, source).unwrap();
    let (ok, out, err) = hoppin(&["hop", "import", hpl.to_str().unwrap()]);
    assert!(ok, "{out}{err}");
    let toml = std::fs::read_to_string(dir.join("まとめ読込.hoppin.toml")).unwrap();
    assert!(toml.contains("file = \"売上_2026*.csv\""), "{toml}");
    let (ok, out, err) = hoppin(&["run", dir.join("まとめ読込.hoppin.toml").to_str().unwrap()]);
    assert!(ok, "{out}{err}");
    let got = read_csv(dir.join("out/まとめ.csv"));
    let first = read_csv(dir.join("売上_202611.csv"));
    assert_eq!(got.lines().count(), first.lines().count() + 1, "{got}");
    assert!(got.ends_with("S-0101,通常,800,\n"), "{got}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// JSON input that reads a field: one value per path for each row.
#[test]
fn import_json_in_field() {
    let dir = temp_copy("jsonfield");
    let hpl = dir.join("JSON項目.hpl");
    let (ok, out, err) = hoppin(&["hop", "import", hpl.to_str().unwrap()]);
    assert!(ok, "{out}{err}");
    let toml = dir.join("JSON項目.hoppin.toml");
    assert!(
        std::fs::read_to_string(&toml)
            .unwrap()
            .contains("json_value(応答, '$.data.name')"),
        "{}",
        std::fs::read_to_string(&toml).unwrap()
    );
    let (ok, out, err) = hoppin(&["run", toml.to_str().unwrap()]);
    assert!(ok, "{out}{err}");
    let got = read_csv(dir.join("out/JSON項目.csv"));
    assert_eq!(got, "番号,状態,店舗,最終売上\n1,ok,東京店,800\n2,error,,\n");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A workflow SQL action that reads its statements from a file.
#[test]
fn import_sql_from_file() {
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/hop/db-project");
    let dir = std::env::temp_dir().join(format!("hoppin-hop-sqlfile-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    copy_dir(&src, &dir);
    let url = format!("sqlite://{}?mode=rwc", dir.join("sales.db").display());
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    // The database file exists (Hop's SQLite connection does not create it).
    rt.block_on(hoppin_db::Db::connect(&url)).unwrap();
    let hwf = dir.join("初期化.hwf");
    let (ok, out, err) = hoppin(&["hop", "import", hwf.to_str().unwrap()]);
    assert!(ok, "{out}{err}");
    let text = std::fs::read_to_string(dir.join("初期化.hoppin.toml")).unwrap();
    assert!(
        text.contains("file = \"${PROJECT_HOME}/sql/初期化.sql\""),
        "{text}"
    );
    let (ok, out, err) = hoppin(&["run", dir.join("初期化.hoppin.toml").to_str().unwrap()]);
    assert!(ok, "{out}{err}");
    let n = rt.block_on(async {
        let mut db = hoppin_db::Db::connect(&url).await.unwrap();
        hoppin_core::sql::Session::query_i64(
            &mut db,
            "SELECT COUNT(*) FROM 区分 WHERE コード IN ('A', 'R')",
        )
        .await
        .unwrap()
    });
    assert_eq!(n, 2);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Hop's Data set input reads the data set's CSV file by position, with the
/// data set's names and types; a pipeline in a subfolder finds it through
/// `PROJECT_HOME = "${HOPPIN_DIR}/.."`, so the project can move.
#[test]
fn data_set_input_and_portable_project_home() {
    let dir = std::env::temp_dir().join(format!("hoppin-data-set-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    copy_dir(
        &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/hop/unit-test"),
        &dir,
    );
    // Header names that differ from the field names: Hop goes by position.
    std::fs::write(
        dir.join("datasets/golden-売上.csv"),
        "a,b,c,d\n大阪,800.5,N,通常\n東京,1500.0,Y,通常\n",
    )
    .unwrap();
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    std::fs::write(
        dir.join("sub/読込.hpl"),
        r#"<?xml version="1.0" encoding="UTF-8"?>
<pipeline>
  <info><name>読込</name></info>
  <order>
    <hop><from>データ</from><to>出力</to><enabled>Y</enabled></hop>
  </order>
  <transform>
    <name>データ</name>
    <type>DataSetInput</type>
    <dataSetName>golden-売上</dataSetName>
  </transform>
  <transform>
    <name>出力</name>
    <type>TextFileOutput</type>
    <file><name>${PROJECT_HOME}/out/結果</name><extention>csv</extention></file>
    <separator>,</separator>
    <header>Y</header>
  </transform>
</pipeline>
"#,
    )
    .unwrap();
    let (ok, out, err) = hoppin(&["hop", "import", dir.join("sub/読込.hpl").to_str().unwrap()]);
    assert!(ok, "{out}{err}");
    let def = dir.join("sub/読込.hoppin.toml");
    let text = std::fs::read_to_string(&def).unwrap();
    assert!(
        text.contains(r#"PROJECT_HOME = "${HOPPIN_DIR}/..""#),
        "{text}"
    );
    // The project moves: the definition still finds its files.
    let moved = dir.with_extension("moved");
    let _ = std::fs::remove_dir_all(&moved);
    std::fs::rename(&dir, &moved).unwrap();
    let (ok, out, err) = hoppin(&["run", moved.join("sub/読込.hoppin.toml").to_str().unwrap()]);
    assert!(ok, "{out}{err}");
    let csv = read_csv(moved.join("out/結果.csv"));
    assert!(csv.starts_with("店舗,売上金額,会員,区分\n"), "{csv}");
    assert!(csv.contains("800.5"), "{csv}");
    let _ = std::fs::remove_dir_all(&moved);
}

#[test]
fn hop_formula_integer_rounding_and_blank_inputs() {
    let dir = std::env::temp_dir().join(format!("hoppin-hop-formula-round-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("formula.hpl");
    let xml = r#"<pipeline><info><name>formula</name></info><order>
<hop><from>grid</from><to>formula</to><enabled>Y</enabled></hop>
<hop><from>formula</from><to>out</to><enabled>Y</enabled></hop></order>
<transform><name>grid</name><type>DataGrid</type><fields><field><name>n</name><type>Integer</type></field></fields>
<data><line><item>-5</item></line><line><item>-3</item></line><line><item>3</item></line><line><item>5</item></line><line><item/></line></data></transform>
<transform><name>formula</name><type>Formula</type><formulas>
<formula><field_name>result</field_name><formula>[n] / 2</formula><set_na>N</set_na><value_type>5</value_type></formula>
<formula><field_name>missing</field_name><formula>ISNA([n])</formula><set_na>N</set_na><value_type>4</value_type></formula>
<formula><field_name>missing_na</field_name><formula>ISNA([n])</formula><set_na>Y</set_na><value_type>4</value_type></formula>
</formulas></transform>
<transform><name>out</name><type>TextFileOutput</type><file><name>out</name><extention>csv</extention></file><separator>,</separator><header>Y</header></transform></pipeline>"#;
    std::fs::write(&path, xml).unwrap();
    let (ok, out, err) = hoppin(&["hop", "import", path.to_str().unwrap()]);
    assert!(ok, "{out}{err}");
    let definition = dir.join("formula.hoppin.toml");
    let (ok, out, err) = hoppin(&["run", definition.to_str().unwrap()]);
    assert!(ok, "{out}{err}");
    let output = std::fs::read_to_string(dir.join("out.csv")).unwrap();
    let mut csv = csv::Reader::from_reader(output.as_bytes());
    let rows: Vec<_> = csv.records().map(Result::unwrap).collect();
    let numbers: Vec<_> = rows.iter().map(|r| r.get(1).unwrap()).collect();
    assert_eq!(numbers, ["-2", "-1", "2", "3", "0"]);
    assert_eq!(rows[4].get(2), Some("N"));
    assert_eq!(rows[4].get(3), Some("Y"));
    std::fs::remove_dir_all(dir).unwrap();
}

fn checked_local_input(project: &std::path::Path, pipeline: &std::path::Path, file: &str) -> bool {
    let (base, relative) = match file.strip_prefix("${PROJECT_HOME}/") {
        Some(relative) => (project, relative),
        None => (pipeline.parent().unwrap(), file),
    };
    // A file pattern is checked by the folder it starts from.
    let relative = match relative.find(['*', '?']) {
        Some(at) if relative[at..].contains("..") => return false,
        Some(at) => relative[..at]
            .rsplit_once('/')
            .map_or(".", |(folder, _)| folder),
        None => relative,
    };
    !relative.contains("${")
        && !relative.contains("://")
        && !std::path::Path::new(relative).is_absolute()
        && base
            .join(relative)
            .canonicalize()
            .is_ok_and(|p| p.starts_with(project))
}

#[test]
fn official_input_guard_rejects_escape_and_unresolved_paths() {
    let project = std::env::temp_dir().canonicalize().unwrap();
    let pipeline = project.join("pipeline.toml");
    assert!(checked_local_input(&project, &pipeline, "."));
    assert!(!checked_local_input(&project, &pipeline, "../../"));
    assert!(!checked_local_input(
        &project,
        &pipeline,
        "${UNRESOLVED}/data.csv"
    ));
    assert!(!checked_local_input(
        &project,
        &pipeline,
        "https://example.com/data.csv"
    ));
}

// The selected official tests are copied and checked before execution: test
// runs execute pipelines, so a changed corpus must not introduce side effects.
fn checked_official_import(project: &std::path::Path, name: &str) -> PathBuf {
    use hoppin_engine::definition::{self, StepKind};
    let project = project.canonicalize().unwrap();
    let tests = project.join("metadata/unit-test");
    let input = tests.join(format!("{name}.json"));
    let json: serde_json::Value = serde_json::from_slice(&std::fs::read(&input).unwrap()).unwrap();
    let pipeline = json["pipeline_filename"]
        .as_str()
        .expect("pipeline filename");
    assert!(!pipeline.contains("${") && !pipeline.contains("://"));
    let original = project.join(pipeline).canonicalize().unwrap();
    assert!(original.starts_with(&project));
    let hop = hoppin_hop::model::HopFile::read(&original).unwrap();
    let allowed_hop = [
        "Dummy",
        "DataGrid",
        "SelectValues",
        "CSVInput",
        "Formula",
        "MergeRows",
        "YamlInput",
        "TextFileInput2",
        "Validator",
        "FieldSplitter",
        "ConcatFields",
        "Normaliser",
        "FilterRows",
        "ExcelInput",
        "GroupBy",
        "AnalyticQuery",
        "Calculator",
        "RowGenerator",
        "MergeJoin",
        "SplitFieldToRows3",
        "SortRows",
        "StreamLookup",
        "IfNull",
        "ReplaceString",
        "RegexEval",
        "StringOperations",
        "ValueMapper",
        "MaskFields",
        "getXMLData",
        "JsonInput",
        "Append",
        "Coalesce",
        "Denormaliser",
        "CloneRow",
        "JoinRows",
        "ScriptValueMod",
        "CheckSum",
        "MemoryGroupBy",
        "NullIf",
        "StringCut",
        "RepeatFields",
        "SortedMerge",
        "Sequence",
        "PropertyInput",
        "Abort",
        "LoadFileInput",
        "DataSetInput",
        "CreditCardValidator",
        "StreamSchema",
        "SortedSchemaMerge",
        "JsonNormalizeInput",
        "Flattener",
        "GetVariable",
        "Constant",
        "NumberRange",
        "SwitchCase",
        "SetValueField",
        "SetValueConstant",
        "Unique",
        "UniqueRowsByHashSet",
        "DetectEmptyStream",
        "FieldsChangeSequence",
        "JavaFilter",
        "MultiwayMergeJoin",
    ];
    assert!(
        hop.steps
            .iter()
            .all(|step| allowed_hop.contains(&step.type_id.as_str()) && step.runs.is_empty()),
        "{name}: unsafe Hop transform"
    );
    let (ok, out, err) = hoppin(&["hop", "import", "--force", input.to_str().unwrap()]);
    assert!(ok, "{name}: {out}{err}");
    let imported = tests.join(format!("{name}.test.toml"));
    let test = hoppin_engine::unit_test::read(&imported).unwrap();
    assert!(test.parameters.iter().all(|(key, _)| key != "PROJECT_HOME"));
    for data in test.input.iter().chain(&test.expect) {
        assert!(!data.file.contains("${") && !data.file.contains("://"));
        assert!(
            tests
                .join(&data.file)
                .canonicalize()
                .unwrap()
                .starts_with(&project)
        );
    }
    let pipeline_path = tests.join(&test.pipeline).canonicalize().unwrap();
    assert!(pipeline_path.starts_with(&project));
    let def = definition::read(&pipeline_path).unwrap();
    let safe = [
        "pass",
        "data-grid",
        "calc",
        "cast",
        "csv-input",
        "filter",
        "remove",
        "csv-fields",
        "join",
        "sort",
        "diff",
        "select",
        "rename",
        "map",
        "json-input",
        "group-by",
        "unpivot",
        "excel-input",
        "split",
        "window",
        "split-rows",
        "lookup",
        "if-null",
        "clone-rows",
        "validate",
        "mask",
        "append",
        "pivot",
        "hop-pivot",
        "yaml-fields",
        "xml-input",
        "repeat",
        "if-null-type",
        "constant",
        "unique",
        "number-range",
        "set-value-field",
        "set-constant",
        "copy-field",
        "field-split",
        "sequence",
        "aggregate",
        "detect-empty",
        "fuzzy-match",
        "hop-field-split",
        "split-fields",
        "replace",
        "union",
        "normalise",
        "flatten",
        "closure",
        "dynamic-constant",
        "sequence",
        "properties-input",
        "abort",
        "file-list",
    ];
    for step in &def.steps {
        assert!(
            safe.contains(&step.kind.type_name()),
            "{name}: unsafe step {}",
            step.kind.type_name()
        );
        let file = match &step.kind {
            StepKind::CsvInput { file, .. }
            | StepKind::ExcelInput { file, .. }
            | StepKind::JsonInput { file, .. }
            | StepKind::XmlInput { file, .. }
            | StepKind::PropertiesInput { file, .. } => Some(file),
            _ => None,
        };
        if let Some(file) = file {
            assert!(
                checked_local_input(&project, &pipeline_path, file),
                "{name}: input must be inside the copied project"
            );
        }
        if let StepKind::FileList { folder, .. } = &step.kind {
            let relative = folder
                .strip_prefix("${PROJECT_HOME}/")
                .expect("project-local folder");
            assert!(!relative.contains("${") && !relative.contains("://"));
            assert!(
                project
                    .join(relative)
                    .canonicalize()
                    .unwrap()
                    .starts_with(&project)
            );
        }
    }
    imported
}

fn run_checked_official(project: &std::path::Path, name: &str) {
    let imported = checked_official_import(project, name);
    let project_param = format!("PROJECT_HOME={}", project.display());
    let (ok, out, err) = hoppin(&[
        "test",
        "--param",
        &project_param,
        imported.to_str().unwrap(),
    ]);
    assert!(ok, "{name}: {out}{err}");
}

#[test]
#[ignore = "requires HOPPIN_HOP_TRANSFORMS pointing to the pinned Hop transforms project"]
fn hop_calculator_week_official_golden_tests() {
    let source = PathBuf::from(
        std::env::var_os("HOPPIN_HOP_TRANSFORMS").expect("set HOPPIN_HOP_TRANSFORMS"),
    );
    let dir = std::env::temp_dir().join(format!("hoppin-hop-week-golden-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    copy_dir(&source, &dir);
    run_checked_official(&dir, "0011-calculator-dates UNIT");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
#[ignore = "requires HOPPIN_HOP_TRANSFORMS pointing to the pinned Hop transforms project"]
fn hop_calculator_jde_official_golden_tests() {
    let source = PathBuf::from(
        std::env::var_os("HOPPIN_HOP_TRANSFORMS").expect("set HOPPIN_HOP_TRANSFORMS"),
    );
    let dir = std::env::temp_dir().join(format!("hoppin-hop-jde-golden-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    copy_dir(&source, &dir);
    run_checked_official(&dir, "0011-calculator-jde-julian UNIT");
    std::fs::remove_dir_all(dir).unwrap();
}

/// The 0108 verification pipeline reads the output of this earlier pipeline.
/// Check the source and converted steps before allowing its one local output.
fn prepare_0108_dataset(project: &std::path::Path) {
    use hoppin_engine::definition::{self, StepKind};
    let input = project.join("0108-data-set-output-generate.hpl");
    let source = hoppin_hop::model::HopFile::read(&input).unwrap();
    assert!(
        source.steps.iter().all(
            |s| ["DataGrid", "DataSetOutput"].contains(&s.type_id.as_str()) && s.runs.is_empty()
        )
    );
    let (ok, out, err) = hoppin(&["hop", "import", "--force", input.to_str().unwrap()]);
    assert!(ok, "{out}{err}");
    let def_path = project.join("0108-data-set-output-generate.hoppin.toml");
    let def = definition::read(&def_path).unwrap();
    let mut outputs = 0;
    for step in &def.steps {
        match &step.kind {
            StepKind::CsvOutput { file, .. } => {
                assert_eq!(file, "output/0108-data-set-output/0108-data-set-output.csv");
                outputs += 1;
            }
            other => assert!(["data-grid", "cast", "select"].contains(&other.type_name())),
        }
    }
    assert_eq!(outputs, 1);
    let root = project.canonicalize().unwrap();
    let mut parent = root.clone();
    for component in ["output", "0108-data-set-output"] {
        parent.push(component);
        match std::fs::create_dir(&parent) {
            Ok(()) => (),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
            Err(e) => panic!("cannot create output directory: {e}"),
        }
        assert!(
            !std::fs::symlink_metadata(&parent)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert!(parent.canonicalize().unwrap().starts_with(&root));
    }
    let (ok, out, err) = hoppin(&["run", def_path.to_str().unwrap()]);
    assert!(ok, "{out}{err}");
}

#[test]
fn official_golden_guard_rejects_pipeline_executor_before_import() {
    let dir = std::env::temp_dir().join(format!("hoppin-hop-golden-guard-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("metadata/unit-test")).unwrap();
    std::fs::write(dir.join("bad.hpl"), r#"<pipeline><info><name>bad</name></info><transform><name>run</name><type>PipelineExecutor</type><filename>/tmp/never-run.hpl</filename></transform></pipeline>"#).unwrap();
    std::fs::write(
        dir.join("metadata/unit-test/bad.json"),
        r#"{"pipeline_filename":"bad.hpl"}"#,
    )
    .unwrap();
    assert!(std::panic::catch_unwind(|| checked_official_import(&dir, "bad")).is_err());
    assert!(!dir.join("bad.hoppin.toml").exists());
    assert!(!dir.join("metadata/unit-test/bad.test.toml").exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
#[ignore = "requires HOPPIN_HOP_TRANSFORMS pointing to the pinned Hop transforms project"]
fn hop_timestamp_error_official_golden_tests() {
    let source = PathBuf::from(
        std::env::var_os("HOPPIN_HOP_TRANSFORMS").expect("set HOPPIN_HOP_TRANSFORMS"),
    );
    let dir = std::env::temp_dir().join(format!(
        "hoppin-hop-timestamp-errors-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    copy_dir(&source, &dir);
    run_checked_official(&dir, "0084-string-to-timestamp-6306 UNIT");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
#[ignore = "requires HOPPIN_HOP_TRANSFORMS pointing to the pinned Hop transforms project"]
fn hop_official_system_info_datetime_pipeline() {
    let source = PathBuf::from(
        std::env::var_os("HOPPIN_HOP_TRANSFORMS").expect("set HOPPIN_HOP_TRANSFORMS"),
    );
    let dir = std::env::temp_dir().join(format!(
        "hoppin-hop-system-info-official-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    copy_dir(&source, &dir);
    let workflow = dir.join("main-0042-formula-datetime.hwf");
    let (ok, out, err) = hoppin(&["hop", "import", workflow.to_str().unwrap()]);
    assert!(ok, "{out}{err}");
    let pipeline = dir.join("0042-formula-datetime.hoppin.toml");
    let (ok, out, err) = hoppin(&["run", "--json", pipeline.to_str().unwrap()]);
    assert!(ok, "{out}{err}");
    let report: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(report["status"], "success", "{report}");
    assert_eq!(report["rows_rejected"], 0, "{report}");
    let steps = report["steps"].as_array().unwrap();
    let named = |name: &str| steps.iter().find(|step| step["name"] == name).unwrap();
    assert_eq!(named("Verify")["rows_out"], 1, "{report}");
    assert_eq!(named("Invalid")["rows_in"], 0, "{report}");
    assert_eq!(named("Valid")["rows_in"], 1, "{report}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
#[ignore = "requires HOPPIN_HOP_TRANSFORMS pointing to the pinned Hop transforms project"]
fn hop_formula_official_golden_tests() {
    let source = PathBuf::from(
        std::env::var_os("HOPPIN_HOP_TRANSFORMS").expect("set HOPPIN_HOP_TRANSFORMS"),
    );
    let dir =
        std::env::temp_dir().join(format!("hoppin-hop-formula-golden-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    copy_dir(&source, &dir);
    let tests = dir.join("metadata/unit-test");
    for name in [
        "0042-formula-basic-computations UNIT",
        "0042-formula-logical UNIT",
        "0042-formula-logical-error UNIT",
        "0042-formula-nested-replace UNIT",
        "0042-formula-use-fields-created-in-previous-formula UNIT",
    ] {
        let input = tests.join(format!("{name}.json"));
        let (ok, out, err) = hoppin(&["hop", "import", input.to_str().unwrap()]);
        assert!(ok, "{name}: {out}{err}");
        let imported = tests.join(format!("{name}.test.toml"));
        let (ok, out, err) = hoppin(&["test", imported.to_str().unwrap()]);
        assert!(ok, "{name}: {out}{err}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
#[ignore = "requires HOPPIN_HOP_TRANSFORMS pointing to the pinned Hop transforms project"]
fn hop_yaml_official_golden_tests() {
    let source = PathBuf::from(
        std::env::var_os("HOPPIN_HOP_TRANSFORMS").expect("set HOPPIN_HOP_TRANSFORMS"),
    );
    let dir = std::env::temp_dir().join(format!("hoppin-hop-yaml-golden-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    copy_dir(&source, &dir);
    let tests = dir.join("metadata/unit-test");
    for name in [
        "0088-yaml-input-validate UNIT",
        "0088-yaml-input-list-validate UNIT",
        "0088-yaml-input-multi-level UNIT",
        "0088-yaml-input-multidoc-validate UNIT",
        "0088-yaml-input-field-validate UNIT",
    ] {
        let input = tests.join(format!("{name}.json"));
        let (ok, out, err) = hoppin(&["hop", "import", input.to_str().unwrap()]);
        assert!(ok, "{name}: {out}{err}");
        let imported = tests.join(format!("{name}.test.toml"));
        let (ok, out, err) = hoppin(&["test", imported.to_str().unwrap()]);
        assert!(ok, "{name}: {out}{err}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn import_yaml_field_with_array_path_and_preserve_input() {
    let dir = std::env::temp_dir().join(format!(
        "hoppin-hop-yaml-field-wildcard-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("yaml-field.hpl");
    let xml = r#"<pipeline><info><name>YAML field</name></info>
<order><hop><from>grid</from><to>yaml</to><enabled>Y</enabled></hop><hop><from>yaml</from><to>out</to><enabled>Y</enabled></hop></order>
<transform><name>grid</name><type>DataGrid</type><fields>
<field><name>id</name><type>Integer</type></field><field><name>doc</name><type>String</type></field></fields>
<data><line><item>7</item><item>items: [{name: Tokyo}, {name: Osaka}]</item></line></data></transform>
<transform><name>yaml</name><type>YamlInput</type><IsInFields>Y</IsInFields><IsAFile>N</IsAFile><YamlField>doc</YamlField><fields>
<field><name>city</name><path>$.items[*].name</path><type>String</type></field></fields></transform>
<transform><name>out</name><type>TextFileOutput</type><file><name>result</name><extention>csv</extention></file><separator>,</separator><enclosure>"</enclosure><enclosure_fix_disabled>N</enclosure_fix_disabled><header>Y</header></transform>
</pipeline>"#;
    std::fs::write(&path, xml).unwrap();
    let (ok, stdout, stderr) = hoppin(&["hop", "import", path.to_str().unwrap()]);
    assert!(ok, "{stdout}{stderr}");
    let definition = dir.join("yaml-field.hoppin.toml");
    let (ok, stdout, stderr) = hoppin(&["run", definition.to_str().unwrap()]);
    assert!(ok, "{stdout}{stderr}");
    let output = std::fs::read_to_string(dir.join("result.csv")).unwrap();
    let mut csv = csv::Reader::from_reader(output.as_bytes());
    assert_eq!(
        csv.headers().unwrap().iter().collect::<Vec<_>>(),
        ["id", "doc", "city"]
    );
    let rows: Vec<_> = csv.records().map(Result::unwrap).collect();
    assert_eq!(rows.len(), 2);
    assert_eq!((rows[0].get(0), rows[0].get(2)), (Some("7"), Some("Tokyo")));
    assert_eq!((rows[1].get(0), rows[1].get(2)), (Some("7"), Some("Osaka")));
    let invalid = dir.join("invalid.hpl");
    std::fs::write(
        &invalid,
        xml.replace("$.items[*].name", "$.items[?(@.name)].name"),
    )
    .unwrap();
    let (ok, _, _) = hoppin(&["hop", "import", invalid.to_str().unwrap()]);
    assert!(!ok);
    assert!(!dir.join("invalid.hoppin.toml").exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
#[ignore = "requires HOPPIN_HOP_TRANSFORMS pointing to the pinned Hop transforms project"]
fn hop_calculator_base64_official_golden_test() {
    let source = PathBuf::from(
        std::env::var_os("HOPPIN_HOP_TRANSFORMS").expect("set HOPPIN_HOP_TRANSFORMS"),
    );
    let dir = std::env::temp_dir().join(format!(
        "hoppin-hop-calculator-golden-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    copy_dir(&source, &dir);
    let input = dir.join("metadata/unit-test/0011-calculator-base64 UNIT.json");
    let (ok, out, err) = hoppin(&["hop", "import", input.to_str().unwrap()]);
    assert!(ok, "{out}{err}");
    let imported = dir.join("metadata/unit-test/0011-calculator-base64 UNIT.test.toml");
    let (ok, out, err) = hoppin(&["test", imported.to_str().unwrap()]);
    assert!(ok, "{out}{err}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
#[ignore = "requires HOPPIN_HOP_TRANSFORMS pointing to the pinned Hop transforms project"]
fn hop_string_operations_official_golden_test() {
    let source = PathBuf::from(
        std::env::var_os("HOPPIN_HOP_TRANSFORMS").expect("set HOPPIN_HOP_TRANSFORMS"),
    );
    let dir = std::env::temp_dir().join(format!(
        "hoppin-hop-string-operations-golden-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    copy_dir(&source, &dir);
    run_checked_official(&dir, "0086-string-operations UNIT");
    std::fs::remove_dir_all(dir).unwrap();
}

/// A curated set of independent Hop unit tests with no external input/output
/// transforms. Run only against a copied pinned project: test runs execute the
/// pipeline, so the list must not contain database, shell, network or file sinks.
#[test]
#[ignore = "requires HOPPIN_HOP_TRANSFORMS pointing to the pinned Hop transforms project"]
fn hop_pure_transforms_official_golden_tests() {
    let source = PathBuf::from(
        std::env::var_os("HOPPIN_HOP_TRANSFORMS").expect("set HOPPIN_HOP_TRANSFORMS"),
    );
    let dir = std::env::temp_dir().join(format!("hoppin-hop-pure-golden-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    copy_dir(&source, &dir);
    for name in [
        "0003-field-splitter-delimiter UNIT",
        "0003-field-splitter-id UNIT",
        "0003-field-splitter-keep-field UNIT",
        "0006-groupby-ignore-aggregate UNIT",
        "0007-analytic-query-no-group UNIT",
        "0007-analytic-query-with-group UNIT",
        "0008-append UNIT",
        "0011-calculator-base64 UNIT",
        "0011-calculator-basics UNIT",
        "0013-row-generator UNIT",
        "0014-merge-join UNIT",
        "0014-merge-join-double-fields UNIT",
        "0016-coalesce-fields UNIT",
        "0019-split-field-to-rows-basic UNIT",
        "0019-split-field-to-rows-enclosure UNIT",
        "0020-row-normaliser-mixed-types UNIT",
        "0020-row-normaliser-multiple-targets UNIT",
        "0020-row-normaliser-single-target UNIT",
        "0021-row-denormaliser UNIT",
        "0022-stream-lookup UNIT",
        "0022-stream-lookup-default-variables UNIT",
        "0024-if-null-all-fields UNIT",
        "0024-if-null-specific-fields UNIT",
        "0026-replace-in-string UNIT",
        "0026-replace-in-string-with-backslash UNIT",
        "0030-data-grid UNIT",
        "0033-clone-row UNIT",
        "0036-rows-filter-disabled-hop UNIT",
        "0042-formula-basic-computations UNIT",
        "0042-formula-logical UNIT",
        "0042-formula-logical-error UNIT",
        "0042-formula-nested-replace UNIT",
        "0042-formula-use-fields-created-in-previous-formula UNIT",
        "0044-join-rows UNIT",
        "0045-value-mapper UNIT",
        "0045-value-mapper-empty-string UNIT",
        "0057-filter-rows-basic-old UNIT",
        "0067-data-validator-allowed UNIT",
        "0067-data-validator-numeric UNIT",
        "0074-selet-values-metadata-rounding-type UNIT",
        "0076-concat-fields-with-enclosure UNIT",
        "0077-merge-rows UNIT",
        "0077-merge-rows-align UNIT",
        "0077-merge-rows-align-off UNIT",
        "0077-merge-rows-diff UNIT",
        "0077-merge-rows-passthrough UNIT",
        "0087-javascript-replaced-field-8724 UNIT",
        "0088-yaml-input-field-validate UNIT",
        "0090-sort-rows UNIT",
        "0114-vector-conversions UNIT",
        "0119-mask-fields UNIT",
        "0120-mask-fields-normalize UNIT",
    ] {
        run_checked_official(&dir, name);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
#[ignore = "requires HOPPIN_HOP_TRANSFORMS pointing to the pinned Hop transforms project"]
fn hop_local_inputs_official_golden_tests() {
    let source = PathBuf::from(
        std::env::var_os("HOPPIN_HOP_TRANSFORMS").expect("set HOPPIN_HOP_TRANSFORMS"),
    );
    let dir = std::env::temp_dir().join(format!("hoppin-hop-local-golden-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    copy_dir(&source, &dir);
    for name in [
        "0004-concat-fields UNIT",
        "0004-concat-some-fields UNIT",
        "0006-groupby-no-group UNIT",
        "0039-csv-input-utf-bom UNIT",
        "0040-text-file-input-utf-bom UNIT",
        "0053-excel-input-ods-basic UNIT",
        "0053-excel-input-xls-basic UNIT",
        "0053-excel-input-xlsx-basic UNIT",
        "0057-filter-rows-basic UNIT",
        "0074-select-values-metadata UNIT",
        "0074-select-values-remove UNIT",
        "0074-select-values-select-alter UNIT",
        "0088-yaml-input-list-validate UNIT",
        "0088-yaml-input-multi-level UNIT",
        "0088-yaml-input-multidoc-validate UNIT",
        "0088-yaml-input-validate UNIT",
        "0116-vector-lazy-conversion UNIT",
    ] {
        run_checked_official(&dir, name);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
#[ignore = "requires HOPPIN_HOP_TRANSFORMS and sibling pinned Hop integration projects"]
fn hop_other_projects_official_golden_tests() {
    let source = PathBuf::from(
        std::env::var_os("HOPPIN_HOP_TRANSFORMS").expect("set HOPPIN_HOP_TRANSFORMS"),
    );
    let projects = source.parent().expect("integration-tests directory");
    let dir = std::env::temp_dir().join(format!("hoppin-hop-other-golden-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for project in ["json", "xml", "partitioning"] {
        copy_dir(&projects.join(project), &dir.join(project));
    }
    for (project, name) in [
        ("json", "0007-json-input-json-value UNIT"),
        ("xml", "0010-get-data-from-xml UNIT"),
        ("xml", "0023-get-data-from-xml-attribute-element-type UNIT"),
        ("partitioning", "0007-partitioned-unit-test UNIT"),
    ] {
        run_checked_official(&dir.join(project), name);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

fn golden_regressions(
    reference: &[serde_json::Value],
    results: &[serde_json::Value],
) -> Vec<String> {
    reference
        .iter()
        .filter(|previous| previous["status"] == "matched")
        .filter(|previous| {
            !results.iter().any(|current| {
                current["path"] == previous["path"] && current["status"] == "matched"
            })
        })
        .map(|case| case["path"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn golden_regressions_include_failures_skips_and_missing_cases() {
    let previous = serde_json::json!([
        {"path":"a", "status":"matched"}, {"path":"b", "status":"matched"},
        {"path":"c", "status":"matched"}, {"path":"d", "status":"failed"}
    ]);
    let current = serde_json::json!([
        {"path":"a", "status":"failed"}, {"path":"b", "status":"not_run"},
        {"path":"d", "status":"failed"}
    ]);
    assert_eq!(
        golden_regressions(previous.as_array().unwrap(), current.as_array().unwrap()),
        ["a", "b", "c"]
    );
}

/// Exercise the fixed v0.8.3 import cohort only after the same checks as the
/// curated suite. A rejected or unimportable case remains explicitly untested.
#[test]
#[ignore = "requires HOPPIN_HOP_TRANSFORMS and HOPPIN_FIXED_RESULTS"]
fn hop_fixed_083_output_comparison() {
    let source = PathBuf::from(std::env::var_os("HOPPIN_HOP_TRANSFORMS").unwrap());
    let output = PathBuf::from(std::env::var_os("HOPPIN_FIXED_RESULTS").unwrap());
    let inventory: serde_json::Value = serde_json::from_str(include_str!(
        "../../../fixtures/hop/coverage/0.8.3-golden-inventory.json"
    ))
    .unwrap();
    let mut results = Vec::new();
    for case in inventory["cases"].as_array().unwrap() {
        if case["pipeline_imported"].as_bool() != Some(true) {
            continue;
        }
        let path = case["path"].as_str().unwrap();
        let name = path
            .strip_prefix("metadata/unit-test/")
            .unwrap()
            .strip_suffix(".json")
            .unwrap();
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("hoppin-fixed-{}-{stamp}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let project = dir.join("transforms");
        copy_dir(&source, &project);
        let checked = std::panic::catch_unwind(|| {
            if name == "0108-data-set-output-verify UNIT" {
                prepare_0108_dataset(&project);
            }
            checked_official_import(&project, name)
        });
        let entry = match checked {
            Ok(imported) => {
                let project_param = format!("PROJECT_HOME={}", project.display());
                let (ok, out, err) = hoppin(&[
                    "test",
                    "--param",
                    &project_param,
                    imported.to_str().unwrap(),
                ]);
                serde_json::json!({"path": path, "status": if ok { "matched" } else { "failed" }, "output": out, "error": err})
            }
            Err(error) => {
                let reason = error
                    .downcast_ref::<String>()
                    .cloned()
                    .or_else(|| error.downcast_ref::<&str>().map(|s| (*s).to_owned()))
                    .unwrap_or_else(|| "import or safety check panicked".to_owned());
                serde_json::json!({"path": path, "status": "not_run", "reason": reason})
            }
        };
        results.push(entry);
        std::fs::remove_dir_all(dir).unwrap();
    }
    assert_eq!(results.len(), 89);
    let matched = results.iter().filter(|r| r["status"] == "matched").count();
    let failed = results.iter().filter(|r| r["status"] == "failed").count();
    let not_run = results.len() - matched - failed;
    let reference: serde_json::Value = serde_json::from_str(include_str!(
        "../../../fixtures/hop/coverage/0.8.4-golden-output.json"
    ))
    .unwrap();
    let regressions = golden_regressions(reference["cases"].as_array().unwrap(), &results);
    std::fs::write(
        output,
        serde_json::to_vec_pretty(&serde_json::json!({
            "cohort": "v0.8.3 isolated imports", "total": results.len(),
            "matched": matched, "failed": failed, "not_run": not_run,
            "matched_all_rate": matched as f64 / results.len() as f64,
            "matched_executed_rate": if matched + failed > 0 { Some(matched as f64 / (matched + failed) as f64) } else { None },
            "regressions": regressions, "results": results
        }))
        .unwrap(),
    )
    .unwrap();
    assert!(
        regressions.is_empty(),
        "previously matching cases regressed: {regressions:?}"
    );
}

#[test]
#[ignore = "requires HOPPIN_HOP_TRANSFORMS pointing to the pinned Hop transforms project"]
fn hop_get_file_names_exclusion_official_pipeline() {
    let source = PathBuf::from(
        std::env::var_os("HOPPIN_HOP_TRANSFORMS").expect("set HOPPIN_HOP_TRANSFORMS"),
    );
    let pipeline_name = "0038-getfilenames-excludemask.hpl";
    let hop = hoppin_hop::model::HopFile::read(&source.join(pipeline_name)).unwrap();
    let allowed = ["GetFileNames", "FilterRows", "Abort", "GroupBy", "Dummy"];
    assert!(
        hop.steps
            .iter()
            .all(|s| allowed.contains(&s.type_id.as_str()) && s.runs.is_empty())
    );
    let listing = hop
        .steps
        .iter()
        .find(|s| s.type_id == "GetFileNames")
        .unwrap();
    let files: Vec<_> = listing.element.children_named("file").collect();
    assert_eq!(files.len(), 1);
    assert_eq!(
        files[0].text_of("name"),
        Some("${PROJECT_HOME}/files/getfilenames-tree")
    );
    assert_eq!(files[0].text_of("exclude_filemask"), Some(r".*\.csv"));
    let dir =
        std::env::temp_dir().join(format!("hoppin-hop-file-exclusion-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("files")).unwrap();
    std::fs::copy(source.join(pipeline_name), dir.join(pipeline_name)).unwrap();
    copy_dir(
        &source.join("files/getfilenames-tree"),
        &dir.join("files/getfilenames-tree"),
    );
    let (ok, out, err) = hoppin(&["hop", "import", dir.join(pipeline_name).to_str().unwrap()]);
    assert!(ok, "{out}{err}");
    let imported = dir.join("0038-getfilenames-excludemask.hoppin.toml");
    let project_param = format!("PROJECT_HOME={}", dir.display());
    let (ok, out, err) = hoppin(&["run", "--param", &project_param, imported.to_str().unwrap()]);
    assert!(ok, "{out}{err}");
    assert!(out.contains("2 rows read"), "{out}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
#[ignore = "requires HOPPIN_HOP_TRANSFORMS pointing to the pinned Hop transforms project"]
fn hop_regex_eval_official_golden_tests() {
    let source = PathBuf::from(
        std::env::var_os("HOPPIN_HOP_TRANSFORMS").expect("set HOPPIN_HOP_TRANSFORMS"),
    );
    let dir = std::env::temp_dir().join(format!("hoppin-hop-regex-golden-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    copy_dir(&source, &dir);
    run_checked_official(&dir, "0089-regex-eval UNIT");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
#[ignore = "requires HOPPIN_HOP_ACTIONS pointing to the pinned Hop actions project"]
fn hop_official_child_wait_timeout_branches() {
    let source =
        PathBuf::from(std::env::var_os("HOPPIN_HOP_ACTIONS").expect("set HOPPIN_HOP_ACTIONS"));
    let dir = std::env::temp_dir().join(format!("hoppin-hop-child-timeout-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for name in [
        "main-0022-wait-timeout.hwf",
        "0022-slow-pipeline.hpl",
        "0022-fast-pipeline.hpl",
        "0022-slow-workflow.hwf",
        "0022-fast-workflow.hwf",
    ] {
        let text = std::fs::read_to_string(source.join(name)).unwrap();
        std::fs::write(
            dir.join(name),
            text.replace("${PROJECT_HOME}", "${Internal.Entry.Current.Folder}"),
        )
        .unwrap();
    }
    let path = dir.join("main-0022-wait-timeout.hwf");
    let (ok, _, err) = hoppin(&["hop", "import", path.to_str().unwrap()]);
    assert!(ok, "{err}");
    let imported = dir.join("main-0022-wait-timeout.hoppin.toml");
    let (ok, out, err) = hoppin(&["run", imported.to_str().unwrap()]);
    assert!(ok, "{out}\n{err}");
    for expected in [
        "pipeline times out (pipeline) FAILED",
        "workflow times out (workflow) FAILED",
    ] {
        assert!(err.contains(expected), "{expected}\n{out}\n{err}");
    }
    for expected in [
        "pipeline completes in time (pipeline) ok",
        "workflow completes in time (workflow) ok",
        "Success (success) ok",
    ] {
        assert!(out.contains(expected), "{expected}\n{out}\n{err}");
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn hop_timed_parent_cancels_cooperative_detached_grandchild() {
    let source =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/hop/nested-timeout");
    let dir = std::env::temp_dir().join(format!("hoppin-hop-grandchild-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for name in ["parent.hwf", "middle.hwf", "grand.hwf"] {
        std::fs::copy(source.join(name), dir.join(name)).unwrap();
    }
    let (ok, out, err) = hoppin(&["hop", "import", dir.join("parent.hwf").to_str().unwrap()]);
    assert!(ok, "{out}\n{err}");
    let (ok, out, err) = hoppin(&["run", dir.join("parent.hoppin.toml").to_str().unwrap()]);
    assert!(ok, "{out}\n{err}");
    assert!(err.contains("timed (workflow) FAILED"), "{out}\n{err}");
    assert!(
        dir.join("started.txt").is_file(),
        "grandchild never started"
    );
    assert!(
        !dir.join("late.txt").exists(),
        "cancelled grandchild wrote late output"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn fallback_policy_stages_candidates_and_stops_before_copy_on_failure() {
    use sha2::{Digest, Sha256};
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::time::{Duration, Instant};
    let dir = std::env::temp_dir().join(format!("hoppin-fallback-policy-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let input = |name: &str| {
        format!(
            r#"<pipeline><info><name>{name}</name></info><order>
      <hop><from>input</from><to>output</to><enabled>Y</enabled></hop></order>
      <transform><name>input</name><type>TextFileInput2</type><header>Y</header><separator>,</separator>
      <file><name>{name}.csv</name></file><fields><field><name>code</name><type>String</type></field></fields></transform>
      <transform><name>output</name><type>TextFileOutput</type><format>Unix</format><separator>,</separator><enclosure>"</enclosure><header>Y</header>
      <file><name>s3://example-bucket/old.csv</name><extention/></file></transform></pipeline>"#
        )
    };
    std::fs::write(dir.join("primary.hpl"), input("primary")).unwrap();
    std::fs::write(dir.join("fallback.hpl"), input("fallback")).unwrap();
    std::fs::write(dir.join("primary.csv"), "code\n").unwrap();
    std::fs::write(dir.join("fallback.csv"), "code\n").unwrap();
    std::fs::write(dir.join("copy.hpl"), r#"<pipeline><info><name>copy</name></info><order>
      <hop><from>trigger</from><to>sql</to><enabled>Y</enabled></hop></order>
      <transform><name>trigger</name><type>RowGenerator</type><fields/><limit>1</limit></transform>
      <transform><name>sql</name><type>ExecSQL</type><connection>DEMO</connection>
      <sql>COPY INTO T FROM 's3://example-bucket/old.csv'</sql><execute_each_row>N</execute_each_row>
      <single_statement>Y</single_statement><replace_variables>Y</replace_variables></transform></pipeline>"#).unwrap();
    std::fs::write(dir.join("main.hwf"), r#"<workflow><name>main</name><actions>
      <action><name>Start</name><type>SPECIAL</type><start>Y</start></action>
      <action><name>primary</name><type>PIPELINE</type><filename>primary.hpl</filename><wait_until_finished>Y</wait_until_finished></action>
      <action><name>fallback</name><type>PIPELINE</type><filename>fallback.hpl</filename><wait_until_finished>Y</wait_until_finished></action>
      <action><name>copy</name><type>PIPELINE</type><filename>copy.hpl</filename><wait_until_finished>Y</wait_until_finished></action>
      <action><name>failed</name><type>ABORT</type></action></actions><hops>
      <hop><from>Start</from><to>primary</to><enabled>Y</enabled><unconditional>Y</unconditional></hop>
      <hop><from>primary</from><to>copy</to><enabled>Y</enabled><evaluation>Y</evaluation></hop>
      <hop><from>primary</from><to>fallback</to><enabled>Y</enabled><evaluation>N</evaluation></hop>
      <hop><from>fallback</from><to>copy</to><enabled>Y</enabled><evaluation>Y</evaluation></hop>
      <hop><from>fallback</from><to>failed</to><enabled>Y</enabled><evaluation>N</evaluation></hop>
      </hops></workflow>"#).unwrap();
    std::fs::write(
        dir.join("env.json"),
        r#"{"variables":[{"name":"DEMO_URL","value":"snowflake://"}]}"#,
    )
    .unwrap();
    std::fs::write(dir.join("policy.json"), r#"{"pairs":[{"workflow":"main.hwf","primary":"primary","fallback":"fallback","primary_pipeline":"primary.hpl","fallback_pipeline":"fallback.hpl","sql_action":"copy","sql_pipeline":"copy.hpl","published_uri":"s3://example-bucket/runs/${YYYYMM}/${HOPPIN_WORKFLOW_RUN_ID}/data.csv"}]}"#).unwrap();
    let policy = dir.join("policy.json");
    let manifest = dir.join("manifest.json");
    let hash: String = Sha256::digest(b"code\n00123\n")
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let manifest_data = serde_json::json!({"inputs":[
        {"pipeline":"primary.hpl","step":"input","files":{"primary.csv":{"rows":1,"sha256":hash}}},
        {"pipeline":"fallback.hpl","step":"input","files":{"fallback.csv":{"rows":1,"sha256":hash}}}
    ]});
    std::fs::write(&manifest, manifest_data.to_string()).unwrap();
    let env = dir.join("env.json");
    let (ok, out, err) = hoppin(&[
        "hop",
        "import",
        "--json",
        "--fallback-policy",
        policy.to_str().unwrap(),
        "--csv-manifest",
        manifest.to_str().unwrap(),
        "--env",
        env.to_str().unwrap(),
        dir.to_str().unwrap(),
    ]);
    assert!(ok, "{out} {err}");
    for name in ["primary", "fallback"] {
        assert!(
            std::fs::read_to_string(dir.join(format!("{name}.hoppin.toml")))
                .unwrap()
                .contains("expected-files")
        );
    }
    let flow = std::fs::read_to_string(dir.join("main.hoppin.toml")).unwrap();
    assert_eq!(flow.matches("type = \"publish-s3\"").count(), 2, "{flow}");
    assert!(flow.contains("HOPPIN_FALLBACK_OUTPUT"), "{flow}");
    let parsed_flow = hoppin_engine::workflow::read(&dir.join("main.hoppin.toml")).unwrap();
    for (name, expected) in [("primary", true), ("fallback", true), ("copy", false)] {
        let action = parsed_flow
            .actions
            .iter()
            .find(|action| action.name == name)
            .unwrap();
        match &action.kind {
            hoppin_engine::workflow::ActionKind::Pipeline {
                fail_on_rejected, ..
            } => assert_eq!(*fail_on_rejected, expected),
            other => panic!("unexpected action {other:?}"),
        }
    }
    let copy = std::fs::read_to_string(dir.join("copy.hoppin.toml")).unwrap();
    assert!(copy.contains("HOPPIN_FALLBACK_URI"), "{copy}");
    assert!(
        copy.contains("copy-expected-rows") && copy.contains("HOPPIN_FALLBACK_EXPECTED_ROWS"),
        "{copy}"
    );
    assert!(
        flow.contains("output-count-variable") && flow.contains("HOPPIN_FALLBACK_EXPECTED_ROWS"),
        "{flow}"
    );
    let first_run = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .args([
            "run",
            "--json",
            dir.join("main.hoppin.toml").to_str().unwrap(),
        ])
        .env("AWS_ENDPOINT_URL", "http://127.0.0.1:0")
        .env_remove("AWS_ENDPOINT_URL_S3")
        .env("AWS_ACCESS_KEY_ID", "test")
        .env("AWS_SECRET_ACCESS_KEY", "test")
        .env("AWS_REGION", "us-east-1")
        .env_remove("HOPPIN_SNOWFLAKE_ACCOUNT")
        .env_remove("HOPPIN_SNOWFLAKE_PRIVATE_KEY_PATH")
        .env_remove("HOPPIN_SNOWFLAKE_OAUTH_TOKEN")
        .env_remove("HOPPIN_SNOWFLAKE_PASSWORD")
        .output()
        .unwrap();
    let out = String::from_utf8(first_run.stdout).unwrap();
    let err = String::from_utf8(first_run.stderr).unwrap();
    assert!(!first_run.status.success(), "{out} {err}");
    assert!(
        out.contains("primary") && out.contains("fallback") && out.contains("failed"),
        "{out} {err}"
    );
    assert!(
        !out.contains("__hoppin_publish_0_primary") && !out.contains("__hoppin_publish_0_fallback"),
        "{out}"
    );
    std::fs::write(dir.join("fallback.csv"), "code\n00123\n").unwrap();
    // Same row count as expected, but different bytes: only the verified fallback may publish.
    std::fs::write(dir.join("primary.csv"), "code\n99999\n").unwrap();
    let unsafe_uri = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .args([
            "run",
            "--json",
            dir.join("main.hoppin.toml").to_str().unwrap(),
        ])
        .env("YYYYMM", "2026'bad")
        .env("AWS_ENDPOINT_URL", "http://127.0.0.1:0")
        .env_remove("AWS_ENDPOINT_URL_S3")
        .env("AWS_ACCESS_KEY_ID", "test")
        .env("AWS_SECRET_ACCESS_KEY", "test")
        .env("AWS_REGION", "us-east-1")
        .output()
        .unwrap();
    let unsafe_report = String::from_utf8(unsafe_uri.stdout).unwrap();
    assert!(!unsafe_uri.status.success(), "{unsafe_report}");
    assert!(
        unsafe_report.contains("cannot be used as a checked COPY source"),
        "{unsafe_report}"
    );
    assert!(!unsafe_report.contains("\"copy\""), "{unsafe_report}");
    let run_with_mock = |status: &'static str| {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}", server.local_addr().unwrap());
        server.set_nonblocking(true).unwrap();
        let receive = std::thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(15);
            loop {
                match server.accept() {
                    Ok((mut stream, _)) => {
                        stream.set_nonblocking(false).unwrap();
                        stream
                            .set_read_timeout(Some(Duration::from_secs(15)))
                            .unwrap();
                        let mut request = Vec::new();
                        let mut bytes = [0u8; 4096];
                        loop {
                            let n = stream.read(&mut bytes).unwrap();
                            if n == 0 {
                                break;
                            }
                            request.extend_from_slice(&bytes[..n]);
                            if let Some(end) = request.windows(4).position(|w| w == b"\r\n\r\n") {
                                let headers = String::from_utf8_lossy(&request[..end]);
                                let length = headers
                                    .lines()
                                    .find_map(|line| {
                                        let (name, value) = line.split_once(':')?;
                                        name.eq_ignore_ascii_case("content-length")
                                            .then(|| value.trim().parse::<usize>().ok())
                                            .flatten()
                                    })
                                    .unwrap_or(0);
                                if request.len() >= end + 4 + length {
                                    break;
                                }
                            }
                        }
                        let reply = format!(
                            "HTTP/1.1 {status}\r\nContent-Length: 0\r\nETag: \"test\"\r\nConnection: close\r\n\r\n"
                        );
                        stream.write_all(reply.as_bytes()).unwrap();
                        return request;
                    }
                    Err(error)
                        if error.kind() == std::io::ErrorKind::WouldBlock
                            && Instant::now() < deadline =>
                    {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Err(error) => panic!("S3 mock did not receive a request: {error}"),
                }
            }
        });
        let result = Command::new(env!("CARGO_BIN_EXE_hoppin"))
            .args([
                "run",
                "--json",
                dir.join("main.hoppin.toml").to_str().unwrap(),
            ])
            .env("YYYYMM", "202604")
            .env("AWS_ENDPOINT_URL", endpoint)
            .env_remove("AWS_ENDPOINT_URL_S3")
            .env("AWS_ACCESS_KEY_ID", "test")
            .env("AWS_SECRET_ACCESS_KEY", "test")
            .env("AWS_REGION", "us-east-1")
            .env("NO_PROXY", "127.0.0.1,localhost")
            .env("no_proxy", "127.0.0.1,localhost")
            .env_remove("HOPPIN_SNOWFLAKE_ACCOUNT")
            .env_remove("HOPPIN_SNOWFLAKE_PRIVATE_KEY_PATH")
            .env_remove("HOPPIN_SNOWFLAKE_OAUTH_TOKEN")
            .env_remove("HOPPIN_SNOWFLAKE_PASSWORD")
            .output()
            .unwrap();
        let request = String::from_utf8(receive.join().unwrap()).unwrap();
        if let Ok(report) = serde_json::from_slice::<serde_json::Value>(&result.stdout)
            && let Some(run_id) = report["run_id"].as_str()
        {
            let _ =
                std::fs::remove_dir_all(std::env::temp_dir().join("hoppin-fallback").join(run_id));
        }
        (result, request)
    };
    std::fs::write(
        dir.join("copy.hoppin.toml"),
        copy.replace("${HOPPIN_FALLBACK_URI}", "s3://example-bucket/old.csv"),
    )
    .unwrap();
    let (tampered_result, _) = run_with_mock("200 OK");
    let tampered_response = String::from_utf8(tampered_result.stdout).unwrap();
    assert!(!tampered_result.status.success(), "{tampered_response}");
    assert!(
        tampered_response.contains("required URI and row-count checks"),
        "{tampered_response}"
    );
    std::fs::write(dir.join("copy.hoppin.toml"), &copy).unwrap();
    let (result, request) = run_with_mock("200 OK");
    let response = String::from_utf8(result.stdout).unwrap();
    assert!(!result.status.success(), "{response}");
    assert!(
        request.starts_with("PUT /example-bucket/runs/202604/"),
        "{request}"
    );
    assert!(
        request.to_ascii_lowercase().contains("if-none-match: *"),
        "{request}"
    );
    assert!(request.contains("00123"), "{request}");
    assert!(
        response.contains("__hoppin_publish_0_fallback") && response.contains("\"copy\""),
        "{response}"
    );
    assert!(
        !response.contains("requires deferred outputs"),
        "{response}"
    );
    assert!(
        !response.contains("__hoppin_publish_0_primary"),
        "{response}"
    );
    // A valid input row that Hop would write with an unquoted comma must not
    // be published; the backup's checked output is selected instead.
    std::fs::write(dir.join("primary.csv"), "code\n\"a,b\"\n").unwrap();
    let (unsafe_result, unsafe_request) = run_with_mock("200 OK");
    assert!(!unsafe_result.status.success()); // Snowflake is deliberately unavailable.
    let unsafe_response = String::from_utf8(unsafe_result.stdout).unwrap();
    assert!(
        unsafe_response.contains("__hoppin_publish_0_fallback"),
        "{unsafe_response}"
    );
    assert!(
        !unsafe_response.contains("__hoppin_publish_0_primary"),
        "{unsafe_response}"
    );
    assert!(
        unsafe_request.contains("00123") && !unsafe_request.contains("a,b"),
        "{unsafe_request}"
    );
    std::fs::remove_file(dir.join("primary.csv")).unwrap();
    let (missing_result, missing_request) = run_with_mock("200 OK");
    assert!(!missing_result.status.success());
    let missing_response = String::from_utf8(missing_result.stdout).unwrap();
    assert!(missing_request.contains("00123"), "{missing_request}");
    assert!(
        missing_response.contains("__hoppin_publish_0_fallback"),
        "{missing_response}"
    );
    assert!(
        !missing_response.contains("__hoppin_publish_0_primary"),
        "{missing_response}"
    );
    let primary_source = dir.join("primary.hpl");
    let original_primary = std::fs::read_to_string(&primary_source).unwrap();
    let rejecting_primary = original_primary
        .replace("<to>output</to>", "<to>cast</to>")
        .replace("</order>", r#"<hop><from>cast</from><to>output</to><enabled>Y</enabled></hop></order>"#)
        .replace("<transform><name>output</name>", r#"<transform><name>cast</name><type>ScriptValueMod</type>
          <jsScripts><jsScript><jsScript_type>0</jsScript_type><jsScript_script>code = code;</jsScript_script></jsScript></jsScripts>
          <fields><field><name>code</name><rename>code</rename><type>Integer</type><replace>Y</replace></field></fields></transform>
          <transform><name>output</name>"#);
    std::fs::write(&primary_source, rejecting_primary).unwrap();
    std::fs::write(
        dir.join("primary.csv"),
        format!("code\n{}bad\n", "1\n".repeat(99)),
    )
    .unwrap();
    let (ok, out, err) = hoppin(&[
        "hop",
        "import",
        "--force",
        "--json",
        "--fallback-policy",
        policy.to_str().unwrap(),
        "--env",
        env.to_str().unwrap(),
        dir.to_str().unwrap(),
    ]);
    assert!(ok, "{out} {err}");
    let (rejected_result, rejected_request) = run_with_mock("200 OK");
    let rejected_response = String::from_utf8(rejected_result.stdout).unwrap();
    assert!(rejected_request.contains("00123"), "{rejected_request}");
    let rejected_json: serde_json::Value = serde_json::from_str(&rejected_response).unwrap();
    let primary_report = rejected_json["actions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|action| action["name"] == "primary")
        .unwrap();
    assert_eq!(primary_report["ok"], false, "{rejected_response}");
    assert_eq!(
        primary_report["counts"]["rejected"], 1,
        "{rejected_response}"
    );
    assert!(
        !rejected_response.contains("__hoppin_publish_0_primary"),
        "{rejected_response}"
    );
    std::fs::write(&primary_source, original_primary).unwrap();
    let (ok, out, err) = hoppin(&[
        "hop",
        "import",
        "--force",
        "--json",
        "--fallback-policy",
        policy.to_str().unwrap(),
        "--env",
        env.to_str().unwrap(),
        dir.to_str().unwrap(),
    ]);
    assert!(ok, "{out} {err}");
    std::fs::write(dir.join("primary.csv"), "code\n00456\n").unwrap();
    let (primary_result, primary_request) = run_with_mock("200 OK");
    let primary_response = String::from_utf8(primary_result.stdout).unwrap();
    assert!(primary_request.contains("00456"), "{primary_request}");
    assert!(
        primary_response.contains("__hoppin_publish_0_primary"),
        "{primary_response}"
    );
    assert!(
        !primary_response.contains("__hoppin_publish_0_fallback"),
        "{primary_response}"
    );
    let (failed_result, _) = run_with_mock("403 Forbidden");
    let failed_response = String::from_utf8(failed_result.stdout).unwrap();
    assert!(!failed_result.status.success(), "{failed_response}");
    assert!(
        failed_response.contains("__hoppin_publish_0_primary"),
        "{failed_response}"
    );
    assert!(!failed_response.contains("\"copy\""), "{failed_response}");
    // Replace only the test's external SQL endpoint with a local recorder.
    // The imported COPY and its runtime role check are restored afterwards.
    let workflow_file = dir.join("main.hoppin.toml");
    let checked_workflow = std::fs::read_to_string(&workflow_file).unwrap();
    std::fs::write(
        &workflow_file,
        checked_workflow.replace("fallback-check = \"copy\"\n", ""),
    )
    .unwrap();
    std::fs::write(
        dir.join("copy.hoppin.toml"),
        r#"format = 1
name = "copy recorder"
[parameters]
HOPPIN_FALLBACK_URI = "unset"
HOPPIN_FALLBACK_EXPECTED_ROWS = ""
[[steps]]
name = "source"
type = "data-grid"
columns = ["uri", "expected"]
rows = [["${HOPPIN_FALLBACK_URI}", "${HOPPIN_FALLBACK_EXPECTED_ROWS}"]]
[[steps]]
name = "record"
type = "csv-output"
file = "copied.csv"
"#,
    )
    .unwrap();
    let (recorded_primary, primary_upload) = run_with_mock("200 OK");
    assert!(
        recorded_primary.status.success(),
        "{}",
        String::from_utf8_lossy(&recorded_primary.stdout)
    );
    let primary_key = primary_upload
        .lines()
        .next()
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(dir.join("copied.csv")).unwrap(),
        format!("uri,expected\ns3:/{primary_key},1\n")
    );
    std::fs::write(dir.join("primary.csv"), "code\n").unwrap();
    let (recorded_backup, backup_upload) = run_with_mock("200 OK");
    assert!(
        recorded_backup.status.success(),
        "{}",
        String::from_utf8_lossy(&recorded_backup.stdout)
    );
    let backup_key = backup_upload
        .lines()
        .next()
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap();
    assert_ne!(primary_key, backup_key);
    assert_eq!(
        std::fs::read_to_string(dir.join("copied.csv")).unwrap(),
        format!("uri,expected\ns3:/{backup_key},1\n")
    );
    std::fs::write(dir.join("copy.hoppin.toml"), &copy).unwrap();
    std::fs::write(&workflow_file, checked_workflow).unwrap();
    let copy_source = dir.join("copy.hpl");
    let original_copy = std::fs::read_to_string(&copy_source).unwrap();
    std::fs::write(
        &copy_source,
        original_copy.replace("COPY INTO T", "DELETE FROM T; COPY INTO T"),
    )
    .unwrap();
    let (ok, out, err) = hoppin(&[
        "hop",
        "import",
        "--dry-run",
        "--json",
        "--fallback-policy",
        policy.to_str().unwrap(),
        "--env",
        env.to_str().unwrap(),
        dir.to_str().unwrap(),
    ]);
    assert!(!ok, "{out} {err}");
    let diagnostic: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(diagnostic["ok"], false);
    assert!(
        diagnostic["error"]
            .as_str()
            .unwrap()
            .contains("single COPY"),
        "{out}"
    );
    std::fs::write(&copy_source, original_copy).unwrap();

    let workflow_source = dir.join("main.hwf");
    let workflow_xml = std::fs::read_to_string(&workflow_source).unwrap();
    let duplicate = "<hop><from>primary</from><to>copy</to><enabled>Y</enabled><evaluation>Y</evaluation></hop>";
    std::fs::write(
        &workflow_source,
        workflow_xml.replace(duplicate, &format!("{duplicate}{duplicate}")),
    )
    .unwrap();
    let previous = std::fs::read_to_string(dir.join("main.hoppin.toml")).unwrap();
    let (ok, out, err) = hoppin(&[
        "hop",
        "import",
        "--force",
        "--json",
        "--fallback-policy",
        policy.to_str().unwrap(),
        "--env",
        env.to_str().unwrap(),
        dir.to_str().unwrap(),
    ]);
    assert!(!ok, "{out} {err}");
    assert!(out.contains("overlap"), "{out}");
    assert_eq!(
        std::fs::read_to_string(dir.join("main.hoppin.toml")).unwrap(),
        previous
    );
    let shared_action = r#"<action><name>unselected</name><type>PIPELINE</type><filename>primary.hpl</filename><wait_until_finished>Y</wait_until_finished></action></actions>"#;
    let shared_hop = r#"<hop><from>Start</from><to>unselected</to><enabled>Y</enabled><unconditional>Y</unconditional></hop></hops>"#;
    std::fs::write(
        &workflow_source,
        workflow_xml
            .replace("</actions>", shared_action)
            .replace("</hops>", shared_hop),
    )
    .unwrap();
    let (ok, out, err) = hoppin(&[
        "hop",
        "import",
        "--force",
        "--json",
        "--fallback-policy",
        policy.to_str().unwrap(),
        "--env",
        env.to_str().unwrap(),
        dir.to_str().unwrap(),
    ]);
    assert!(!ok, "{out} {err}");
    assert!(out.contains("outside the selected pairs"), "{out}");
    assert_eq!(
        std::fs::read_to_string(dir.join("main.hoppin.toml")).unwrap(),
        previous
    );
    std::fs::write(dir.join("notify.hpl"), r#"<pipeline><info><name>notify</name></info><order>
      <hop><from>source</from><to>call</to><enabled>Y</enabled></hop></order>
      <transform><name>source</name><type>RowGenerator</type><limit>1</limit><fields>
      <field><name>payload</name><type>String</type><nullif>{"text":"test"}</nullif></field></fields></transform>
      <transform><name>call</name><type>Rest</type><method>POST</method><applicationType>JSON</applicationType>
      <url>${HOOK_URL}</url><bodyField>payload</bodyField><result><code>status</code></result></transform></pipeline>"#).unwrap();
    let notification = r#"<action><name>notify</name><type>PIPELINE</type><filename>notify.hpl</filename><wait_until_finished>Y</wait_until_finished></action></actions>"#;
    let notify_hops = r#"<hop><from>notify</from><to>failed</to><enabled>Y</enabled><evaluation>Y</evaluation></hop>
      <hop><from>notify</from><to>failed</to><enabled>Y</enabled><evaluation>N</evaluation></hop></hops>"#;
    let notified_workflow = workflow_xml
        .replace("</actions>", notification)
        .replace(
            "<from>fallback</from><to>failed</to>",
            "<from>fallback</from><to>notify</to>",
        )
        .replace("</hops>", notify_hops);
    std::fs::write(&workflow_source, notified_workflow).unwrap();
    let mut policy_json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&policy).unwrap()).unwrap();
    policy_json["pairs"][0]["notification_action"] = "notify".into();
    policy_json["pairs"][0]["notification_pipeline"] = "notify.hpl".into();
    std::fs::write(&policy, serde_json::to_string(&policy_json).unwrap()).unwrap();
    std::fs::write(dir.join("primary.csv"), "code\n").unwrap();
    std::fs::write(dir.join("fallback.csv"), "code\n").unwrap();
    let (ok, out, err) = hoppin(&[
        "hop",
        "import",
        "--force",
        "--json",
        "--fallback-policy",
        policy.to_str().unwrap(),
        "--env",
        env.to_str().unwrap(),
        dir.to_str().unwrap(),
    ]);
    assert!(ok, "{out} {err}");
    let notify = std::fs::read_to_string(dir.join("notify.hoppin.toml")).unwrap();
    assert!(notify.contains("fail-on-error = true"), "{notify}");
    for (status, expected_notify) in [("200 OK", true), ("500 Internal Server Error", false)] {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!(
            "http://{}/hook?token=private-token",
            server.local_addr().unwrap()
        );
        server.set_nonblocking(true).unwrap();
        let receive = std::thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(15);
            let (mut stream, _) = loop {
                match server.accept() {
                    Ok(client) => break client,
                    Err(error)
                        if error.kind() == std::io::ErrorKind::WouldBlock
                            && Instant::now() < deadline =>
                    {
                        std::thread::sleep(Duration::from_millis(10))
                    }
                    Err(error) => panic!("notification mock did not receive a request: {error}"),
                }
            };
            // Windows and macOS: an accepted socket is non-blocking like its listener.
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut bytes = [0u8; 4096];
            let mut request = Vec::new();
            loop {
                let n = stream.read(&mut bytes).unwrap();
                if n == 0 {
                    break;
                }
                request.extend_from_slice(&bytes[..n]);
                if let Some(end) = request.windows(4).position(|window| window == b"\r\n\r\n") {
                    let headers = String::from_utf8_lossy(&request[..end]);
                    let length = headers
                        .lines()
                        .find_map(|line| {
                            let (name, value) = line.split_once(':')?;
                            name.eq_ignore_ascii_case("content-length")
                                .then(|| value.trim().parse::<usize>().ok())
                                .flatten()
                        })
                        .unwrap_or(0);
                    if request.len() >= end + 4 + length {
                        break;
                    }
                }
            }
            let response =
                format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            stream.write_all(response.as_bytes()).unwrap();
            request
        });
        let output = Command::new(env!("CARGO_BIN_EXE_hoppin"))
            .args([
                "run",
                "--json",
                dir.join("main.hoppin.toml").to_str().unwrap(),
            ])
            .env("HOOK_URL", endpoint)
            .env("NO_PROXY", "127.0.0.1,localhost")
            .env("no_proxy", "127.0.0.1,localhost")
            .env("AWS_ENDPOINT_URL", "http://127.0.0.1:0")
            .env_remove("AWS_ENDPOINT_URL_S3")
            .env("AWS_ACCESS_KEY_ID", "test")
            .env("AWS_SECRET_ACCESS_KEY", "test")
            .env("AWS_REGION", "us-east-1")
            .env_remove("HOPPIN_SNOWFLAKE_ACCOUNT")
            .env_remove("HOPPIN_SNOWFLAKE_PRIVATE_KEY_PATH")
            .env_remove("HOPPIN_SNOWFLAKE_OAUTH_TOKEN")
            .env_remove("HOPPIN_SNOWFLAKE_PASSWORD")
            .output()
            .unwrap();
        let request = String::from_utf8(receive.join().unwrap()).unwrap();
        let text = String::from_utf8(output.stdout).unwrap();
        assert!(!output.status.success(), "{text}");
        assert!(request.contains(r#"{"text":"test"}"#), "{request}");
        assert!(
            !text.contains("private-token") && !text.contains(r#"{"text":"test"}"#),
            "{text}"
        );
        let result: serde_json::Value = serde_json::from_str(&text).unwrap();
        let actions = result["actions"].as_array().unwrap();
        for name in ["primary", "fallback", "failed"] {
            assert_eq!(
                actions.iter().find(|a| a["name"] == name).unwrap()["ok"],
                false,
                "{text}"
            );
        }
        assert_eq!(
            actions.iter().find(|a| a["name"] == "notify").unwrap()["ok"],
            expected_notify,
            "{text}"
        );
        assert!(!actions.iter().any(|a| a["name"] == "copy"), "{text}");
    }
    let output = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .args([
            "run",
            "--json",
            dir.join("main.hoppin.toml").to_str().unwrap(),
        ])
        .env("HOOK_URL", "http://127.0.0.1:0/private-token")
        .env("NO_PROXY", "127.0.0.1,localhost")
        .env("no_proxy", "127.0.0.1,localhost")
        .env("AWS_ENDPOINT_URL", "http://127.0.0.1:0")
        .env_remove("AWS_ENDPOINT_URL_S3")
        .env("AWS_ACCESS_KEY_ID", "test")
        .env("AWS_SECRET_ACCESS_KEY", "test")
        .env("AWS_REGION", "us-east-1")
        .env_remove("HOPPIN_SNOWFLAKE_ACCOUNT")
        .env_remove("HOPPIN_SNOWFLAKE_PRIVATE_KEY_PATH")
        .env_remove("HOPPIN_SNOWFLAKE_OAUTH_TOKEN")
        .env_remove("HOPPIN_SNOWFLAKE_PASSWORD")
        .output()
        .unwrap();
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(!output.status.success(), "{text}");
    assert!(!text.contains("private-token"), "{text}");
    let result: serde_json::Value = serde_json::from_str(&text).unwrap();
    let actions = result["actions"].as_array().unwrap();
    assert_eq!(
        actions.iter().find(|a| a["name"] == "notify").unwrap()["ok"],
        false,
        "{text}"
    );
    assert_eq!(
        actions.iter().find(|a| a["name"] == "failed").unwrap()["ok"],
        false,
        "{text}"
    );
    assert!(!actions.iter().any(|a| a["name"] == "copy"), "{text}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn guarded_import_does_not_block_notification_pipelines() {
    let dir = std::env::temp_dir().join(format!("hoppin-guard-notify-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("notify.hpl"), r#"<pipeline><info><name>notify</name></info><order>
      <hop><from>source</from><to>call</to><enabled>Y</enabled></hop></order>
      <transform><name>source</name><type>RowGenerator</type><limit>1</limit><fields>
      <field><name>payload</name><type>String</type><nullif>{"text":"test"}</nullif></field></fields></transform>
      <transform><name>call</name><type>Rest</type><method>POST</method><applicationType>JSON</applicationType>
      <url>${HOOK_URL}</url><bodyField>payload</bodyField><result><code>status</code></result></transform></pipeline>"#).unwrap();
    std::fs::write(dir.join("main.hwf"), r#"<workflow><name>main</name><actions>
      <action><name>Start</name><type>SPECIAL</type><start>Y</start></action>
      <action><name>notify</name><type>PIPELINE</type><filename>notify.hpl</filename><wait_until_finished>Y</wait_until_finished></action>
      <action><name>failed</name><type>ABORT</type></action></actions><hops>
      <hop><from>Start</from><to>notify</to><enabled>Y</enabled><unconditional>Y</unconditional></hop>
      <hop><from>notify</from><to>failed</to><enabled>Y</enabled><unconditional>Y</unconditional></hop>
      </hops></workflow>"#).unwrap();
    let (ok, out, err) = hoppin(&[
        "hop",
        "import",
        "--guard-csv",
        "--json",
        dir.to_str().unwrap(),
    ]);
    assert!(ok, "{out} {err}");
    let workflow = hoppin_engine::workflow::read(&dir.join("main.hoppin.toml")).unwrap();
    let action = workflow
        .actions
        .iter()
        .find(|action| action.name == "notify")
        .unwrap();
    assert!(matches!(
        action.kind,
        hoppin_engine::workflow::ActionKind::Pipeline {
            fail_on_rejected: false,
            ..
        }
    ));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn guarded_import_resolves_children_from_project_home() {
    let dir =
        std::env::temp_dir().join(format!("hoppin-guard-project-home-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("pipelines")).unwrap();
    std::fs::create_dir_all(dir.join("workflows")).unwrap();
    std::fs::write(dir.join("project-config.json"), "{}").unwrap();
    std::fs::write(dir.join("pipelines/input.hpl"), r#"<pipeline><info><name>input</name></info><order>
      <hop><from>source</from><to>output</to><enabled>Y</enabled></hop></order>
      <transform><name>source</name><type>RowGenerator</type><limit>1</limit><fields>
      <field><name>code</name><type>String</type><nullif>00123</nullif></field></fields></transform>
      <transform><name>output</name><type>TextFileOutput</type><format>Unix</format><separator>,</separator><header>Y</header>
      <file><name>out.csv</name><extention/></file></transform></pipeline>"#).unwrap();
    std::fs::write(dir.join("workflows/main.hwf"), r#"<workflow><name>main</name><actions>
      <action><name>Start</name><type>SPECIAL</type><start>Y</start></action>
      <action><name>input</name><type>PIPELINE</type><filename>${PROJECT_HOME}/pipelines/input.hpl</filename><wait_until_finished>Y</wait_until_finished></action>
      </actions><hops><hop><from>Start</from><to>input</to><enabled>Y</enabled><unconditional>Y</unconditional></hop></hops></workflow>"#).unwrap();
    let (ok, out, err) = hoppin(&[
        "hop",
        "import",
        "--guard-csv",
        "--json",
        dir.to_str().unwrap(),
    ]);
    assert!(ok, "{out} {err}");
    let flow = hoppin_engine::workflow::read(&dir.join("workflows/main.hoppin.toml")).unwrap();
    assert!(matches!(
        &flow.actions[0].kind,
        hoppin_engine::workflow::ActionKind::Pipeline {
            fail_on_rejected: true,
            ..
        }
    ));
    let (ok, out, err) = hoppin(&[
        "run",
        dir.join("workflows/main.hoppin.toml").to_str().unwrap(),
    ]);
    assert!(ok, "{out} {err}");
    assert_eq!(
        std::fs::read_to_string(dir.join("pipelines/out.csv")).unwrap(),
        "code\n00123\n"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

/// Every case Hoppin is known to reproduce: Hop unit tests with golden data,
/// and pipelines that check their own result and stop when it is wrong.
#[test]
#[ignore = "requires HOPPIN_HOP_TRANSFORMS pointing to the pinned Hop transforms project"]
fn hop_fixed_cases_official_golden_tests() {
    let source = PathBuf::from(
        std::env::var_os("HOPPIN_HOP_TRANSFORMS").expect("set HOPPIN_HOP_TRANSFORMS"),
    );
    let cases: serde_json::Value = serde_json::from_str(include_str!(
        "../../../fixtures/hop/coverage/0.8.11-fixed-cases.json"
    ))
    .unwrap();
    let dir = std::env::temp_dir().join(format!("hoppin-fixed-cases-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let project = dir.join("transforms");
    copy_dir(&source, &project);
    prepare_0108_dataset(&project);
    let project_param = format!("PROJECT_HOME={}", project.display());
    let mut failed = Vec::new();
    for path in cases["unit_tests"].as_array().unwrap() {
        let name = path
            .as_str()
            .unwrap()
            .strip_prefix("metadata/unit-test/")
            .unwrap()
            .strip_suffix(".json")
            .unwrap();
        let imported = checked_official_import(&project, name);
        let (ok, out, err) = hoppin(&[
            "test",
            "--param",
            &project_param,
            imported.to_str().unwrap(),
        ]);
        if !ok {
            failed.push(format!("{name}: {out}{err}"));
        }
    }
    for file in cases["self_checking"].as_array().unwrap() {
        let file = file.as_str().unwrap();
        let input = project.join(file);
        let hop = hoppin_hop::model::HopFile::read(&input).unwrap();
        // These only read their files, compare, and abort on a difference.
        assert!(
            hop.steps.iter().any(|s| s.type_id == "Abort")
                && hop.steps.iter().all(|s| s.runs.is_empty()
                    && !s.type_id.contains("Output")
                    && !["ExecProcess", "Http", "Rest", "TableInput", "DBJoin"]
                        .contains(&s.type_id.as_str())),
            "{file}: not a read-only check"
        );
        let (ok, out, err) = hoppin(&["hop", "import", "--force", input.to_str().unwrap()]);
        assert!(ok, "{file}: {out}{err}");
        let definition = input.with_extension("hoppin.toml");
        let parameters = hoppin_engine::definition::read(&definition)
            .unwrap()
            .parameters;
        let mut args = vec!["run"];
        if parameters.iter().any(|(key, _)| key == "PROJECT_HOME") {
            args.extend(["--param", &project_param]);
        }
        args.push(definition.to_str().unwrap());
        let (ok, out, err) = hoppin(&args);
        if !ok {
            failed.push(format!("{file}: {out}{err}"));
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

#[test]
fn a_long_separator_keeps_enclosed_values_together() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("input.txt"),
        "code||memo\nA||\"x||y\"\nB||\"two \"\"quotes\"\"\"\n",
    )
    .unwrap();
    let source = r#"<pipeline><info><name>long</name></info><order>
      <hop><from>read</from><to>write</to><enabled>Y</enabled></hop></order>
      <transform><name>read</name><type>TextFileInput2</type><separator>||</separator><enclosure>"</enclosure><header>Y</header><encoding>UTF-8</encoding>
      <file><name>input.txt</name><file_required>Y</file_required></file><fields>
      <field><name>code</name><type>String</type></field><field><name>memo</name><type>String</type></field></fields></transform>
      <transform><name>write</name><type>TextFileOutput</type><separator>;</separator><enclosure>"</enclosure><header>Y</header><format>Unix</format><encoding>UTF-8</encoding><enclosure_forced>Y</enclosure_forced>
      <file><name>out</name><extention>csv</extention></file><fields/></transform></pipeline>"#;
    let input = dir.path().join("long.hpl");
    std::fs::write(&input, source).unwrap();
    let (ok, out, err) = hoppin(&["hop", "import", input.to_str().unwrap()]);
    assert!(ok, "{out}{err}");
    let (ok, out, err) = hoppin(&["run", dir.path().join("long.hoppin.toml").to_str().unwrap()]);
    assert!(ok, "{out}{err}");
    let written = std::fs::read_to_string(dir.path().join("out.csv")).unwrap();
    assert!(written.contains("\"x||y\""), "{written}");
    assert!(written.contains("\"two \"\"quotes\"\"\""), "{written}");
}

#[test]
fn a_transform_number_in_an_output_name_is_zero() {
    let dir = tempfile::tempdir().unwrap();
    let source = r#"<pipeline><info><name>split</name></info><order>
      <hop><from>grid</from><to>write</to><enabled>Y</enabled></hop></order>
      <transform><name>grid</name><type>DataGrid</type><fields><field><name>code</name><type>String</type></field></fields><data><line><item>A</item></line></data></transform>
      <transform><name>write</name><type>TextFileOutput</type><separator>;</separator><header>Y</header><format>Unix</format><encoding>UTF-8</encoding>
      <file><name>out</name><extention>csv</extention><split>Y</split></file><fields/></transform></pipeline>"#;
    let input = dir.path().join("split.hpl");
    std::fs::write(&input, source).unwrap();
    let (ok, out, err) = hoppin(&["hop", "import", input.to_str().unwrap()]);
    assert!(ok, "{out}{err}");
    let (ok, out, err) = hoppin(&[
        "run",
        dir.path().join("split.hoppin.toml").to_str().unwrap(),
    ]);
    assert!(ok, "{out}{err}");
    assert!(dir.path().join("out_0.csv").exists());
}

#[test]
fn a_variable_row_limit_is_read_when_the_pipeline_runs() {
    let dir = tempfile::tempdir().unwrap();
    let source = r#"<pipeline><info><name>limit</name></info><order>
      <hop><from>rows</from><to>write</to><enabled>Y</enabled></hop></order>
      <transform><name>rows</name><type>RowGenerator</type><limit>${COUNT}</limit><fields><field><name>code</name><type>String</type><nullif>A</nullif></field></fields></transform>
      <transform><name>write</name><type>TextFileOutput</type><separator>;</separator><header>Y</header><format>Unix</format><encoding>UTF-8</encoding>
      <file><name>out</name><extention>csv</extention></file><fields/></transform></pipeline>"#;
    let input = dir.path().join("limit.hpl");
    std::fs::write(&input, source).unwrap();
    let (ok, out, err) = hoppin(&["hop", "import", input.to_str().unwrap()]);
    assert!(ok, "{out}{err}");
    let definition = dir.path().join("limit.hoppin.toml");
    for count in [3usize, 1, 0] {
        let param = format!("COUNT={count}");
        let (ok, out, err) = hoppin(&["run", "--param", &param, definition.to_str().unwrap()]);
        assert!(ok, "{out}{err}");
        let written = std::fs::read_to_string(dir.path().join("out.csv")).unwrap_or_default();
        assert_eq!(written.matches('A').count(), count, "{written}");
    }
}

#[test]
fn metadata_injection_from_a_data_grid_is_filled_in_while_importing() {
    let dir = tempfile::tempdir().unwrap();
    let grid = |name: &str, field: &str, values: &[&str]| {
        let lines: String = values
            .iter()
            .map(|v| format!("<line><item>{v}</item></line>"))
            .collect();
        format!(
            "<transform><name>{name}</name><type>DataGrid</type><fields><field><name>{field}</name><type>String</type></field></fields><data>{lines}</data></transform>"
        )
    };
    let mapping = |key: &str, grid: &str, field: &str| {
        format!(
            "<mapping><target_transform_name>pick</target_transform_name><target_attribute_key>{key}</target_attribute_key><target_detail>Y</target_detail><source_transform>{grid}</source_transform><source_field>{field}</source_field></mapping>"
        )
    };
    let child = r#"<pipeline><info><name>template</name></info><order>
      <hop><from>in</from><to>pick</to><enabled>Y</enabled></hop><hop><from>pick</from><to>write</to><enabled>Y</enabled></hop></order>
      <transform><name>in</name><type>DataGrid</type><fields><field><name>a</name><type>String</type></field><field><name>b</name><type>String</type></field></fields><data><line><item>1</item><item>2</item></line></data></transform>
      <transform><name>pick</name><type>SelectValues</type><fields/></transform>
      <transform><name>write</name><type>TextFileOutput</type><separator>;</separator><header>Y</header><format>Unix</format><encoding>UTF-8</encoding>
      <file><name>out</name><extention>csv</extention></file><fields/></transform></pipeline>"#;
    std::fs::write(dir.path().join("template.hpl"), child).unwrap();
    let parent = format!(
        "<pipeline><info><name>parent</name></info><order><hop><from>names</from><to>inject</to><enabled>Y</enabled></hop><hop><from>renames</from><to>inject</to><enabled>Y</enabled></hop></order>{}{}<transform><name>inject</name><type>MetaInject</type><filename>${{Internal.Entry.Current.Folder}}/template.hpl</filename><no_execution>N</no_execution><mappings>{}{}</mappings></transform></pipeline>",
        grid("names", "name", &["b", "a"]),
        grid("renames", "to", &["second", "first"]),
        mapping("FIELD_NAME", "names", "name"),
        mapping("FIELD_RENAME", "renames", "to"),
    );
    let input = dir.path().join("parent.hpl");
    std::fs::write(&input, parent).unwrap();
    let (ok, out, err) = hoppin(&["hop", "import", input.to_str().unwrap()]);
    assert!(ok, "{out}{err}");
    let (ok, out, err) = hoppin(&[
        "run",
        dir.path().join("parent.hoppin.toml").to_str().unwrap(),
    ]);
    assert!(ok, "{out}{err}");
    let written = std::fs::read_to_string(dir.path().join("out.csv")).unwrap();
    assert_eq!(written, "second;first\n2;1\n");
}

#[test]
fn metadata_injection_fills_data_grid_rows_from_constants_and_generated_rows() {
    let dir = tempfile::tempdir().unwrap();
    let child = r#"<pipeline><info><name>template</name></info><order>
      <hop><from>in</from><to>write</to><enabled>Y</enabled></hop></order>
      <transform><name>in</name><type>DataGrid</type><fields/><data/></transform>
      <transform><name>write</name><type>TextFileOutput</type><separator>;</separator><header>Y</header><format>Unix</format><encoding>UTF-8</encoding>
      <file><name>out</name><extention>csv</extention></file><fields/></transform></pipeline>"#;
    std::fs::write(dir.path().join("template.hpl"), child).unwrap();
    let mapping = |key: &str, source: &str, field: &str| {
        format!(
            "<mapping><target_transform_name>in</target_transform_name><target_attribute_key>{key}</target_attribute_key><target_detail>Y</target_detail><source_transform>{source}</source_transform><source_field>{field}</source_field></mapping>"
        )
    };
    let parent = format!(
        "<pipeline><info><name>parent</name></info><order><hop><from>names</from><to>inject</to><enabled>Y</enabled></hop><hop><from>lines</from><to>inject</to><enabled>Y</enabled></hop><hop><from>inject</from><to>end</to><enabled>Y</enabled></hop></order>\
         <transform><name>names</name><type>RowGenerator</type><limit>1</limit><fields><field><name>n</name><type>String</type><nullif>word</nullif></field></fields></transform>\
         <transform><name>lines</name><type>DataGrid</type><fields><field><name>l</name><type>String</type></field></fields><data><line><item>a</item></line><line><item>b</item></line></data></transform>\
         <transform><name>end</name><type>Dummy</type></transform>\
         <transform><name>inject</name><type>MetaInject</type><filename>${{Internal.Entry.Current.Folder}}/template.hpl</filename><source_transform>write</source_transform><no_execution>N</no_execution><mappings>{}{}{}{}</mappings></transform></pipeline>",
        mapping("name", "names", "n"),
        mapping("type", "", "String"),
        mapping("splitter", "", ","),
        mapping("injectionDatalines", "lines", "l"),
    );
    let input = dir.path().join("parent.hpl");
    std::fs::write(&input, parent).unwrap();
    let (ok, out, err) = hoppin(&["hop", "import", input.to_str().unwrap()]);
    assert!(ok, "{out}{err}");
    let (ok, out, err) = hoppin(&[
        "run",
        dir.path().join("parent.hoppin.toml").to_str().unwrap(),
    ]);
    assert!(ok, "{out}{err}");
    let written = std::fs::read_to_string(dir.path().join("out.csv")).unwrap();
    assert_eq!(written, "word\na\nb\n");
}

#[test]
fn excel_input_names_columns_by_position_from_the_field_list() {
    let dir = tempfile::tempdir().unwrap();
    let p = |n: &str| dir.path().join(n).to_str().unwrap().to_string();
    std::fs::write(dir.path().join("in.csv"), "a,b\n1,x\n").unwrap();
    std::fs::write(
        dir.path().join("make.hoppin.toml"),
        "format = 1\nname = \"make\"\n[[steps]]\nname = \"in\"\ntype = \"csv-input\"\nfile = \"in.csv\"\n[[steps]]\nname = \"out\"\ntype = \"excel-output\"\nfile = \"book.xlsx\"\n",
    )
    .unwrap();
    let (ok, out, err) = hoppin(&["run", &p("make.hoppin.toml")]);
    assert!(ok, "{out}{err}");
    let field = |n: &str| format!("<field><name>{n}</name><type>String</type></field>");
    let pipeline = format!(
        r#"<pipeline><info><name>read</name></info><order><hop><from>xl</from><to>write</to><enabled>Y</enabled></hop></order>
      <transform><name>xl</name><type>ExcelInput</type><header>Y</header><file><name>${{Internal.Entry.Current.Folder}}/book.xlsx</name></file><fields>{}{}{}</fields><sheets/></transform>
      <transform><name>write</name><type>TextFileOutput</type><separator>;</separator><header>Y</header><format>Unix</format><encoding>UTF-8</encoding>
      <file><name>${{Internal.Entry.Current.Folder}}/read</name><extention>csv</extention></file><fields/></transform></pipeline>"#,
        field("first"),
        field("second"),
        field("third"),
    );
    std::fs::write(dir.path().join("read.hpl"), pipeline).unwrap();
    let (ok, out, err) = hoppin(&["hop", "import", &p("read.hpl")]);
    assert!(ok, "{out}{err}");
    let (ok, out, err) = hoppin(&["run", &p("read.hoppin.toml")]);
    assert!(ok, "{out}{err}");
    let written = std::fs::read_to_string(dir.path().join("read.csv")).unwrap();
    assert_eq!(written, "first;second;third\n1;x;\n");
}

#[test]
fn dimension_update_takes_the_technical_key_from_a_field_or_a_uuid() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("dim.db");
    let url = format!("sqlite://{}?mode=rwc", db_path.display()).replace('\\', "/");
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let mut db = hoppin_db::Db::connect(&url).await.unwrap();
        for t in ["by_field", "by_uuid"] {
            db.execute(&format!(
                "CREATE TABLE {t} (tk TEXT, version INTEGER, date_from TEXT, date_to TEXT, k TEXT, v TEXT)"
            ))
            .await
            .unwrap();
        }
    });
    let run = |table: &str, key: &str, value: &str| {
        std::fs::write(
            dir.path().join("in.csv"),
            format!("k,v,h\na,{value},h-{value}\n"),
        )
        .unwrap();
        let toml = format!(
            "format = 1\nname = \"dim\"\n[[steps]]\nname = \"in\"\ntype = \"csv-input\"\nfile = \"in.csv\"\n[[steps]]\nname = \"dim\"\ntype = \"dimension\"\nurl = \"{url}\"\ntable = \"{table}\"\nkeys = [\"k\"]\nfields = [\"v\"]\nkey = \"tk\"\nversion = \"version\"\n{key}\n[[steps]]\nname = \"end\"\ntype = \"pass\"\n"
        );
        let path = dir.path().join("dim.hoppin.toml");
        std::fs::write(&path, toml).unwrap();
        let (ok, out, err) = hoppin(&["run", path.to_str().unwrap()]);
        assert!(ok, "{out}{err}");
    };
    for value in ["one", "two"] {
        run("by_field", "key-from = \"h\"", value);
        run("by_uuid", "technical-key = \"uuid\"", value);
    }
    let rows = |table: &str| {
        rt.block_on(async {
            let mut db = hoppin_db::Db::connect(&url).await.unwrap();
            db.query_text(&format!(
                "SELECT tk, version, v, date_to < '2199' FROM {table} ORDER BY version"
            ))
            .await
            .unwrap()
        })
    };
    let text = |r: &[Vec<Option<String>>], i: usize, j: usize| r[i][j].clone().unwrap();
    let field = rows("by_field");
    assert_eq!(field.len(), 2);
    assert_eq!(
        [text(&field, 0, 0), text(&field, 1, 0), text(&field, 0, 3)],
        ["h-one".to_string(), "h-two".into(), "1".into()]
    );
    let uuid = rows("by_uuid");
    assert_eq!(uuid.len(), 2);
    assert_eq!(text(&uuid, 0, 0).len(), 36);
    assert_ne!(text(&uuid, 0, 0), text(&uuid, 1, 0));
}

#[test]
fn a_pipeline_action_runs_once_for_each_result_row() {
    let dir = tempfile::tempdir().unwrap();
    let p = |n: &str| dir.path().join(n).to_str().unwrap().to_string();
    let rows = r#"<pipeline><info><name>rows</name></info><order><hop><from>in</from><to>give</to><enabled>Y</enabled></hop></order>
      <transform><name>in</name><type>DataGrid</type><fields><field><name>fld1</name><type>String</type></field></fields><data><line><item>a</item></line><line><item>b c</item></line></data></transform>
      <transform><name>give</name><type>RowsToResult</type></transform></pipeline>"#;
    let each = r#"<pipeline><info><name>each</name><parameters><parameter><name>p1</name></parameter></parameters></info><order><hop><from>take</from><to>add</to><enabled>Y</enabled></hop><hop><from>add</from><to>write</to><enabled>Y</enabled></hop></order>
      <transform><name>take</name><type>RowsFromResult</type><fields><field><name>fld1</name><type>String</type></field></fields></transform>
      <transform><name>add</name><type>GetVariable</type><fields><field><name>got</name><variable>${p1}</variable><type>String</type></field></fields></transform>
      <transform><name>write</name><type>TextFileOutput</type><separator>;</separator><header>N</header><format>Unix</format><encoding>UTF-8</encoding>
      <file><name>${Internal.Entry.Current.Folder}/out_${p1}</name><extention>csv</extention></file><fields/></transform></pipeline>"#;
    let workflow = r#"<workflow><name>main</name><actions>
      <action><name>Start</name><type>SPECIAL</type></action>
      <action><name>rows</name><type>PIPELINE</type><filename>${Internal.Entry.Current.Folder}/rows.hpl</filename><run_configuration>local</run_configuration><wait_until_finished>Y</wait_until_finished></action>
      <action><name>each</name><type>PIPELINE</type><filename>${Internal.Entry.Current.Folder}/each.hpl</filename><run_configuration>local</run_configuration><wait_until_finished>Y</wait_until_finished><exec_per_row>Y</exec_per_row><params_from_previous>Y</params_from_previous><parameters><pass_all_parameters>Y</pass_all_parameters><parameter><name>p1</name><stream_name>fld1</stream_name></parameter></parameters></action>
      </actions><hops><hop><from>Start</from><to>rows</to><enabled>Y</enabled></hop><hop><from>rows</from><to>each</to><enabled>Y</enabled></hop></hops></workflow>"#;
    std::fs::write(dir.path().join("rows.hpl"), rows).unwrap();
    std::fs::write(dir.path().join("each.hpl"), each).unwrap();
    std::fs::write(dir.path().join("main.hwf"), workflow).unwrap();
    for f in ["rows.hpl", "each.hpl", "main.hwf"] {
        let (ok, out, err) = hoppin(&["hop", "import", &p(f)]);
        assert!(ok, "{out}{err}");
    }
    let (ok, out, err) = hoppin(&["run", &p("main.hoppin.toml")]);
    assert!(ok, "{out}{err}");
    let read = |n: &str| std::fs::read_to_string(dir.path().join(n)).unwrap();
    assert_eq!(read("out_a.csv"), "a;a\n");
    assert_eq!(read("out_b c.csv"), "b c;b c\n");
}

#[test]
fn sftp_put_is_imported_with_its_named_connection() {
    let dir = tempfile::tempdir().unwrap();
    let p = |n: &str| dir.path().join(n).to_str().unwrap().to_string();
    std::fs::create_dir_all(dir.path().join("metadata/sftp-connection")).unwrap();
    std::fs::write(dir.path().join("project-config.json"), "{}").unwrap();
    std::fs::write(
        dir.path().join("metadata/sftp-connection/srv.json"),
        r#"{"name":"srv","serverName":"files.example","serverPort":"2222","username":"etl","password":"Encrypted 2be98"}"#,
    )
    .unwrap();
    let pipeline = r#"<pipeline><info><name>put</name></info><order><hop><from>in</from><to>send</to><enabled>Y</enabled></hop></order>
      <transform><name>in</name><type>DataGrid</type><fields><field><name>f</name><type>String</type></field><field><name>d</name><type>String</type></field></fields><data><line><item>a</item><item>/in</item></line></data></transform>
      <transform><name>send</name><type>SFTPPut</type><connection>srv</connection><sourceFileFieldName>f</sourceFileFieldName><remoteDirectoryFieldName>d</remoteDirectoryFieldName><aftersftpput>delete</aftersftpput><createRemoteFolder>Y</createRemoteFolder></transform></pipeline>"#;
    std::fs::write(dir.path().join("put.hpl"), pipeline).unwrap();
    let (ok, out, err) = hoppin(&["hop", "import", &p("put.hpl")]);
    assert!(ok, "{out}{err}");
    let text = std::fs::read_to_string(dir.path().join("put.hoppin.toml")).unwrap();
    for line in [
        "type = \"sftp-upload\"",
        "host = \"files.example\"",
        "port = \"2222\"",
        "delete-source = true",
    ] {
        assert!(text.contains(line), "{line}: {text}");
    }
    assert!(!text.contains("2be98"), "{text}");
}

#[test]
fn dimension_lookup_without_update_finds_the_row_valid_now() {
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/hop/db-project");
    let dir = std::env::temp_dir().join(format!("hoppin-hop-dim-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    copy_dir(&src, &dir);
    let url = format!("sqlite://{}?mode=rwc", dir.join("sales.db").display());
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let mut db = hoppin_db::Db::connect(&url).await.unwrap();
            db.execute("CREATE TABLE dim (tk INTEGER, k TEXT, v TEXT, date_from TEXT, date_to TEXT)")
                .await
                .unwrap();
            db.execute("INSERT INTO dim VALUES (1,'a','old','1900-01-01','2000-01-01'), (2,'a','now','2000-01-01','2199-12-31')")
                .await
                .unwrap();
        });
    let pipeline = r#"<pipeline><info><name>look</name></info><order>
      <hop><from>in</from><to>dim</to><enabled>Y</enabled></hop><hop><from>dim</from><to>write</to><enabled>Y</enabled></hop></order>
      <transform><name>in</name><type>DataGrid</type><fields><field><name>k</name><type>String</type></field></fields><data><line><item>a</item></line><line><item>zz</item></line></data></transform>
      <transform><name>dim</name><type>DimensionLookup</type><connection>local</connection><table>dim</table><update>N</update>
        <fields><key><name>k</name><lookup>k</lookup></key><date><name/><from>date_from</from><to>date_to</to></date>
        <field><name>v</name><lookup>v</lookup></field><return><name>tk</name><rename>dim_key</rename></return></fields></transform>
      <transform><name>write</name><type>TextFileOutput</type><separator>;</separator><header>Y</header><format>Unix</format><encoding>UTF-8</encoding>
      <file><name>${PROJECT_HOME}/looked</name><extention>csv</extention></file><fields/></transform></pipeline>"#;
    std::fs::write(dir.join("look.hpl"), pipeline).unwrap();
    let p = |n: &str| dir.join(n).to_str().unwrap().to_string();
    let (ok, out, err) = hoppin(&["hop", "import", &p("look.hpl")]);
    assert!(ok, "{out}{err}");
    let (ok, out, err) = hoppin(&["run", &p("look.hoppin.toml")]);
    assert!(ok, "{out}{err}");
    assert_eq!(
        read_csv(dir.join("looked.csv")),
        "k;dim_key;v\na;2;now\nzz;0;\n"
    );
}

/// Every way the Hop side of a comparison can fail says why.
#[cfg(unix)]
#[test]
fn compare_says_why_hop_gave_nothing() {
    use std::os::unix::fs::PermissionsExt;
    let dir = temp_copy("compare-fails");
    let hop = dir.join("hop");
    std::fs::create_dir_all(&hop).unwrap();
    let hpl = dir.join("売上変換.hpl");
    let (hop, hpl) = (hop.to_str().unwrap(), hpl.to_str().unwrap());
    let script = dir.join("hop/hop-run.sh");
    let run = |args: &[&str]| {
        let mut all = vec!["hop", "compare"];
        all.extend_from_slice(args);
        let (ok, _, err) = hoppin(&all);
        assert!(!ok, "{args:?}");
        err
    };
    assert!(run(&["--hop", hop, hpl]).contains("not found"));
    let write = |body: &str, mode: u32| {
        std::fs::write(&script, body).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    write("#!/bin/sh\nexit 0\n", 0o644);
    assert!(run(&["--hop", hop, hpl]).contains("cannot run"));
    write("#!/bin/sh\nexit 3\n", 0o755);
    assert!(run(&["--hop", hop, hpl]).contains("Hop failed"));
    write("#!/bin/sh\nexit 0\n", 0o755);
    assert!(run(&["--hop", hop, hpl]).contains("did not write"));
    assert!(run(&["--hop-output", "no-such.csv", hpl]).contains("does not exist"));
    assert!(run(&["--param", "YM", hpl]).contains("NAME=VALUE"));
    assert!(run(&["--nope", hpl]).contains("unknown option"));
    assert!(run(&[hpl, hpl]).contains("one .hpl"));
    assert!(run(&["--env"]).contains("--env needs a file"));
    let _ = std::fs::remove_dir_all(&dir);
}
