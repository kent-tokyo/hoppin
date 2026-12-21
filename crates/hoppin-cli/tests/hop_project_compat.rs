use std::path::Path;
use std::process::{Command, Output};

// Hop RowGenerator stores the Value field as <nullif>.
const SAMPLE: &str = r#"
<pipeline><info><name>sample</name></info><order>
<hop><from>source</from><to>month_start</to><enabled>Y</enabled></hop>
<hop><from>month_start</from><to>columns</to><enabled>Y</enabled></hop>
<hop><from>columns</from><to>output</to><enabled>Y</enabled></hop>
</order>
<transform><name>source</name><type>RowGenerator</type><limit>1</limit><never_ending>N</never_ending>
<fields><field><name>code</name><type>String</type><nullif>00123</nullif></field>
<field><name>ym</name><type>String</type><nullif>2026/04</nullif></field>
<field><name>memo</name><type>String</type><nullif>test</nullif></field></fields></transform>
<transform><name>month_start</name><type>ScriptValueMod</type>
<jsScripts><jsScript><jsScript_type>0</jsScript_type><jsScript_name>month</jsScript_name>
<jsScript_script><![CDATA[
ym = (ym != null && ym != "" && String(ym).match(/^\d{4}\/\d{2}$/)) ? String(ym) + "/01" : ym;
]]></jsScript_script></jsScript></jsScripts>
<fields><field><name>ym</name><rename>ym</rename><type>String</type><replace>Y</replace></field></fields>
</transform>
<transform><name>columns</name><type>SelectValues</type><fields>
<field><name>code</name><rename>CODE</rename></field>
<field><name>ym</name><rename>MONTH_START</rename></field><select_unspecified>N</select_unspecified>
</fields></transform>
<transform><name>output</name><type>TextFileOutput</type>
<separator>,</separator><enclosure>"</enclosure><enclosure_forced>Y</enclosure_forced>
<header>Y</header><format>Unix</format><encoding>UTF-8</encoding>
<file><name>sample-output.csv</name><extention/><append>N</append><split>N</split></file>
<fields/></transform></pipeline>"#;

const FLOW: &str = r#"
<workflow><name>sample_workflow</name><actions>
<action><name>Start</name><type>SPECIAL</type><start>Y</start><repeat>N</repeat></action>
<action><name>ready</name><type>FILES_EXIST</type><fields><field><name>${PROJECT_HOME}/ready.flag</name></field></fields></action>
<action><name>convert</name><type>PIPELINE</type><filename>${PROJECT_HOME}/sample.hpl</filename>
<run_configuration>local</run_configuration><wait_until_finished>Y</wait_until_finished></action>
<action><name>done</name><type>SUCCESS</type></action>
<action><name>failed</name><type>ABORT</type><message>Conversion failed</message><loglevel>Error</loglevel></action>
</actions><hops>
<hop><from>Start</from><to>ready</to><enabled>Y</enabled><unconditional>Y</unconditional></hop>
<hop><from>ready</from><to>convert</to><enabled>Y</enabled><unconditional>N</unconditional><evaluation>Y</evaluation></hop>
<hop><from>ready</from><to>done</to><enabled>Y</enabled><unconditional>N</unconditional><evaluation>N</evaluation></hop>
<hop><from>convert</from><to>done</to><enabled>Y</enabled><unconditional>N</unconditional><evaluation>Y</evaluation></hop>
<hop><from>convert</from><to>failed</to><enabled>Y</enabled><unconditional>N</unconditional><evaluation>N</evaluation></hop>
</hops></workflow>"#;

fn cli(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap()
}

