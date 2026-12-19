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
        "name\n東京\n大阪\n"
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
        "name\nTokyo\n"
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
        "city\nTokyo\n"
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("no.csv")).unwrap(),
        "city\nOsaka\n"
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
        "city\nOsaka\n"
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
        "name,id\n東京,12\n"
    );
    let unsupported = dir.join("unsupported.ktr");
    std::fs::write(
        &unsupported,
        xml.replace(
            "<header>Y</header>",
            "<header>Y</header><parallel>Y</parallel>",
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
