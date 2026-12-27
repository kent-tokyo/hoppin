use std::process::Command;

#[test]
fn analyzes_pentaho_files_without_exposing_credentials() {
    let dir = std::env::temp_dir().join(format!("hoppin-kettle-inventory-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let ktr = dir.join("sample.ktr");
    std::fs::write(&ktr, r#"<transformation><connection><password>secret-value</password></connection><step><name>one</name><type>Dummy</type></step></transformation>"#).unwrap();
    std::fs::write(
        dir.join("job.kjb"),
        r#"<job><entries>
<entry><name>start</name><type>SPECIAL</type></entry>
<entry><name>local</name><type>TRANS</type><specification_method>filename</specification_method><filename>${Internal.Job.Filename.Directory}/sample.ktr</filename></entry>
<entry><name>missing</name><type>TRANS</type><filename>absent.ktr</filename></entry>
<entry><name>variable</name><type>TRANS</type><filename>${ROOT}/x.ktr</filename></entry>
<entry><name>repo</name><type>TRANS</type><specification_method>rep_name</specification_method><filename>sample.ktr</filename></entry>
<entry><name>remote</name><type>TRANS</type><filename>sftp://user:secret@server/data.ktr</filename></entry>
</entries></job>"#,
    )
    .unwrap();
    std::fs::write(dir.join("broken.ktr"), "<transformation>").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .args(["kettle", "analyze", "--json"])
        .arg(&dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(!text.contains("secret-value"));
    assert!(!text.contains("user:secret"));
    let report: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(report["assessment"], "trial_conversion");
    assert_eq!(report["files"].as_array().unwrap().len(), 3);
    assert_eq!(report["types"]["Dummy"], 1);
    assert_eq!(report["types"]["SPECIAL"], 1);
    let job = report["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["path"] == "job.kjb")
        .unwrap();
    assert_eq!(job["status"], "not_importable");
    assert!(
        job["step_types"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "TRANS")
    );
    assert!(report["summary"]["not_importable"].as_u64().unwrap() >= 1);
    let statuses: Vec<&str> = job["dependencies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["status"].as_str().unwrap())
        .collect();
    assert_eq!(
        statuses,
        ["available", "missing", "variable", "repository", "remote"]
    );
    assert!(
        report["files"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f.get("error").is_some())
    );
    let single = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .args(["kettle", "analyze", "--json"])
        .arg(&ktr)
        .output()
        .unwrap();
    assert!(single.status.success());
    let report: serde_json::Value = serde_json::from_slice(&single.stdout).unwrap();
    assert_eq!(report["files"][0]["path"], "sample.ktr");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn imports_and_runs_a_pentaho_transformation() {
    let dir = std::env::temp_dir().join(format!("hoppin-kettle-import-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let source = dir.join("source.ktr");
    std::fs::write(&source, r#"<transformation><info><name>sample</name></info>
<order><hop><from>source</from><to>out</to><enabled>Y</enabled></hop></order>
<step><name>source</name><type>DataGrid</type>
<fields><field><name>name</name><type>String</type></field></fields>
<data><line><item>東京</item></line><line><item>大阪</item></line></data></step>
<step><name>out</name><type>TextFileOutput</type><file><name>result</name><extention>csv</extention></file><separator>,</separator><header>Y</header></step>
</transformation>"#).unwrap();
    let binary = env!("CARGO_BIN_EXE_hoppin").to_string();
    let analysis = Command::new(&binary)
        .args(["kettle", "analyze", "--json"])
        .arg(&source)
        .output()
        .unwrap();
    assert!(analysis.status.success());
    let report: serde_json::Value = serde_json::from_slice(&analysis.stdout).unwrap();
    assert!(matches!(
        report["files"][0]["status"].as_str(),
        Some("importable" | "importable_with_notes")
    ));
    assert!(!dir.join("source.hoppin.toml").exists());
    let imported = Command::new(&binary)
        .args(["kettle", "import"])
        .arg(&source)
        .output()
        .unwrap();
    assert!(
        imported.status.success(),
        "{}",
        String::from_utf8_lossy(&imported.stderr)
    );
    let definition = dir.join("source.hoppin.toml");
    let run = Command::new(&binary)
        .arg("run")
        .arg(&definition)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("result.csv")).unwrap(),
        "name\n東京\n大阪\n".replace("\n", if cfg!(windows) { "\r\n" } else { "\n" })
    );
    let repeated = Command::new(&binary)
        .args(["kettle", "import"])
        .arg(&source)
        .output()
        .unwrap();
    assert!(!repeated.status.success());
    std::fs::write(
        &source,
        r#"<transformation><step><name>unsafe</name><type>Unknown</type></step></transformation>"#,
    )
    .unwrap();
    let missing = dir.join("unsupported.toml");
    let unsupported = Command::new(&binary)
        .args(["kettle", "import", "-o"])
        .arg(&missing)
        .arg(&source)
        .output()
        .unwrap();
    assert!(!unsupported.status.success());
    assert!(!missing.exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn imports_job_and_its_child_or_leaves_no_files_on_failure() {
    let dir = std::env::temp_dir().join(format!("hoppin-kettle-job-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let job = dir.join("main.kjb");
    let child = dir.join("child.ktr");
    std::fs::write(&child, r#"<transformation><info><name>child</name></info>
<step><name>source</name><type>DataGrid</type><fields><field><name>name</name><type>String</type></field></fields><data><line><item>Tokyo</item></line></data></step>
<step><name>out</name><type>TextFileOutput</type><file><name>job-result</name><extention>csv</extention></file><separator>,</separator><header>Y</header></step>
<order><hop><from>source</from><to>out</to><enabled>Y</enabled></hop></order></transformation>"#).unwrap();
    let make_job = |filename: &str| {
        format!(
            r#"<job><name>main</name><entries>
<entry><name>Start</name><type>SPECIAL</type><repeat>N</repeat></entry>
<entry><name>Run child</name><type>TRANS</type><specification_method>filename</specification_method><filename>{filename}</filename><arg_from_previous>N</arg_from_previous></entry>
</entries><hops><hop><from>Start</from><to>Run child</to><enabled>Y</enabled><unconditional>Y</unconditional></hop></hops></job>"#
        )
    };
    std::fs::write(
        &job,
        make_job("${Internal.Job.Filename.Directory}/missing.ktr"),
    )
    .unwrap();
    let binary = env!("CARGO_BIN_EXE_hoppin");
    let analysis = Command::new(binary)
        .args(["kettle", "analyze", "--json"])
        .arg(&job)
        .output()
        .unwrap();
    assert!(analysis.status.success());
    let report: serde_json::Value = serde_json::from_slice(&analysis.stdout).unwrap();
    assert_eq!(report["files"][0]["status"], "not_importable");
    assert_eq!(report["files"][0]["dependencies"][0]["status"], "missing");
    assert!(!dir.join("main.hoppin.toml").exists());
    let failed = Command::new(binary)
        .args(["kettle", "import"])
        .arg(&job)
        .output()
        .unwrap();
    assert!(!failed.status.success());
    assert!(!dir.join("main.hoppin.toml").exists());
    std::fs::write(
        &job,
        make_job("${Internal.Job.Filename.Directory}/child.ktr"),
    )
    .unwrap();
    let imported = Command::new(binary)
        .args(["kettle", "import"])
        .arg(&job)
        .output()
        .unwrap();
    assert!(
        imported.status.success(),
        "{}",
        String::from_utf8_lossy(&imported.stderr)
    );
    assert!(dir.join("child.hoppin.toml").exists());
    let run = Command::new(binary)
        .arg("run")
        .arg(dir.join("main.hoppin.toml"))
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("job-result.csv")).unwrap(),
        "name\nTokyo\n".replace("\n", if cfg!(windows) { "\r\n" } else { "\n" })
    );
    // Never overwrite an existing child definition; roll back the parent.
    std::fs::remove_file(dir.join("main.hoppin.toml")).unwrap();
    std::fs::write(dir.join("child.hoppin.toml"), "preserve me").unwrap();
    let collision = Command::new(binary)
        .args(["kettle", "import"])
        .arg(&job)
        .output()
        .unwrap();
    assert!(!collision.status.success());
    assert!(!dir.join("main.hoppin.toml").exists());
    assert_eq!(
        std::fs::read_to_string(dir.join("child.hoppin.toml")).unwrap(),
        "preserve me"
    );
    // Recursive JOB entries are rejected before creating output.
    std::fs::write(
        &job,
        make_job("main.kjb").replace("<type>TRANS</type>", "<type>JOB</type>"),
    )
    .unwrap();
    let cycle = Command::new(binary)
        .args(["kettle", "import"])
        .arg(&job)
        .output()
        .unwrap();
    assert!(!cycle.status.success());
    assert!(String::from_utf8_lossy(&cycle.stderr).contains("cyclic"));
    assert!(!dir.join("main.hoppin.toml").exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn pentaho_and_hop_keep_duplicate_selected_columns_in_order() {
    let dir = std::env::temp_dir().join(format!("hoppin-select-copies-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let binary = env!("CARGO_BIN_EXE_hoppin");
    for (dialect, root, node, ext) in [
        ("kettle", "transformation", "step", "ktr"),
        ("hop", "pipeline", "transform", "hpl"),
    ] {
        let source = dir.join(format!("{dialect}.{ext}"));
        let xml = format!(
            r#"<{root}><info><name>copies</name></info>
<order><hop><from>source</from><to>select</to><enabled>Y</enabled></hop>
<hop><from>select</from><to>out</to><enabled>Y</enabled></hop></order>
<{node}><name>source</name><type>DataGrid</type>
<fields><field><name>original</name><type>String</type></field></fields>
<data><line><item>Tokyo</item></line><line><item>Osaka</item></line></data></{node}>
<{node}><name>select</name><type>SelectValues</type><fields>
<field><name>original</name></field><field><name>original</name><rename>copy1</rename></field>
<field><name>original</name><rename>copy2</rename></field><select_unspecified>N</select_unspecified>
</fields></{node}>
<{node}><name>out</name><type>TextFileOutput</type><file><name>{dialect}-result</name><extention>csv</extention></file><separator>,</separator><header>Y</header></{node}>
</{root}>"#
        );
        std::fs::write(&source, xml).unwrap();
        let imported = Command::new(binary)
            .args([dialect, "import"])
            .arg(&source)
            .output()
            .unwrap();
        assert!(
            imported.status.success(),
            "{dialect}: {}",
            String::from_utf8_lossy(&imported.stderr)
        );
        let run = Command::new(binary)
            .arg("run")
            .arg(dir.join(format!("{dialect}.hoppin.toml")))
            .output()
            .unwrap();
        assert!(
            run.status.success(),
            "{dialect}: {}",
            String::from_utf8_lossy(&run.stderr)
        );
        assert_eq!(
            std::fs::read_to_string(dir.join(format!("{dialect}-result.csv"))).unwrap(),
            "original,copy1,copy2\nTokyo,Tokyo,Tokyo\nOsaka,Osaka,Osaka\n"
                .replace("\n", if cfg!(windows) { "\r\n" } else { "\n" })
        );
    }
    // Kettle metadata options are not silently treated as simple selection.
    let source = dir.join("metadata.ktr");
    std::fs::write(&source, r#"<transformation><step><name>select</name><type>SelectValues</type><fields><meta><name>a</name><type>Date</type></meta></fields></step></transformation>"#).unwrap();
    let unsupported = Command::new(binary)
        .args(["kettle", "import"])
        .arg(source)
        .output()
        .unwrap();
    assert!(!unsupported.status.success());
    assert!(!dir.join("metadata.hoppin.toml").exists());
    let collision = dir.join("collision.ktr");
    std::fs::write(&collision, r#"<transformation><step><name>select</name><type>SelectValues</type><fields><field><name>a</name></field><field><name>a</name><rename>b</rename></field><field><name>b</name></field></fields></step></transformation>"#).unwrap();
    let unsupported = Command::new(binary)
        .args(["kettle", "import"])
        .arg(collision)
        .output()
        .unwrap();
    assert!(!unsupported.status.success());
    assert!(String::from_utf8_lossy(&unsupported.stderr).contains("overwrite"));
    assert!(!dir.join("collision.hoppin.toml").exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn pentaho_filter_routes_true_and_false_and_rejects_unmatched_hops() {
    let dir = std::env::temp_dir().join(format!("hoppin-kettle-filter-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let source = dir.join("filter.ktr");
    let xml = r#"<transformation><info><name>filter</name></info>
<order><hop><from>source</from><to>filter</to><enabled>Y</enabled></hop>
<hop><from>filter</from><to>yes</to><enabled>Y</enabled></hop>
<hop><from>filter</from><to>no</to><enabled>Y</enabled></hop></order>
<step><name>source</name><type>DataGrid</type><fields><field><name>city</name><type>String</type></field></fields>
<data><line><item>Tokyo</item></line><line><item>Osaka</item></line></data></step>
<step><name>filter</name><type>FilterRows</type><send_true_to>yes</send_true_to><send_false_to>no</send_false_to>
<compare><condition><leftvalue>city</leftvalue><function>=</function><value><type>String</type><text>Tokyo</text><isnull>N</isnull></value></condition></compare></step>
<step><name>yes</name><type>TextFileOutput</type><file><name>yes</name><extention>csv</extention></file><separator>,</separator><header>Y</header></step>
<step><name>no</name><type>TextFileOutput</type><file><name>no</name><extention>csv</extention></file><separator>,</separator><header>Y</header></step></transformation>"#;
    std::fs::write(&source, xml).unwrap();
    let binary = env!("CARGO_BIN_EXE_hoppin");
    let imported = Command::new(binary)
        .args(["kettle", "import"])
        .arg(&source)
        .output()
        .unwrap();
    assert!(
        imported.status.success(),
        "{}",
        String::from_utf8_lossy(&imported.stderr)
    );
    let definition = dir.join("filter.hoppin.toml");
    assert!(
        std::fs::read_to_string(&definition)
            .unwrap()
            .contains("NULL comparisons")
    );
    let run = Command::new(binary)
        .arg("run")
        .arg(&definition)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("yes.csv")).unwrap(),
        "city\nTokyo\n".replace("\n", if cfg!(windows) { "\r\n" } else { "\n" })
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("no.csv")).unwrap(),
        "city\nOsaka\n".replace("\n", if cfg!(windows) { "\r\n" } else { "\n" })
    );
    // When only the false target is configured, true rows are discarded.
    let false_only = dir.join("false-only.ktr");
    let xml_false_only = xml
        .replace("<send_true_to>yes</send_true_to>", "<send_true_to/>")
        .replace(
            "<hop><from>filter</from><to>yes</to><enabled>Y</enabled></hop>",
            "",
        );
    std::fs::write(&false_only, xml_false_only).unwrap();
    let imported = Command::new(binary)
        .args(["kettle", "import"])
        .arg(&false_only)
        .output()
        .unwrap();
    assert!(
        imported.status.success(),
        "{}",
        String::from_utf8_lossy(&imported.stderr)
    );
    let run = Command::new(binary)
        .arg("run")
        .arg(dir.join("false-only.hoppin.toml"))
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("no.csv")).unwrap(),
        "city\nOsaka\n".replace("\n", if cfg!(windows) { "\r\n" } else { "\n" })
    );
    let bad = dir.join("unmatched.ktr");
    std::fs::write(
        &bad,
        xml.replace(
            "<send_false_to>no</send_false_to>",
            "<send_false_to>missing</send_false_to>",
        ),
    )
    .unwrap();
    let refused = Command::new(binary)
        .args(["kettle", "import"])
        .arg(&bad)
        .output()
        .unwrap();
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("outgoing hops"));
    assert!(!dir.join("unmatched.hoppin.toml").exists());
    let bad = dir.join("true-condition.ktr");
    std::fs::write(
        &bad,
        xml.replace("<function>=</function>", "<function>TRUE</function>"),
    )
    .unwrap();
    let refused = Command::new(binary)
        .args(["kettle", "import"])
        .arg(&bad)
        .output()
        .unwrap();
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("TRUE"));
    assert!(!dir.join("true-condition.hoppin.toml").exists());
    let bad = dir.join("duplicate-hop.ktr");
    std::fs::write(&bad, xml.replace("<hop><from>filter</from><to>yes</to><enabled>Y</enabled></hop>", "<hop><from>filter</from><to>yes</to><enabled>Y</enabled></hop><hop><from>filter</from><to>yes</to><enabled>Y</enabled></hop>")).unwrap();
    let refused = Command::new(binary)
        .args(["kettle", "import"])
        .arg(&bad)
        .output()
        .unwrap();
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("outgoing hops"));
    assert!(!dir.join("duplicate-hop.hoppin.toml").exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn pentaho_database_steps_require_urls_and_run_against_sqlite() {
    let dir = std::env::temp_dir().join(format!("hoppin-kettle-db-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("metadata/rdbms")).unwrap();
    // Unrelated Hop metadata must never be treated as the Pentaho connection.
    std::fs::write(dir.join("metadata/rdbms/Source.json"), r#"{"name":"Source","rdbms":{"SQLITE":{"databaseName":"wrong.db","password":"hop-secret"}}}"#).unwrap();
    let source_url = format!("sqlite://{}?mode=rwc", dir.join("source.db").display());
    let target_url = format!("sqlite://{}?mode=rwc", dir.join("target.db").display());
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let mut source = hoppin_db::Db::connect(&source_url).await.unwrap();
        source
            .execute("CREATE TABLE source (name TEXT, amount INTEGER)")
            .await
            .unwrap();
        source
            .execute("INSERT INTO source VALUES ('東京', 42), ('大阪', 17)")
            .await
            .unwrap();
        let mut target = hoppin_db::Db::connect(&target_url).await.unwrap();
        target
            .execute("CREATE TABLE target (city TEXT, amount INTEGER)")
            .await
            .unwrap();
    });
    let input = dir.join("database.ktr");
    let xml = r#"<transformation><info><name>database</name><parameters><parameter><name>DB_PASSWORD</name><default_value>parameter-secret</default_value></parameter></parameters></info>
<connection><name>Source</name><password>pentaho-secret</password></connection>
<connection><name>Target</name><password>other-secret</password></connection>
<order><hop><from>read</from><to>write</to><enabled>Y</enabled></hop></order>
<step><name>read</name><type>TableInput</type><connection>Source</connection><sql>SELECT name, amount FROM source</sql><limit>0</limit><variables_active>N</variables_active></step>
<step><name>write</name><type>TableOutput</type><connection>Target</connection><table>target</table><specify_fields>Y</specify_fields><fields>
<field><stream_name>name</stream_name><column_name>city</column_name></field>
<field><stream_name>amount</stream_name><column_name>amount</column_name></field>
</fields></step></transformation>"#;
    std::fs::write(&input, xml).unwrap();
    let bin = env!("CARGO_BIN_EXE_hoppin");
    let run = |args: &[&str]| Command::new(bin).args(args).output().unwrap();
    let analysis = run(&["kettle", "analyze", "--json", input.to_str().unwrap()]);
    assert!(analysis.status.success());
    let report = String::from_utf8(analysis.stdout).unwrap();
    assert!(report.contains("importable_with_notes"), "{report}");
    for secret in [
        "pentaho-secret",
        "other-secret",
        "hop-secret",
        "wrong.db",
        "parameter-secret",
    ] {
        assert!(!report.contains(secret));
    }
    let imported = run(&["kettle", "import", input.to_str().unwrap()]);
    assert!(
        imported.status.success(),
        "{}",
        String::from_utf8_lossy(&imported.stderr)
    );
    let definition = dir.join("database.hoppin.toml");
    let text = std::fs::read_to_string(&definition).unwrap();
    for secret in [
        "pentaho-secret",
        "other-secret",
        "hop-secret",
        "wrong.db",
        "parameter-secret",
    ] {
        assert!(!text.contains(secret));
    }
    assert!(text.contains("SOURCE_URL") && text.contains("TARGET_URL"));
    let result = run(&[
        "run",
        definition.to_str().unwrap(),
        "--param",
        &format!("SOURCE_URL={source_url}"),
        "--param",
        &format!("TARGET_URL={target_url}"),
    ]);
    assert!(
        result.status.success(),
        "{} {}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    let rows = rt.block_on(async {
        hoppin_db::Db::connect(&target_url)
            .await
            .unwrap()
            .query_text("SELECT city, amount FROM target ORDER BY amount DESC")
            .await
            .unwrap()
    });
    assert_eq!(
        rows,
        vec![
            vec![Some("東京".into()), Some("42".into())],
            vec![Some("大阪".into()), Some("17".into())]
        ]
    );

    // Reject options that would otherwise silently alter the results, and do not create output.
    for (n, changed) in [
        ("limit", xml.replace("<limit>0</limit>", "<limit>2</limit>")),
        (
            "keys",
            xml.replace(
                "<table>target</table>",
                "<table>target</table><return_keys>Y</return_keys>",
            ),
        ),
        (
            "collision",
            xml.replace(
                "<connection>Target</connection>",
                "<connection>source</connection>",
            ),
        ),
        ("parameter", xml.replace("DB_PASSWORD", "SOURCE_URL")),
    ] {
        let path = dir.join(format!("{n}.ktr"));
        std::fs::write(&path, changed).unwrap();
        let output = run(&["kettle", "import", path.to_str().unwrap()]);
        assert!(!output.status.success(), "{n}");
        assert!(!dir.join(format!("{n}.hoppin.toml")).exists(), "{n}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn pentaho_shared_sqlite_connection_defaults_are_explicit_and_safe() {
    let dir = std::env::temp_dir().join(format!("hoppin-kettle-shared-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let db_path = dir.join("source.db");
    let db_url = format!("sqlite://{}?mode=rwc", db_path.display());
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let mut db = hoppin_db::Db::connect(&db_url).await.unwrap();
        db.execute("CREATE TABLE source (city TEXT)").await.unwrap();
        db.execute("INSERT INTO source VALUES ('東京')")
            .await
            .unwrap();
    });
    let shared = dir.join("shared.xml");
    let xml = format!(
        r#"<sharedobjects><connection><name>Shared</name><type>SQLITE</type><access>Native</access><database>{}</database></connection><connection><name>Private</name><type>MYSQL</type><password>shared-secret</password></connection></sharedobjects>"#,
        db_path.display()
    );
    std::fs::write(&shared, &xml).unwrap();
    let source = dir.join("shared.ktr");
    let transformation = r#"<transformation><info><name>shared</name></info><order><hop><from>read</from><to>out</to><enabled>Y</enabled></hop></order>
<step><name>read</name><type>TableInput</type><connection>Shared</connection><sql>SELECT city FROM source</sql><limit>0</limit></step>
<step><name>out</name><type>TextFileOutput</type><file><name>out</name><extention>csv</extention></file><separator>,</separator><header>Y</header></step></transformation>"#;
    std::fs::write(&source, transformation).unwrap();
    let bin = env!("CARGO_BIN_EXE_hoppin");
    let invoke = |args: &[&str]| Command::new(bin).args(args).output().unwrap();
    let shared_name = shared.to_str().unwrap();
    let source_name = source.to_str().unwrap();
    let output = invoke(&[
        "kettle",
        "analyze",
        "--json",
        "--shared-objects",
        shared_name,
        source_name,
    ]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!String::from_utf8_lossy(&output.stdout).contains("shared-secret"));
    let output = invoke(&[
        "kettle",
        "import",
        "--shared-objects",
        shared_name,
        source_name,
    ]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let def = dir.join("shared.hoppin.toml");
    let text = std::fs::read_to_string(&def).unwrap();
    if cfg!(unix) {
        assert!(
            text.contains(&format!("sqlite://{}", db_path.display())),
            "{text}"
        );
        assert!(!text.contains("requires a database URL; set SHARED_URL"));
    } else {
        assert!(
            text.contains("requires a database URL; set SHARED_URL"),
            "{text}"
        );
        assert!(
            !text.contains(&format!("sqlite://{}", db_path.display())),
            "{text}"
        );
    }
    assert!(!text.contains("shared-secret"));
    let execute = |path: &str| {
        let mut command = Command::new(bin);
        command.args(["run", path]);
        if !cfg!(unix) {
            command.env("SHARED_URL", &db_url);
        }
        command.output().unwrap()
    };
    let output = execute(def.to_str().unwrap());
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("out.csv")).unwrap(),
        "city\n東京\n".replace("\n", if cfg!(windows) { "\r\n" } else { "\n" })
    );

    // No implicit access to shared.xml, and ambiguous or credential-bearing
    // definitions must not get an inferred URL.
    for (name, content, use_shared) in [
        ("implicit", transformation.to_string(), false),
        ("ambiguous", transformation.replace("<order>", &format!("<connection><name>Shared</name><type>SQLITE</type><database>{}</database></connection><order>", db_path.display())), true),
        ("credentials", transformation.replace("<connection>Shared</connection>", "<connection>Private</connection>"), true),
    ] {
        let path = dir.join(format!("{name}.ktr"));
        std::fs::write(&path, content).unwrap();
        let args = if use_shared { vec!["kettle", "import", "--shared-objects", shared_name, path.to_str().unwrap()] } else { vec!["kettle", "import", path.to_str().unwrap()] };
        let output = invoke(&args);
        assert!(output.status.success(), "{name}: {}", String::from_utf8_lossy(&output.stderr));
        let text = std::fs::read_to_string(dir.join(format!("{name}.hoppin.toml"))).unwrap();
        assert!(!text.contains(&format!("sqlite://{}", db_path.display())), "{name}: {text}");
        assert!(!text.contains("shared-secret"));
    }
    // The explicit shared file also applies to child transformations of a job.
    let nested = dir.join("nested.ktr");
    std::fs::write(
        &nested,
        transformation.replace(
            "<name>out</name><extention>",
            "<name>nested-result</name><extention>",
        ),
    )
    .unwrap();
    let job = dir.join("nested-job.kjb");
    std::fs::write(&job, r#"<job><name>job</name><entries>
<entry><name>Start</name><type>SPECIAL</type><repeat>N</repeat></entry>
<entry><name>Run</name><type>TRANS</type><specification_method>filename</specification_method><filename>${Internal.Job.Filename.Directory}/nested.ktr</filename></entry>
</entries><hops><hop><from>Start</from><to>Run</to><enabled>Y</enabled><unconditional>Y</unconditional></hop></hops></job>"#).unwrap();
    let result = invoke(&[
        "kettle",
        "import",
        "--shared-objects",
        shared_name,
        job.to_str().unwrap(),
    ]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let child = std::fs::read_to_string(dir.join("nested.hoppin.toml")).unwrap();
    if cfg!(unix) {
        assert!(child.contains(&format!("sqlite://{}", db_path.display())));
    } else {
        assert!(!child.contains(&format!("sqlite://{}", db_path.display())));
        assert!(child.contains("${SHARED_URL}"));
    }
    let result = execute(dir.join("nested-job.hoppin.toml").to_str().unwrap());
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("nested-result.csv")).unwrap(),
        "city\n東京\n".replace("\n", if cfg!(windows) { "\r\n" } else { "\n" })
    );

    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn pentaho_csv_analyzes_imports_and_runs() {
    let dir = std::env::temp_dir().join(format!("hoppin-kettle-csv-cli-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("files")).unwrap();
    std::fs::write(dir.join("files/input.csv"), "unused;id;name\nx;12;東京\n").unwrap();
    let source = dir.join("sample.ktr");
    let xml = r#"<transformation><info><name>csv</name></info>
<order><hop><from>input</from><to>output</to><enabled>Y</enabled></hop></order>
<step><name>input</name><type>CsvInput</type><filename>${Internal.Transformation.Filename.Directory}/files/input.csv</filename><separator>;</separator><enclosure>"</enclosure><header>Y</header><add_filename_result>Y</add_filename_result>
<fields><field><name>name</name><type>String</type></field><field><name>id</name><type>Integer</type></field></fields></step>
<step><name>output</name><type>TextFileOutput</type><file><name>${Internal.Transformation.Filename.Directory}/result</name><extention>csv</extention></file><separator>,</separator><header>Y</header></step></transformation>"#;
    std::fs::write(&source, xml).unwrap();
    let binary = env!("CARGO_BIN_EXE_hoppin");
    let analysis = Command::new(binary)
        .args(["kettle", "analyze", "--json"])
        .arg(&source)
        .output()
        .unwrap();
    assert!(
        analysis.status.success(),
        "{}",
        String::from_utf8_lossy(&analysis.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&analysis.stdout).unwrap();
    assert_eq!(report["files"][0]["status"], "importable_with_notes");
    let imported = Command::new(binary)
        .args(["kettle", "import"])
        .arg(&source)
        .output()
        .unwrap();
    assert!(
        imported.status.success(),
        "{}",
        String::from_utf8_lossy(&imported.stderr)
    );
    let output = dir.join("sample.hoppin.toml");
    let text = std::fs::read_to_string(&output).unwrap();
    assert!(text.contains("input filename is not added"));
    assert!(!text.contains("Internal.Transformation.Filename.Directory"));
    let run = Command::new(binary)
        .arg("run")
        .arg(&output)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("result.csv")).unwrap(),
        "name,id\n東京,12\n".replace("\n", if cfg!(windows) { "\r\n" } else { "\n" })
    );
    let unsupported = dir.join("unsupported.ktr");
    std::fs::write(
        &unsupported,
        xml.replace(
            "<header>Y</header>",
            "<header>Y</header><include_filename>Y</include_filename>",
        ),
    )
    .unwrap();
    let failed = Command::new(binary)
        .args(["kettle", "import"])
        .arg(&unsupported)
        .output()
        .unwrap();
    assert!(!failed.status.success());
    assert!(!dir.join("unsupported.hoppin.toml").exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn imports_renamed_step_tags_and_runs() {
    let dir = std::env::temp_dir().join(format!("hoppin-kettle-join-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let grid = |name: &str, field: &str, rows: &str| {
        format!(
            "<step><name>{name}</name><type>DataGrid</type><fields><field><name>id</name><type>String</type></field><field><name>{field}</name><type>String</type></field></fields><data>{rows}</data></step>"
        )
    };
    let line = |a: &str, b: &str| format!("<line><item>{a}</item><item>{b}</item></line>");
    let hop =
        |a: &str, b: &str| format!("<hop><from>{a}</from><to>{b}</to><enabled>Y</enabled></hop>");
    let sort = |name: &str| {
        format!(
            "<step><name>{name}</name><type>SortRows</type><fields><field><name>id</name><ascending>Y</ascending></field></fields></step>"
        )
    };
    let xml = format!(
        "<transformation><info><name>j</name></info><order>{}{}{}{}{}</order>{}{}{}{}\
<step><name>join</name><type>MergeJoin</type><join_type>INNER</join_type><step1>sort a</step1><step2>sort b</step2><keys_1><key>id</key></keys_1><keys_2><key>id</key></keys_2></step>\
<step><name>out</name><type>TextFileOutput</type><file><name>${{Internal.Transformation.Filename.Directory}}/out</name><extention>csv</extention></file><separator>,</separator><header>Y</header></step></transformation>",
        hop("a", "sort a"),
        hop("b", "sort b"),
        hop("sort a", "join"),
        hop("sort b", "join"),
        hop("join", "out"),
        grid("a", "left", &(line("2", "x") + &line("1", "y"))),
        grid("b", "right", &(line("1", "z"))),
        sort("sort a"),
        sort("sort b"),
    );
    let source = dir.join("join.ktr");
    std::fs::write(&source, xml).unwrap();
    let binary = env!("CARGO_BIN_EXE_hoppin");
    let imported = Command::new(binary)
        .args(["kettle", "import"])
        .arg(&source)
        .output()
        .unwrap();
    assert!(
        imported.status.success(),
        "{}",
        String::from_utf8_lossy(&imported.stderr)
    );
    let run = Command::new(binary)
        .arg("run")
        .arg(dir.join("join.hoppin.toml"))
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let text = std::fs::read_to_string(dir.join("out.csv")).unwrap();
    assert!(
        text.contains('y') && text.contains('z') && !text.contains('x'),
        "{text}"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn refuses_duplicate_step_names_without_crashing() {
    let dir = std::env::temp_dir().join(format!("hoppin-kettle-dup-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let source = dir.join("dup.ktr");
    std::fs::write(
        &source,
        "<transformation><step><name>a</name><type>Dummy</type></step><step><name>a</name><type>Dummy</type></step></transformation>",
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .args(["kettle", "import"])
        .arg(&source)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("both named"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn imports_job_entries_and_dummy_start_entries() {
    let dir = std::env::temp_dir().join(format!("hoppin-kettle-entries-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let source = dir.join("job.kjb");
    let entry = |name: &str, ty: &str, extra: &str| {
        format!("<entry><name>{name}</name><type>{ty}</type>{extra}</entry>")
    };
    let hop = |a: &str, b: &str| {
        format!(
            "<hop><from>{a}</from><to>{b}</to><enabled>Y</enabled><unconditional>Y</unconditional></hop>"
        )
    };
    let xml = format!(
        "<job><name>j</name><entries>{}{}{}{}</entries><hops>{}{}{}</hops></job>",
        entry("Start", "SPECIAL", "<start>Y</start>"),
        entry("hold", "SPECIAL", "<start>N</start><dummy>Y</dummy>"),
        entry("note", "WRITE_TO_LOG", "<logmessage>done</logmessage>"),
        entry("ok", "SUCCESS", ""),
        hop("Start", "hold"),
        hop("hold", "note"),
        hop("note", "ok"),
    );
    std::fs::write(&source, xml).unwrap();
    let binary = env!("CARGO_BIN_EXE_hoppin");
    let imported = Command::new(binary)
        .args(["kettle", "import"])
        .arg(&source)
        .output()
        .unwrap();
    assert!(
        imported.status.success(),
        "{}",
        String::from_utf8_lossy(&imported.stderr)
    );
    let run = Command::new(binary)
        .arg("run")
        .arg(dir.join("job.hoppin.toml"))
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    std::fs::remove_dir_all(dir).unwrap();
}

/// Cases where the output differed from Pentaho's before they were fixed.
#[test]
fn matches_pentaho_on_xml_paths_replacements_and_written_numbers() {
    let dir = std::env::temp_dir().join(format!("hoppin-kettle-parity-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("files")).unwrap();
    std::fs::write(
        dir.join("files/in.xml"),
        "<l><p><id>A</id></p><p><id>B</id></p></l>",
    )
    .unwrap();
    let ktr = dir.join("parity.ktr");
    std::fs::write(
        &ktr,
        r#"<transformation><order>
<hop><from>xml</from><to>replace</to><enabled>Y</enabled></hop>
<hop><from>replace</from><to>out</to><enabled>Y</enabled></hop>
<hop><from>grid</from><to>out2</to><enabled>Y</enabled></hop>
</order>
<step><name>xml</name><type>getXMLData</type><loopxpath>l/p</loopxpath>
<file><name>${Internal.Transformation.Filename.Directory}\files\in.xml</name></file>
<fields><field><name>code</name><xpath>id</xpath><element_type>node</element_type><type>String</type></field></fields></step>
<step><name>replace</name><type>ReplaceString</type><fields><field><in_stream_name>code</in_stream_name><use_regex>yes</use_regex>
<replace_string>(A|B)</replace_string><replace_by_string>\u$1\$</replace_by_string></field></fields></step>
<step><name>out</name><type>TextFileOutput</type><separator>;</separator><header>Y</header><format>Unix</format>
<file><name>${Internal.Transformation.Filename.Directory}/xml-out</name><extention>csv</extention></file></step>
<step><name>grid</name><type>DataGrid</type><fields>
<field><name>month</name><type>Integer</type></field>
<field><name>amount</name><type>Number</type><format>0.00</format><decimal>,</decimal><group>.</group></field>
</fields><data><line><item>02</item><item>1.234,50</item></line></data></step>
<step><name>out2</name><type>TextFileOutput</type><separator>;</separator><header>Y</header><format>Unix</format>
<file><name>${Internal.Transformation.Filename.Directory}/grid-out</name><extention>csv</extention></file></step>
</transformation>"#,
    )
    .unwrap();
    let toml = dir.join("parity.hoppin.toml");
    for (args, file) in [(vec!["kettle", "import"], &ktr), (vec!["run"], &toml)] {
        let out = Command::new(env!("CARGO_BIN_EXE_hoppin"))
            .args(&args)
            .arg(file)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let read = |f: &str| std::fs::read_to_string(dir.join(f)).unwrap();
    assert_eq!(read("xml-out.csv"), "code\nuA$\nuB$\n");
    assert_eq!(read("grid-out.csv"), "month;amount\n2;1234.50\n");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn analyze_names_what_is_unsupported_without_values() {
    let dir = std::env::temp_dir().join(format!("hoppin-kettle-reason-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("a.ktr"),
        r#"<transformation><step><name>code</name><type>UserDefinedJavaClass</type></step></transformation>"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("b.ktr"),
        r#"<transformation><step><name>calc</name><type>ScriptValueMod</type><jsScripts><jsScript><jsScript_type>0</jsScript_type><jsScript_name>s</jsScript_name><jsScript_script>var token = connect("hunter2");</jsScript_script></jsScript></jsScripts></step></transformation>"#,
    )
    .unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .args(["kettle", "analyze", "--json", dir.to_str().unwrap()])
        .output()
        .unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(
        text.contains("UserDefinedJavaClass is not supported"),
        "{text}"
    );
    assert!(text.contains("calc (ScriptValueMod)"), "{text}");
    assert!(!text.contains("hunter2"), "{text}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_draft_marks_unsupported_steps_and_entries() {
    let dir = std::env::temp_dir().join(format!("hoppin-kettle-draft-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // A source step, a step with a setting the importer refuses, and a job
    // entry with no equivalent.
    std::fs::write(
        dir.join("t.ktr"),
        r#"<transformation><info><name>t</name></info><order><hop><from>read</from><to>keep</to><enabled>Y</enabled></hop></order>
<step><name>read</name><type>KafkaConsumerInput</type></step>
<step><name>keep</name><type>Dummy</type></step></transformation>"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("j.kjb"),
        r#"<job><name>j</name><entries>
<entry><name>Start</name><type>SPECIAL</type><start>Y</start></entry>
<entry><name>check</name><type>EVAL</type></entry>
</entries><hops><hop><from>Start</from><to>check</to><enabled>Y</enabled><unconditional>Y</unconditional></hop></hops></job>"#,
    )
    .unwrap();
    let run = |args: &[&str]| {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_hoppin"))
            .args(args)
            .current_dir(&dir)
            .output()
            .unwrap();
        let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
        text.push_str(&String::from_utf8_lossy(&out.stderr));
        (out.status.success(), text)
    };
    for (source, draft) in [("t.ktr", "t.draft.toml"), ("j.kjb", "j.draft.toml")] {
        let (ok, text) = run(&["kettle", "import", "--draft", source]);
        assert!(ok, "{text}");
        let written = std::fs::read_to_string(dir.join(draft)).unwrap();
        assert!(written.contains("type = \"todo\""), "{written}");
        let (ok, text) = run(&["run", draft]);
        assert!(!ok && text.contains("this is a draft"), "{text}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}