fn read_json(output: &Output) -> serde_json::Value {
    serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
        panic!(
            "{error}\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    })
}

#[test]
fn appendix_imports_and_runs_both_selection_modes_and_workflow_outcomes() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    std::fs::write(dir.join("project-config.json"), "{}").unwrap();
    std::fs::write(dir.join("sample.hpl"), SAMPLE).unwrap();
    let workflow = FLOW.replace("</actions>", r#"
        <action><name>unconnected</name><type>FILES_EXIST</type><filename>unused</filename></action>
        <action><name>must not run</name><type>ABORT</type></action>
        </actions>"#).replace("</hops>", r#"
        <hop><from>unconnected</from><to>must not run</to><enabled>Y</enabled><unconditional>Y</unconditional></hop>
        </hops>"#);
    std::fs::write(dir.join("sample_workflow.hwf"), workflow).unwrap();
    // This independent definition has no callers and must still be imported.
    let standalone = SAMPLE.replace("<name>sample</name>", "<name>単独 実行</name>");
    std::fs::write(dir.join("単独 実行.hpl"), standalone).unwrap();
    let dry = cli(dir, &["hop", "import", "--dry-run", "--json", "."]);
    assert!(dry.status.success(), "{}", read_json(&dry));
    assert_eq!(read_json(&dry)["dry_run"], true);
    assert!(!dir.join("sample.hoppin.toml").exists());
    let import = cli(dir, &["hop", "import", "--json", "."]);
    let result = read_json(&import);
    assert!(import.status.success(), "{result}");
    assert_eq!(result["files"].as_array().unwrap().len(), 3, "{result}");
    assert!(dir.join("単独 実行.hoppin.toml").exists());
    assert!(!dir.join("sample-output.csv").exists());

    let run = || cli(dir, &["run", "--json", "sample_workflow.hoppin.toml"]);
    let missing = run();
    assert!(missing.status.success(), "{}", read_json(&missing));
    assert_eq!(read_json(&missing)["actions"].as_array().unwrap().len(), 2);
    assert!(!dir.join("sample-output.csv").exists());

    std::fs::write(dir.join("ready.flag"), "").unwrap();
    for keep in [false, true] {
        if keep {
            let source = SAMPLE.replace("<select_unspecified>N", "<select_unspecified>Y");
            std::fs::write(dir.join("sample.hpl"), source).unwrap();
            let import = cli(dir, &["hop", "import", "--force", "sample.hpl"]);
            assert!(import.status.success(), "{import:?}");
        }
        let success = run();
        let report = read_json(&success);
        assert!(success.status.success(), "{report}");
        assert_eq!(report["actions"][1]["name"], "convert");
        assert_eq!(report["actions"][2]["name"], "done");
        let csv = std::fs::read_to_string(dir.join("sample-output.csv")).unwrap();
        let expected = if keep {
            "\"CODE\",\"MONTH_START\",\"memo\"\n\"00123\",\"2026/04/01\",\"test\"\n"
        } else {
            "\"CODE\",\"MONTH_START\"\n\"00123\",\"2026/04/01\"\n"
        };
        assert_eq!(csv, expected);
    }

    std::fs::write(dir.join("sample.hoppin.toml"), "invalid").unwrap();
    let failed = run();
    let report = read_json(&failed);
    assert!(!failed.status.success());
    assert_eq!(report["actions"][1]["name"], "convert");
    assert_eq!(report["actions"][1]["ok"], false);
    assert_eq!(report["actions"][2]["name"], "failed");
}

#[test]
fn duplicate_enabled_hops_are_in_analysis_and_block_import() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    std::fs::write(dir.join("sample.hpl"), SAMPLE).unwrap();
    let duplicate = FLOW.replace(
        "</hops>",
        "<hop><from>ready</from><to>convert</to><enabled>Y</enabled><evaluation>Y</evaluation></hop></hops>",
    );
    std::fs::write(dir.join("sample_workflow.hwf"), duplicate).unwrap();
    let analysis = cli(dir, &["hop", "analyze", "--json", "."]);
    let analysis = read_json(&analysis).to_string();
    assert!(analysis.contains("hops 2 and 6 overlap"), "{analysis}");
    let import = cli(dir, &["hop", "import", "--json", "."]);
    assert!(!import.status.success());
    let report = read_json(&import);
    assert!(
        report.to_string().contains("hops 2 and 6 overlap"),
        "{report}"
    );
    assert!(!dir.join("sample_workflow.hoppin.toml").exists());
    assert!(dir.join("sample.hoppin.toml").exists());
}

#[cfg(unix)]
#[test]
fn hop_external_program_preserves_empty_arguments_and_working_directory() {
    use std::os::unix::fs::PermissionsExt;

    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    std::fs::write(dir.join("project-config.json"), "{}").unwrap();
    let executable = dir.join("確認 プログラム");
    std::fs::write(&executable, "#!/bin/sh\n[ \"$#\" -eq 3 ] && [ \"$1\" = '  店舗 A  ' ] && [ -z \"$2\" ] && [ \"$3\" = 'a\"b' ] && [ -e ./ready.flag ]\n").unwrap();
    std::fs::set_permissions(executable, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::write(dir.join("ready.flag"), "").unwrap();
    let wf = r#"<workflow><name>shell</name><actions>
<action><name>start</name><type>SPECIAL</type><start>Y</start></action>
<action><name>check</name><type>SHELL</type><filename>${PROJECT_HOME}/確認 プログラム</filename>
<work_directory>${PROJECT_HOME}</work_directory>
<arguments><argument>  店舗 A  </argument><argument/><argument>a"b</argument></arguments>
</action></actions><hops><hop><from>start</from><to>check</to><enabled>Y</enabled><unconditional>Y</unconditional></hop></hops></workflow>"#;
    std::fs::write(dir.join("shell.hwf"), wf).unwrap();
    let import = cli(dir, &["hop", "import", "shell.hwf"]);
    assert!(import.status.success(), "{import:?}");
    let run = cli(dir, &["run", "--json", "shell.hoppin.toml"]);
    assert!(run.status.success(), "{}", read_json(&run));
    std::fs::remove_file(dir.join("ready.flag")).unwrap();
    let run = cli(dir, &["run", "--json", "shell.hoppin.toml"]);
    assert!(!run.status.success());
}

#[test]
fn rest_import_keeps_timeout_and_result_names_without_expanding_webhook() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let xml = r#"<pipeline><info><name>notification</name></info><order>
 <hop><from>row</from><to>send</to><enabled>Y</enabled></hop></order>
 <transform><name>row</name><type>RowGenerator</type><limit>1</limit><fields>
 <field><name>payload</name><type>String</type><nullif>{}</nullif></field>
 </fields></transform>
 <transform><name>send</name><type>Rest</type><url>${WEBHOOK_URL}</url>
 <method>POST</method><bodyField>payload</bodyField><applicationType>JSON</applicationType>
 <connectionTimeout>10000</connectionTimeout><readTimeout>10000</readTimeout>
 <result><fieldname>response</fieldname><code>status</code><response_time>elapsed</response_time></result>
 </transform></pipeline>"#;
    std::fs::write(dir.join("notification.hpl"), xml).unwrap();
    std::fs::write(
        dir.join("env.json"),
        r#"{"variables":[{"name":"WEBHOOK_URL","value":"https://example.invalid/private-path"}]}"#,
    )
    .unwrap();
    let out = cli(
        dir,
        &[
            "hop",
            "import",
            "--json",
            "--env",
            "env.json",
            "notification.hpl",
        ],
    );
    assert!(out.status.success(), "{}", read_json(&out));
    assert!(!String::from_utf8_lossy(&out.stdout).contains("private-path"));
    let def = std::fs::read_to_string(dir.join("notification.hoppin.toml")).unwrap();
    assert!(!def.contains("private-path"));
    for expected in [
        "connect-timeout-ms = 10000",
        "read-timeout-ms = 10000",
        "no-retry = true",
        "hide-endpoint = true",
        "result = \"response\"",
        "status = \"status\"",
        "time = \"elapsed\"",
    ] {
        assert!(def.contains(expected), "{def}");
    }
}

#[test]
fn sql_import_preserves_script_and_supports_explicit_snowflake_connection() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let script = "EXECUTE IMMEDIATE $$ BEGIN RETURN '${YYYYMM}; $1'; END; $$";
    let source = format!(
        r#"<pipeline><info><name>execute_once</name></info><order>
 <hop><from>trigger</from><to>sql</to><enabled>Y</enabled></hop></order>
 <transform><name>trigger</name><type>RowGenerator</type><fields/><limit>1</limit></transform>
 <transform><name>sql</name><type>ExecSQL</type><connection>DEMO</connection>
 <sql><![CDATA[{script}]]></sql><execute_each_row>N</execute_each_row>
 <single_statement>N</single_statement><variable_substitution>Y</variable_substitution>
 </transform></pipeline>"#
    );
    std::fs::write(dir.join("sql.hpl"), source).unwrap();
    std::fs::write(
        dir.join("env.json"),
        r#"{"variables":[{"name":"DEMO_URL","value":"snowflake://"}]}"#,
    )
    .unwrap();
    let result = cli(
        dir,
        &["hop", "import", "--json", "--env", "env.json", "sql.hpl"],
    );
    assert!(result.status.success(), "{}", read_json(&result));
    let text = std::fs::read_to_string(dir.join("sql.hoppin.toml")).unwrap();
    assert!(text.contains(script), "{text}");
    assert!(text.contains("DEMO_URL = \"snowflake://\""), "{text}");
    assert!(!text.contains("literal-sql = true"), "{text}");
    assert!(!text.contains("single-statement = true"), "{text}");
    assert_eq!(text.matches("type = \"db-query\"").count(), 1);
}

#[test]
fn text_file_input_keeps_data_between_headers_and_footers() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    std::fs::write(
        dir.join("input.csv"),
        "\u{feff}Report title\r\nid;value\r\n1;\"first\r\nsecond\"\r\n2;last\r\ntotal;2\r\nEnd of report\r\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("report.hpl"),
        r#"
<pipeline><info><name>report</name></info>
<order><hop><from>input</from><to>output</to><enabled>Y</enabled></hop></order>
<transform><name>input</name><type>TextFileInput2</type>
<file_type>CSV</file_type><separator>;</separator><enclosure>"</enclosure><encoding>UTF-8</encoding>
<header>Y</header><nr_headerlines>2</nr_headerlines><footer>Y</footer><nr_footerlines>2</nr_footerlines>
<file><name>input.csv</name></file><fields><field><name>id</name><type>String</type></field><field><name>value</name><type>String</type></field></fields></transform>
<transform><name>output</name><type>TextFileOutput</type>
<separator>,</separator><enclosure>"</enclosure><header>Y</header><format>Unix</format>
<file><name>output.csv</name><extention/><append>N</append><split>N</split></file>
<fields/></transform></pipeline>"#,
    )
    .unwrap();

    let import = cli(dir, &["hop", "import", "report.hpl"]);
    assert!(import.status.success(), "{import:?}");
    let run = cli(dir, &["run", "report.hoppin.toml"]);
    assert!(run.status.success(), "{run:?}");
    let actual = std::fs::read_to_string(dir.join("output.csv"))
        .unwrap()
        .replace("\r\n", "\n");
    assert_eq!(actual, "id,value\n1,\"first\nsecond\"\n2,last\n");
}

#[test]
fn text_input_unsupported_filter_blocks_dry_run_without_writing() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    std::fs::write(dir.join("output.csv"), "old-data\n").unwrap();
    std::fs::write(dir.join("input.hpl"), r#"<pipeline><info><name>check</name></info>
      <order><hop><from>source</from><to>output</to><enabled>Y</enabled></hop></order>
      <transform><name>source</name><type>TextFileInput2</type><separator>,</separator><header>Y</header>
        <file><name>unavailable.csv</name><file_required>Y</file_required></file>
        <filters><filter><filter_string>secret-filter</filter_string></filter></filters>
        <fields><field><name>code</name><type>String</type></field></fields></transform>
      <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header>
        <file><name>output.csv</name><extention/></file></transform></pipeline>"#).unwrap();
    let result = cli(dir, &["hop", "import", "--dry-run", "--json", "input.hpl"]);
    assert!(!result.status.success());
    let text = String::from_utf8_lossy(&result.stdout);
    assert!(
        text.contains("not_imported") && text.contains("filters"),
        "{text}"
    );
    assert!(!text.contains("secret-filter"));
    assert_eq!(
        std::fs::read_to_string(dir.join("output.csv")).unwrap(),
        "old-data\n"
    );
    assert!(!dir.join("input.hoppin.toml").exists());
}

#[test]
fn guarded_multifile_input_requires_each_file_to_have_a_data_row() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    std::fs::create_dir(dir.join("arrivals")).unwrap();
    std::fs::write(dir.join("arrivals/a.csv"), "code\n00123\n").unwrap();
    std::fs::write(dir.join("arrivals/b.csv"), "code\n").unwrap();
    std::fs::write(dir.join("output.csv"), "old\n").unwrap();
    std::fs::write(dir.join("input.hpl"), r#"<pipeline><info><name>check</name></info><order>
    <hop><from>source</from><to>output</to><enabled>Y</enabled></hop></order>
    <transform><name>source</name><type>TextFileInput2</type><separator>,</separator><header>Y</header><encoding>UTF-8</encoding>
    <file><name>arrivals</name><filemask>.*\.csv</filemask><file_required>Y</file_required></file>
    <fields><field><name>code</name><type>String</type></field></fields></transform>
    <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header>
    <file><name>output.csv</name><extention/></file></transform></pipeline>"#).unwrap();
    let dry = cli(
        dir,
        &[
            "hop",
            "import",
            "--guard-csv",
            "--dry-run",
            "--json",
            "input.hpl",
        ],
    );
    assert!(dry.status.success(), "{:?}", read_json(&dry));
    assert!(read_json(&dry).to_string().contains("per input CSV file"));
    assert!(!dir.join("input.hoppin.toml").exists());
    let imported = cli(dir, &["hop", "import", "--guard-csv", "input.hpl"]);
    assert!(
        imported.status.success(),
        "{}",
        String::from_utf8_lossy(&imported.stderr)
    );
    assert!(
        std::fs::read_to_string(dir.join("input.hoppin.toml"))
            .unwrap()
            .contains("min-file-rows = 1")
    );
    for contents in ["code\n", ""] {
        std::fs::write(dir.join("arrivals/b.csv"), contents).unwrap();
        let failed = cli(dir, &["run", "input.hoppin.toml"]);
        assert!(
            !failed.status.success(),
            "{}",
            String::from_utf8_lossy(&failed.stdout)
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("output.csv")).unwrap(),
            "old\n"
        );
    }
    std::fs::write(dir.join("arrivals/b.csv"), "code\n00456\n").unwrap();
    let success = cli(dir, &["run", "input.hoppin.toml"]);
    assert!(
        success.status.success(),
        "{}",
        String::from_utf8_lossy(&success.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("output.csv")).unwrap(),
        "code\n00123\n00456\n"
    );
}

#[test]
fn manifest_import_checks_file_set_and_each_exact_count_before_publication() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    std::fs::create_dir(dir.join("arrivals")).unwrap();
    std::fs::write(dir.join("project-config.json"), "{}").unwrap();
    std::fs::write(dir.join("output.csv"), "old\n").unwrap();
    std::fs::write(dir.join("input.hpl"), r#"<pipeline><info><name>check</name></info><order>
    <hop><from>source</from><to>output</to><enabled>Y</enabled></hop></order>
    <transform><name>source</name><type>TextFileInput2</type><separator>,</separator><header>Y</header><encoding>UTF-8</encoding>
    <file><name>arrivals</name><filemask>.*\.csv</filemask><file_required>Y</file_required></file>
    <fields><field><name>code</name><type>String</type></field></fields></transform>
    <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header>
    <file><name>output.csv</name><extention/></file></transform></pipeline>"#).unwrap();
    std::fs::write(
        dir.join("manifest.json"),
        r#"{"inputs":[{"pipeline":"input.hpl","step":"source","files":{"a.csv":1,"b.csv":2}}]}"#,
    )
    .unwrap();
    let dry = cli(
        dir,
        &[
            "hop",
            "import",
            "--csv-manifest",
            "manifest.json",
            "--dry-run",
            "--json",
            ".",
        ],
    );
    assert!(dry.status.success(), "{}", read_json(&dry));
    assert!(
        read_json(&dry)
            .to_string()
            .contains("exact input row counts")
    );
    assert!(!dir.join("input.hoppin.toml").exists());
    let imported = cli(
        dir,
        &[
            "hop",
            "import",
            "--csv-manifest",
            "manifest.json",
            "--json",
            ".",
        ],
    );
    assert!(imported.status.success(), "{}", read_json(&imported));
    assert!(
        std::fs::read_to_string(dir.join("input.hoppin.toml"))
            .unwrap()
            .contains("expected-files")
    );
    let a = dir.join("arrivals/a.csv");
    let b = dir.join("arrivals/b.csv");
    let extra = dir.join("arrivals/c.csv");
    std::fs::write(&a, "code\n00123\n").unwrap();
    for (a_text, b_text, extra_text) in [
        ("code\n00123\n", None, None),
        ("code\n00123\n", Some("code\n"), None),
        ("code\n00123\n", Some(""), None),
        ("code\n00123\n", Some("code\n1\n"), None),
        ("code\n1\n2\n", Some("code\n3\n"), None), // same total, wrong file counts
        ("code\n00123\n", Some("code\n1\n2\n3\n"), None),
        ("code\n00123\n", Some("code\n1\n2\n"), Some("code\n3\n")),
        ("code\n00123\n", Some("code\n1\n2,extra\n"), None),
    ] {
        std::fs::write(&a, a_text).unwrap();
        if let Some(text) = b_text {
            std::fs::write(&b, text).unwrap();
        } else {
            let _ = std::fs::remove_file(&b);
        }
        if let Some(text) = extra_text {
            std::fs::write(&extra, text).unwrap();
        } else {
            let _ = std::fs::remove_file(&extra);
        }
        let failed = cli(dir, &["run", "input.hoppin.toml"]);
        assert!(
            !failed.status.success(),
            "{}",
            String::from_utf8_lossy(&failed.stdout)
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("output.csv")).unwrap(),
            "old\n"
        );
    }
    std::fs::write(&a, "code\n00123\n").unwrap();
    std::fs::write(&b, "code\n00456\n00789\n").unwrap();
    let ok = cli(dir, &["run", "input.hoppin.toml"]);
    assert!(
        ok.status.success(),
        "{}",
        String::from_utf8_lossy(&ok.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("output.csv")).unwrap(),
        "code\n00123\n00456\n00789\n"
    );
    let source = std::fs::read_to_string(dir.join("input.hpl"))
        .unwrap()
        .replace(
            "<name>arrivals</name>",
            "<name>s3://example-bucket/arrivals</name>",
        );
    std::fs::write(dir.join("input.hpl"), source).unwrap();
    let remote = cli(
        dir,
        &[
            "hop",
            "import",
            "--csv-manifest",
            "manifest.json",
            "--dry-run",
            "--json",
            ".",
        ],
    );
    assert!(!remote.status.success(), "{}", read_json(&remote));
    assert!(read_json(&remote).to_string().contains("local inputs only"));
}

#[test]
fn manifest_policy_rejects_invalid_targets_and_counts_without_writing() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    std::fs::write(dir.join("input.hpl"), SAMPLE).unwrap();
    for spec in [
        r#"{"inputs":[]}"#,
        r#"{"inputs":[{"pipeline":"input.hpl","step":"source","files":{"a.csv":1,"a.csv":2}}]}"#,
        r#"{"inputs":[{"pipeline":"missing.hpl","step":"source","files":{"a.csv":1}}]}"#,
        r#"{"inputs":[{"pipeline":"input.hpl","step":"source","files":{}}]}"#,
        r#"{"inputs":[{"pipeline":"input.hpl","step":"source","files":{"a.csv":0}}]}"#,
        r#"{"inputs":[{"pipeline":"input.hpl","step":"source","files":{"../a.csv":1}}]}"#,
        r#"{"inputs":[{"pipeline":"input.hpl","step":"source","files":{"a.csv":1}}]}"#,
    ] {
        std::fs::write(dir.join("manifest.json"), spec).unwrap();
        let failed = cli(
            dir,
            &[
                "hop",
                "import",
                "--csv-manifest",
                "manifest.json",
                "--json",
                ".",
            ],
        );
        assert!(!failed.status.success(), "{}", read_json(&failed));
        assert!(!dir.join("input.hoppin.toml").exists());
    }
}

#[test]
fn manifest_expands_file_names_and_rejects_stale_files_before_output() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    std::fs::create_dir(dir.join("arrivals")).unwrap();
    std::fs::write(dir.join("output.csv"), "old\n").unwrap();
    std::fs::write(dir.join("arrivals/a_202612.csv"), "code\n00123\n").unwrap();
    std::fs::write(dir.join("input.hpl"), r#"<pipeline><info><name>check</name></info><order>
    <hop><from>source</from><to>output</to><enabled>Y</enabled></hop></order>
    <transform><name>source</name><type>TextFileInput2</type><separator>,</separator><header>Y</header><encoding>UTF-8</encoding>
    <file><name>arrivals</name><filemask>.*\.csv</filemask><file_required>Y</file_required></file>
    <fields><field><name>code</name><type>String</type></field></fields></transform>
    <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header>
    <file><name>output.csv</name><extention/></file></transform></pipeline>"#).unwrap();
    std::fs::write(dir.join("manifest.json"), r#"{"inputs":[{"pipeline":"input.hpl","step":"source","files":{"a_${BATCH}.csv":1},"modified_after_unix":"${CUTOFF}"}]}"#).unwrap();
    let imported = cli(
        dir,
        &[
            "hop",
            "import",
            "--csv-manifest",
            "manifest.json",
            "--json",
            ".",
        ],
    );
    assert!(imported.status.success(), "{}", read_json(&imported));
    for args in [
        vec!["--param", "BATCH=202612", "--param", "CUTOFF=4102444800"],
        vec!["--param", "BATCH=202612", "--param", "CUTOFF=bad"],
        vec!["--param", "BATCH=../bad", "--param", "CUTOFF=1"],
        vec!["--param", "BATCH=202611", "--param", "CUTOFF=1"],
        vec!["--param", "BATCH=202612"],
    ] {
        let mut command = vec!["run"];
        command.extend(args);
        command.push("input.hoppin.toml");
        let failed = cli(dir, &command);
        assert!(
            !failed.status.success(),
            "{}",
            String::from_utf8_lossy(&failed.stdout)
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("output.csv")).unwrap(),
            "old\n"
        );
    }
    let ok = cli(
        dir,
        &[
            "run",
            "--param",
            "BATCH=202612",
            "--param",
            "CUTOFF=1",
            "input.hoppin.toml",
        ],
    );
    assert!(
        ok.status.success(),
        "{}",
        String::from_utf8_lossy(&ok.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("output.csv")).unwrap(),
        "code\n00123\n"
    );
}

#[test]
fn exact_file_set_rejects_recursive_duplicate_names_and_empty_files() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    std::fs::create_dir_all(dir.join("inputs/one")).unwrap();
    std::fs::create_dir_all(dir.join("inputs/two")).unwrap();
    std::fs::write(dir.join("inputs/one/a.csv"), "code\n1\n").unwrap();
    std::fs::write(dir.join("inputs/two/a.csv"), "code\n2\n").unwrap();
    std::fs::write(dir.join("out.csv"), "old\n").unwrap();
    let pipeline = r#"name = "manifest"
fail-on-rejected = true
[[steps]]
name = "input"
type = "csv-input"
file = "inputs/**/*.csv"
header = true
expected-files = { "a.csv" = 1 }
[[steps]]
name = "output"
type = "csv-output"
file = "out.csv"
min-rows = 1
"#;
    std::fs::write(dir.join("run.toml"), pipeline).unwrap();
    let duplicate = cli(dir, &["run", "run.toml"]);
    assert!(!duplicate.status.success());
    assert!(String::from_utf8_lossy(&duplicate.stderr).contains("duplicate basenames"));
    assert_eq!(
        std::fs::read_to_string(dir.join("out.csv")).unwrap(),
        "old\n"
    );
    std::fs::remove_file(dir.join("inputs/two/a.csv")).unwrap();
    std::fs::write(dir.join("inputs/one/a.csv"), "").unwrap();
    let empty = cli(dir, &["run", "run.toml"]);
    assert!(!empty.status.success());
    assert_eq!(
        std::fs::read_to_string(dir.join("out.csv")).unwrap(),
        "old\n"
    );
}

#[test]
fn manifest_does_not_silently_skip_an_excluded_project_directory() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    std::fs::create_dir(dir.join(".archive")).unwrap();
    std::fs::write(dir.join("other.hpl"), SAMPLE).unwrap();
    std::fs::write(dir.join(".archive/input.hpl"), r#"<pipeline><info><name>hidden</name></info><transform><name>source</name><type>TextFileInput2</type></transform></pipeline>"#).unwrap();
    std::fs::write(
        dir.join("manifest.json"),
        r#"{"inputs":[{"pipeline":".archive/input.hpl","step":"source","files":{"a.csv":1}}]}"#,
    )
    .unwrap();
    let failed = cli(
        dir,
        &[
            "hop",
            "import",
            "--csv-manifest",
            "manifest.json",
            "--json",
            ".",
        ],
    );
    assert!(!failed.status.success(), "{}", read_json(&failed));
    assert!(read_json(&failed).to_string().contains("not selected"));
    assert!(!dir.join("other.hoppin.toml").exists());
}

#[test]
fn manifest_verified_bytes_block_same_count_changes_and_preserve_output() {
    use sha2::{Digest, Sha256};
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    std::fs::write(dir.join("input.hpl"), r#"<pipeline><info><name>check</name></info><order>
    <hop><from>source</from><to>output</to><enabled>Y</enabled></hop></order>
    <transform><name>source</name><type>TextFileInput2</type><separator>,</separator><header>Y</header><encoding>UTF-8</encoding>
    <file><name>input.csv</name><file_required>Y</file_required></file>
    <fields><field><name>code</name><type>String</type></field></fields></transform>
    <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header>
    <file><name>output.csv</name><extention/></file></transform></pipeline>"#).unwrap();
    // Exceeds the reader's detection sample, so integrity errors also occur
    // after rows have entered the deferred output.
    let contents = format!("code\n{}", "00123456789\n".repeat(10000));
    let hash: String = Sha256::digest(contents.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    std::fs::write(dir.join("input.csv"), &contents).unwrap();
    std::fs::write(dir.join("output.csv"), "old\n").unwrap();
    let policy = serde_json::json!({"inputs":[{"pipeline":"input.hpl","step":"source","files":{"input.csv":{"rows":10000,"sha256":"${DIGEST}","bytes":contents.len()}}}]});
    std::fs::write(dir.join("manifest.json"), policy.to_string()).unwrap();
    let dry = cli(
        dir,
        &[
            "hop",
            "import",
            "--csv-manifest",
            "manifest.json",
            "--dry-run",
            "--json",
            ".",
        ],
    );
    assert!(dry.status.success(), "{}", read_json(&dry));
    assert!(read_json(&dry).to_string().contains("verify SHA-256"));
    let imported = cli(
        dir,
        &[
            "hop",
            "import",
            "--csv-manifest",
            "manifest.json",
            "--json",
            ".",
        ],
    );
    assert!(imported.status.success(), "{}", read_json(&imported));
    let toml = std::fs::read_to_string(dir.join("input.hoppin.toml")).unwrap();
    assert!(
        toml.contains("expected-sha256") && toml.contains("expected-bytes"),
        "{toml}"
    );
    let run = |digest: &str| {
        cli(
            dir,
            &[
                "run",
                "--param",
                &format!("DIGEST={digest}"),
                "input.hoppin.toml",
            ],
        )
    };
    let wrong = run(&"0".repeat(64));
    assert!(
        !wrong.status.success(),
        "{}",
        String::from_utf8_lossy(&wrong.stdout)
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("output.csv")).unwrap(),
        "old\n"
    );
    std::fs::write(
        dir.join("input.csv"),
        contents.replacen("00123456789", "90123456789", 1),
    )
    .unwrap();
    let changed = run(&hash);
    assert!(
        !changed.status.success(),
        "{}",
        String::from_utf8_lossy(&changed.stdout)
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("output.csv")).unwrap(),
        "old\n"
    );
    std::fs::write(dir.join("input.csv"), &contents).unwrap();
    let invalid = run("not-a-digest");
    assert!(!invalid.status.success());
    assert!(!String::from_utf8_lossy(&invalid.stderr).contains("not-a-digest"));
    assert_eq!(
        std::fs::read_to_string(dir.join("output.csv")).unwrap(),
        "old\n"
    );
    let ok = run(&hash.to_uppercase());
    assert!(
        ok.status.success(),
        "{}",
        String::from_utf8_lossy(&ok.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("output.csv")).unwrap(),
        contents
    );
    std::fs::write(dir.join("output.csv"), "old\n").unwrap();
    let bad_size = toml.replace(
        &format!("\"input.csv\" = {}", contents.len()),
        &format!("\"input.csv\" = {}", contents.len() + 1),
    );
    assert_ne!(toml, bad_size);
    std::fs::write(dir.join("input.hoppin.toml"), bad_size).unwrap();
    let mismatch = run(&hash);
    assert!(!mismatch.status.success());
    assert_eq!(
        std::fs::read_to_string(dir.join("output.csv")).unwrap(),
        "old\n"
    );
}

#[test]
fn verified_manifest_rejects_late_second_file_mismatch_and_gzip() {
    use sha2::{Digest, Sha256};
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    std::fs::create_dir(dir.join("arrivals")).unwrap();
    std::fs::write(dir.join("output.csv"), "old\n").unwrap();
    let a = "code\n00001\n";
    let b = format!("code\n{}", "00123456789\n".repeat(10000));
    let hash = |bytes: &[u8]| -> String {
        Sha256::digest(bytes)
            .iter()
            .map(|n| format!("{n:02x}"))
            .collect()
    };
    std::fs::write(dir.join("arrivals/a.csv"), a).unwrap();
    std::fs::write(
        dir.join("arrivals/b.csv"),
        b.replacen("00123456789", "90123456789", 1),
    )
    .unwrap();
    let toml = format!(
        r#"name = "manifest"
fail-on-rejected = true
[[steps]]
name = "input"
type = "csv-input"
file = "arrivals/*.csv"
header = true
expected-files = {{ "a.csv" = 1, "b.csv" = 10000 }}
expected-sha256 = {{ "a.csv" = "{}", "b.csv" = "{}" }}
[[steps]]
name = "output"
type = "csv-output"
file = "output.csv"
min-rows = 1
"#,
        hash(a.as_bytes()),
        hash(b.as_bytes())
    );
    std::fs::write(dir.join("run.toml"), &toml).unwrap();
    let mismatch = cli(dir, &["run", "run.toml"]);
    assert!(!mismatch.status.success());
    assert_eq!(
        std::fs::read_to_string(dir.join("output.csv")).unwrap(),
        "old\n"
    );
    // Content verification rejects compressed input rather than interpreting
    // the expected hash as a hash of decompressed bytes.
    std::fs::remove_file(dir.join("arrivals/b.csv")).unwrap();
    let gzip = [0x1f, 0x8b, 0x08, 0x00];
    std::fs::write(dir.join("arrivals/a.csv"), gzip).unwrap();
    let only_a = format!(
        r#"name = "gzip"
fail-on-rejected = true
[[steps]]
name = "input"
type = "csv-input"
file = "arrivals/a.csv"
header = true
expected-files = {{ "a.csv" = 1 }}
expected-sha256 = {{ "a.csv" = "{}" }}
[[steps]]
name = "output"
type = "csv-output"
file = "output.csv"
min-rows = 1
"#,
        hash(&gzip)
    );
    std::fs::write(dir.join("run.toml"), only_a).unwrap();
    let compressed = cli(dir, &["run", "run.toml"]);
    assert!(!compressed.status.success());
    assert!(String::from_utf8_lossy(&compressed.stderr).contains("does not support gzip"));
    assert_eq!(
        std::fs::read_to_string(dir.join("output.csv")).unwrap(),
        "old\n"
    );
}

#[test]
fn verified_input_rejects_incomplete_or_inconsistent_integrity_configuration() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    std::fs::write(dir.join("input.csv"), "code\n1\n").unwrap();
    std::fs::write(dir.join("output.csv"), "old\n").unwrap();
    let hash = "a".repeat(64);
    for settings in [
        format!(r#"expected-sha256 = {{ "input.csv" = "{hash}" }}"#),
        r#"expected-files = { "input.csv" = 1 }
expected-bytes = { "input.csv" = 7 }"#
            .into(),
        format!(
            "expected-files = {{ \"input.csv\" = 1 }}\nexpected-sha256 = {{ \"other.csv\" = \"{hash}\" }}"
        ),
        format!(
            "expected-files = {{ \"input.csv\" = 1 }}\nexpected-sha256 = {{ \"input.csv\" = \"{hash}\" }}\nexpected-bytes = {{ \"other.csv\" = 7 }}"
        ),
        "expected-files = { \"input.csv\" = 1 }\nexpected-sha256 = { \"input.csv\" = \"broken\" }"
            .into(),
    ] {
        let toml = format!(
            r#"name = "manifest"
fail-on-rejected = true
[[steps]]
name = "input"
type = "csv-input"
file = "input.csv"
header = true
{settings}
[[steps]]
name = "output"
type = "csv-output"
file = "output.csv"
min-rows = 1
"#
        );
        std::fs::write(dir.join("run.toml"), toml).unwrap();
        let result = cli(dir, &["run", "run.toml"]);
        assert!(
            !result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stdout)
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("output.csv")).unwrap(),
            "old\n"
        );
    }
}

#[test]
fn verified_manifest_hashes_original_windows_31j_bytes_before_decoding() {
    use sha2::{Digest, Sha256};
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let bytes: &[u8] = b"\x93\xfa\x96\x7b\n"; // 日本 in Windows-31J
    let hash: String = Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    std::fs::write(dir.join("input.csv"), bytes).unwrap();
    std::fs::write(dir.join("input.hpl"), r#"<pipeline><info><name>check</name></info><order>
    <hop><from>source</from><to>output</to><enabled>Y</enabled></hop></order>
    <transform><name>source</name><type>TextFileInput2</type><separator>,</separator><enclosure>"</enclosure>
    <escapechar>␛</escapechar><header>N</header><nr_headerlines>1</nr_headerlines><encoding>Windows-31J</encoding>
    <file><name>input.csv</name><file_required>Y</file_required></file>
    <fields><field><name>name</name><type>String</type></field></fields></transform>
    <transform><name>output</name><type>TextFileOutput</type><separator>,</separator><header>Y</header><encoding>UTF-8</encoding>
    <file><name>output.csv</name><extention/></file></transform></pipeline>"#).unwrap();
    let policy = serde_json::json!({"inputs":[{"pipeline":"input.hpl","step":"source","files":{"input.csv":{"rows":1,"sha256":hash,"bytes":bytes.len()}}}]});
    std::fs::write(dir.join("manifest.json"), policy.to_string()).unwrap();
    let imported = cli(
        dir,
        &[
            "hop",
            "import",
            "--csv-manifest",
            "manifest.json",
            "--json",
            ".",
        ],
    );
    assert!(imported.status.success(), "{}", read_json(&imported));
    let result = cli(dir, &["run", "input.hoppin.toml"]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("output.csv")).unwrap(),
        "name\n日本\n"
    );
}
