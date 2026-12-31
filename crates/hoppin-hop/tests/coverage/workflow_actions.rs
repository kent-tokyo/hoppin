//! What each Hop workflow action becomes, and why some are refused.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use hoppin_hop::import_wf::{ImportedWorkflow, convert};
use hoppin_hop::model::HopFile;
use hoppin_hop::project::Project;

/// A Hop project folder with database and SFTP connections.
fn project(tag: &str) -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("hoppin-wf-{}-{tag}-{n}", std::process::id()));
    let rdbms = dir.join("metadata/rdbms");
    let sftp = dir.join("metadata/sftp-connection");
    std::fs::create_dir_all(&rdbms).unwrap();
    std::fs::create_dir_all(&sftp).unwrap();
    std::fs::write(dir.join("project-config.json"), "{}").unwrap();
    let db = |name: &str, kind: &str, extra: &str| {
        std::fs::write(
            rdbms.join(format!("{name}.json")),
            format!(
                r#"{{"name":"{name}","rdbms":{{"{kind}":{{"pluginId":"{kind}","hostname":"h","port":"1","databaseName":"d","username":"u"{extra}}}}}}}"#
            ),
        )
        .unwrap();
    };
    db("pg", "POSTGRESQL", "");
    db("pw", "MYSQL", r#","password":"secret""#);
    db("env", "MARIADB", r#","password":"${PW}""#);
    db("ms", "MSSQL", "");
    db("ora", "ORACLE", "");
    db("lite", "SQLITE", "");
    db("crate", "CRATEDB", r#","manualUrl":"jdbc:x""#);
    db("bq", "GOOGLEBIGQUERY", "");
    db("sf", "SNOWFLAKE", "");
    let conn = |name: &str, body: &str| {
        std::fs::write(sftp.join(format!("{name}.json")), body).unwrap();
    };
    conn(
        "ok",
        r#"{"serverName":"host","serverPort":"2222","username":"u","password":"${SFTP_PW}","connectionTimeout":"10","userDirIsRoot":false,"fileNameEncoding":"UTF-8"}"#,
    );
    conn("root", r#"{"userDirIsRoot":true}"#);
    conn("enc", r#"{"fileNameEncoding":"Shift_JIS"}"#);
    conn("bad", "not json");
    conn("key", r#"{"useKeyFile":true}"#);
    conn("kex", r#"{"keyExchangeAlgorithm":"x"}"#);
    conn("proxy", r#"{"proxyType":"HTTP"}"#);
    conn("zip", r#"{"compression":"zlib"}"#);
    conn(
        "hosts",
        r#"{"serverName":"host","username":"u","password":"plain","knownHostsFile":"/x"}"#,
    );
    conn("nohost", r#"{"username":"u"}"#);
    conn("nouser", r#"{"serverName":"h"}"#);
    dir
}

/// A workflow with one action between the start and nothing.
fn import(tag: &str, type_id: &str, body: &str) -> Result<ImportedWorkflow, String> {
    let dir = project(tag);
    let xml = format!(
        "<workflow><name>w</name><actions>\
         <action><name>Start</name><type>SPECIAL</type></action>\
         <action><name>act</name><type>{type_id}</type>{body}</action>\
         </actions><hops><hop><from>Start</from><to>act</to>\
         <unconditional>Y</unconditional></hop></hops></workflow>"
    );
    let file = HopFile::parse(xml.as_bytes()).unwrap();
    let out = convert(&file, &Project::find(&dir), &dir, &[]);
    let _ = std::fs::remove_dir_all(&dir);
    out
}

fn tag(k: &str, v: &str) -> String {
    format!("<{k}>{v}</{k}>")
}

fn tags(pairs: &[(&str, &str)]) -> String {
    pairs.iter().map(|(k, v)| tag(k, v)).collect()
}

/// `fields` with one `<field>` per item.
fn fields(items: &[&[(&str, &str)]]) -> String {
    let inner: String = items.iter().map(|f| tag("field", &tags(f))).collect();
    tag("fields", &inner)
}

/// The action imports; the definition contains every `want` and the notes
/// every `note`; the written TOML reads back.
#[track_caller]
fn ok(type_id: &str, body: &str, want: &[&str], note: &[&str]) {
    let got = import("ok", type_id, body).unwrap_or_else(|e| panic!("{type_id}: {e}"));
    let def = format!("{:?}", got.definition);
    let notes = got.notes.join("\n");
    for w in want {
        assert!(def.contains(w), "{type_id}: {w:?} not in {def}");
    }
    for n in note {
        assert!(notes.contains(n), "{type_id}: note {n:?} not in {notes}");
    }
    let toml = got.definition.to_toml();
    hoppin_engine::workflow::parse(&toml).unwrap_or_else(|e| panic!("{type_id}: {e}\n{toml}"));
}

#[track_caller]
fn refused(type_id: &str, body: &str, why: &str) {
    match import("no", type_id, body) {
        Err(e) => assert!(e.contains(why), "{type_id}: {why:?} not in {e}"),
        Ok(w) => panic!("{type_id}: imported {:?}", w.definition.actions),
    }
}

#[test]
fn child_workflows_and_pipelines() {
    let file = tag("filename", "${Internal.Entry.Current.Folder}/c.hpl");
    ok(
        "PIPELINE",
        &format!(
            "{file}{}",
            tags(&[
                ("wait_until_finished", "Y"),
                ("wait_timeout", "30"),
                ("run_configuration", "spark")
            ])
        ),
        &["c.hoppin.toml", "Timeout(\"30\")"],
        &["run configuration `spark`", "cooperative"],
    );
    ok("PIPELINE", &file, &["Detached"], &["without waiting"]);
    ok(
        "WORKFLOW",
        &format!(
            "{}<parameters><pass_all_parameters>N</pass_all_parameters>\
             <parameter><name>a</name><value>1</value></parameter>\
             <parameter><value>no name</value></parameter></parameters>",
            tag("filename", "c.hwf")
        ),
        &["Workflow", "(\"a\", \"1\")"],
        &["only the listed parameters"],
    );
    ok(
        "PIPELINE",
        &format!(
            "{file}{}<parameters><parameter><name>p</name><stream_name>col</stream_name></parameter></parameters>",
            tag("exec_per_row", "Y")
        ),
        &["PipelineEachRow", "(\"p\", \"col\")"],
        &[],
    );
    ok(
        "PIPELINE",
        &tag("filename", "${NOPE}.hpl"),
        &[],
        &["without a default"],
    );
    ok(
        "WORKFLOW",
        &format!("{}{}", tag("filename", "c.hwf"), tag("exec_per_row", "Y")),
        &["PipelineEachRow"],
        &[],
    );
    refused(
        "PIPELINE",
        &format!(
            "{file}<parameters><parameter><name>p</name><stream_name>c</stream_name></parameter></parameters>"
        ),
        "result field",
    );
    refused("PIPELINE", "", "<filename> is empty");
}

#[test]
fn sql_and_databases() {
    let sql = |conn: &str, extra: &str| {
        format!(
            "<connection>{conn}</connection>{}{extra}",
            tag("sql", "select 1")
        )
    };
    ok(
        "SQL",
        &sql("pg", ""),
        &["${PG_URL}", "postgres://u@h:1/d"],
        &[],
    );
    ok(
        "SQL",
        &sql("pw", ""),
        &["${PW_URL}"],
        &["password is not written"],
    );
    ok("SQL", &sql("env", ""), &["mariadb://u:${PW}@h:1/d"], &[]);
    ok("SQL", &sql("ms", ""), &["sqlserver://"], &["self-signed"]);
    ok("SQL", &sql("ora", ""), &["oracle://"], &["service name"]);
    ok("SQL", &sql("lite", ""), &["sqlite://d"], &[]);
    ok(
        "SQL",
        &sql("crate", ""),
        &["postgres://"],
        &["CrateDB", "manual JDBC URL"],
    );
    ok("SQL", &sql("sf", ""), &["snowflake://"], &[]);
    ok(
        "SQL",
        &sql("missing", ""),
        &["${MISSING_URL}"],
        &["was not found"],
    );
    refused("SQL", &sql("bq", ""), "GOOGLEBIGQUERY");
    ok(
        "SQL",
        "<connection>pg</connection><sqlfromfile>Y</sqlfromfile><sqlfilename>q.sql</sqlfilename><useVariableSubstitution>F</useVariableSubstitution>",
        &["q.sql"],
        &[],
    );
    refused("SQL", &tag("sql", "x"), "no database connection");
}

#[test]
fn table_row_counts_and_connection_checks() {
    let body = |extra: &str| format!("<connection>pg</connection>{extra}");
    for (hop, ours) in [
        ("rows_count_equal", "Equal"),
        ("rows_count_different", "NotEqual"),
        ("rows_count_smaller", "Less"),
        ("rows_count_smaller_equal", "LessOrEqual"),
        ("rows_count_greater", "Greater"),
        ("rows_count_greater_equal", "GreaterOrEqual"),
    ] {
        ok(
            "EVAL_TABLE_CONTENT",
            &body(&tags(&[
                ("tablename", "t"),
                ("schemaname", "s"),
                ("success_condition", hop),
                ("limit", "5"),
            ])),
            &["s.t", ours],
            &[],
        );
    }
    ok(
        "EVAL_TABLE_CONTENT",
        &body(&tags(&[
            ("is_custom_sql", "Y"),
            ("custom_sql", "select 1"),
            ("add_rows_result", "Y"),
        ])),
        &["select 1"],
        &["only the count"],
    );
    ok(
        "EVAL_TABLE_CONTENT",
        &body(&tag("tablename", "t")),
        &["Greater"],
        &[],
    );
    refused(
        "EVAL_TABLE_CONTENT",
        &body(&tags(&[("tablename", "t"), ("success_condition", "x")])),
        "not supported",
    );
    refused(
        "EVAL_TABLE_CONTENT",
        &body(&tags(&[("tablename", "t"), ("limit", "${N}")])),
        "not a whole number",
    );
    refused(
        "EVAL_TABLE_CONTENT",
        &tag("tablename", "t"),
        "no database connection",
    );
    ok(
        "CHECK_DB_CONNECTIONS",
        "<connections><connection><name>pg</name></connection><connection><name>pw</name></connection></connections>",
        &["CheckDb"],
        &[],
    );
    refused("CHECK_DB_CONNECTIONS", "", "no connection");
}

#[test]
fn files_and_folders() {
    ok("FILE_EXISTS", &tag("filename", "a"), &["FileExists"], &[]);
    ok(
        "DELETE_FILE",
        &tags(&[("filename", "a"), ("fail_if_file_not_exists", "Y")]),
        &["DeleteFiles"],
        &["not an error"],
    );
    let two = fields(&[&[("name", "d"), ("filemask", r".*\.csv")], &[("name", "e")]]);
    ok(
        "DELETE_FILES",
        &format!("{two}{}", tag("include_subfolders", "Y")),
        &["d/*.csv", "act (2)"],
        &["one action per source"],
    );
    refused("DELETE_FILES", "", "no file or folder");
    refused(
        "DELETE_FILES",
        &tag("arg_from_previous", "Y"),
        "previous result",
    );
    refused(
        "DELETE_FILES",
        &fields(&[&[("name", "d"), ("filemask", "(a|b)")]]),
        "regular expression",
    );
    ok(
        "CREATE_FOLDER",
        &tags(&[("foldername", "f"), ("fail_of_folder_exists", "Y")]),
        &["CreateFolder"],
        &["existing folder"],
    );
    ok(
        "DELETE_FOLDERS",
        &format!(
            "{}{}",
            fields(&[&[("name", "a")], &[("name", "b")]]),
            tag("success_condition", "success_when_at_least")
        ),
        &["DeleteFolder"],
        &["every folder"],
    );
    refused("DELETE_FOLDERS", "", "no folder to delete");
    refused(
        "DELETE_FOLDERS",
        &tag("arg_from_previous", "Y"),
        "previous result",
    );
    ok(
        "FILES_EXIST",
        &format!("{}{}", fields(&[&[("name", "a")]]), tag("filename", "b")),
        &["FileExists"],
        &[],
    );
    refused("FILES_EXIST", "", "no file to check");
    ok(
        "FILE_COMPARE",
        &tags(&[("filename1", "a"), ("filename2", "b")]),
        &["CompareFiles"],
        &[],
    );
    ok(
        "CREATE_FILE",
        &tags(&[("filename", "a"), ("fail_if_file_exists", "Y")]),
        &["fail_if_exists: true"],
        &[],
    );
    ok(
        "WRITE_TO_FILE",
        &tags(&[
            ("filename", "a"),
            ("content", "x"),
            ("appendFile", "Y"),
            ("encoding", "MS932"),
        ]),
        &["WriteFile", "append: true"],
        &["written as UTF-8"],
    );
}

#[test]
fn copy_and_move() {
    let one = fields(&[&[
        ("source_filefolder", "a"),
        ("destination_filefolder", "b"),
        ("wildcard", ".*"),
    ]]);
    ok("COPY_FILES", &one, &["CopyFiles", "Skip"], &[]);
    ok(
        "COPY_FILES",
        &format!(
            "{one}{}",
            tags(&[("overwrite_files", "Y"), ("remove_source_files", "Y")])
        ),
        &["MoveFiles", "Overwrite"],
        &[],
    );
    for (mode, ours, note) in [
        ("overwrite_file", "Overwrite", ""),
        ("unique_name", "Rename", ""),
        ("fail", "Fail", ""),
        ("do_nothing", "Skip", ""),
        ("delete_file", "Skip", "deletes the source file"),
        ("move_file", "Skip", "moves the source file to"),
        ("odd", "Skip", "does `odd`"),
    ] {
        let notes: &[&str] = if note.is_empty() { &[] } else { &[note] };
        ok(
            "MOVE_FILES",
            &format!("{one}{}", tag("if_file_exists", mode)),
            &["MoveFiles", ours],
            notes,
        );
    }
    refused("COPY_FILES", "", "no source folder");
    refused(
        "MOVE_FILES",
        &format!("{one}{}", tag("arg_from_previous", "Y")),
        "previous result",
    );
    refused(
        "COPY_FILES",
        &format!(
            "{one}{}",
            tags(&[("include_subfolders", "Y"), ("destination_is_a_file", "Y")])
        ),
        "not supported",
    );
}

#[test]
fn file_metrics_and_empty_folder() {
    let src = |name: &str, wildcard: &str| {
        fields(&[&[
            ("source_filefolder", name),
            ("wildcard", wildcard),
            ("include_subFolders", "Y"),
        ]])
    };
    for (cond, ours) in [
        ("equal", "Equal"),
        ("different", "NotEqual"),
        ("smaller", "Less"),
        ("smallequal", "LessOrEqual"),
        ("greater", "Greater"),
        ("greaterequal", "GreaterOrEqual"),
    ] {
        ok(
            "EVAL_FILES_METRICS",
            &format!(
                "{}{}",
                src("d", ".*"),
                tags(&[("comparevalue", "1"), ("successnumbercondition", cond)])
            ),
            &[ours],
            &["regex matching"],
        );
    }
    for (scale, n) in [
        ("bytes", "1"),
        ("kbytes", "1024"),
        ("mbytes", "1048576"),
        ("gbytes", "1073741824"),
    ] {
        ok(
            "EVAL_FILES_METRICS",
            &format!(
                "{}{}",
                src("d", ""),
                tags(&[("comparevalue", "1"), ("scale", scale)])
            ),
            &[&format!("scale: {n}")],
            &[],
        );
    }
    ok(
        "EVAL_FILES_METRICS",
        &format!(
            "{}{}",
            src("d", "${P}"),
            tags(&[("comparevalue", "1"), ("evaluation_type", "count")])
        ),
        &["size: false"],
        &[],
    );
    let v = tag("comparevalue", "1");
    refused(
        "EVAL_FILES_METRICS",
        &tag("source_files", "previous"),
        "not supported",
    );
    refused("EVAL_FILES_METRICS", "", "exactly one");
    refused(
        "EVAL_FILES_METRICS",
        &format!("{}{v}", src("s3://x", "")),
        "local files",
    );
    refused(
        "EVAL_FILES_METRICS",
        &format!("{}{v}", src("d", "(")),
        "unsupported file wildcard",
    );
    refused(
        "EVAL_FILES_METRICS",
        &format!("{}{v}{}", src("d", ""), tag("evaluation_type", "x")),
        "file metric `x`",
    );
    refused(
        "EVAL_FILES_METRICS",
        &format!("{}{v}{}", src("d", ""), tag("scale", "x")),
        "scale `x`",
    );
    refused(
        "EVAL_FILES_METRICS",
        &format!("{}{v}{}", src("d", ""), tag("successnumbercondition", "x")),
        "condition `x`",
    );
    ok(
        "FOLDER_IS_EMPTY",
        &tags(&[
            ("foldername", "d"),
            ("specify_wildcard", "Y"),
            ("wildcard", ".*"),
            ("include_subfolders", "Y"),
        ]),
        &["FolderEmpty", "subfolders: true"],
        &["regex matching"],
    );
    ok(
        "FOLDER_IS_EMPTY",
        &tag("foldername", "d"),
        &["regex: None"],
        &["local folders only"],
    );
    refused(
        "FOLDER_IS_EMPTY",
        &tag("foldername", "s3://d"),
        "local folders",
    );
    refused(
        "FOLDER_IS_EMPTY",
        &tags(&[
            ("foldername", "d"),
            ("specify_wildcard", "Y"),
            ("wildcard", "("),
        ]),
        "unsupported folder wildcard",
    );
}

#[test]
fn logs_waits_and_simple_actions() {
    ok(
        "WRITE_TO_LOG",
        &tags(&[("logsubject", "s"), ("logmessage", "m")]),
        &["s: m"],
        &[],
    );
    ok("WRITE_TO_LOG", &tag("logmessage", "m"), &["Log"], &[]);
    ok("DUMMY", "", &["Log"], &[]);
    ok("SUCCESS", "", &["Success"], &[]);
    ok("JOIN", "", &["Join"], &[]);
    ok("EndRepeat", "", &["EndRepeat"], &[]);
    ok("ABORT", &tag("message", "stop"), &["stop"], &[]);
    for (scale, s) in [("0", 2), ("1", 120), ("2", 7200)] {
        ok(
            "DELAY",
            &tags(&[("maximumTimeout", "2"), ("scaletime", scale)]),
            &[&format!("seconds: {s}")],
            &[],
        );
    }
    refused("DELAY", &tag("maximumTimeout", "x"), "not a number");
    refused("MAIL", "", "no mail server");
    let mail = tags(&[
        ("server", "smtp.example.com"),
        ("replyto", "a@example.com"),
        ("destination", "b@example.com"),
        ("use_auth", "Y"),
        ("auth_user", "u"),
        ("auth_password", "Encrypted 2be98"),
        ("use_secure_auth", "Y"),
        ("secureconnectiontype", "TLS"),
    ]);
    ok(
        "MAIL",
        &mail,
        &["starttls", "${MAIL_PASSWORD}", "port: \"25\""],
        &["password is not copied", "run report"],
    );
    refused(
        "MAIL",
        &format!("{mail}{}", tag("include_files", "Y")),
        "attaches",
    );
    // Only files of the type "error" are chosen, and Hop makes none.
    ok(
        "MAIL",
        &format!(
            "{mail}{}<filetypes><filetype>ERROR</filetype></filetypes>",
            tag("include_files", "Y")
        ),
        &["starttls"],
        &["run report"],
    );
    refused("NOSUCHTHING", "", "cannot import yet");
}

#[test]
fn repeats_and_tests() {
    ok(
        "Repeat",
        &format!(
            "{}<parameters><parameter><name>p</name><value>v</value></parameter><parameter/></parameters>",
            tags(&[
                ("filename", "c.hpl"),
                ("run_configuration", "x"),
                ("keep_values", "Y"),
                ("logfile_enabled", "Y"),
                ("pass_all_parameters", "N"),
                ("delay", "3"),
                ("variable_name", "V"),
                ("variable_value", "1")
            ])
        ),
        &["Repeat", "wait: 3"],
        &[
            "not carried over",
            "not kept",
            "log file",
            "only the listed",
        ],
    );
    ok("Repeat", &tag("filename", "c.hwf"), &["wait: 0"], &[]);
    refused(
        "Repeat",
        &tags(&[("filename", "c.hpl"), ("delay", "x")]),
        "whole number of seconds",
    );
    ok(
        "RunPipelineTests",
        "<test_names><test_name><name>t1</name></test_name></test_names><parallel>Y</parallel>",
        &["RunTests", "t1"],
        &["one after another"],
    );
    refused("RunPipelineTests", "", "no test");
}

#[test]
fn http_downloads() {
    let base = tags(&[("url", "https://x/y"), ("targetfilename", "out")]);
    ok(
        "HTTP",
        &format!(
            "{base}{}<headers><header><header_name>A</header_name><header_value>b</header_value></header><header/></headers>",
            tags(&[
                ("date_time_added", "Y"),
                ("username", "u"),
                ("file_appended", "Y"),
                ("ignore_ssl", "Y"),
                ("proxy_host", "p"),
                ("proxy_port", "8"),
                ("proxy_username", "u"),
                ("proxy_password", "${PW}")
            ])
        ),
        &["Download", "http://u:${PW}@p:8", "insecure: true"],
        &["date and time", "login is not carried over"],
    );
    ok(
        "HTTP",
        &format!(
            "{base}{}",
            tags(&[("proxy_host", "p"), ("proxy_username", "u")])
        ),
        &["http://p"],
        &["proxy login"],
    );
    for (k, why) in [
        ("run_every_row", "once per result row"),
        ("uploadfilename", "uploads"),
        ("connection_name", "REST connection"),
    ] {
        refused("HTTP", &format!("{base}{}", tag(k, "Y")), why);
    }
}

#[test]
fn variables_and_shell() {
    ok(
        "SET_VARIABLES",
        &format!(
            "{}{}",
            fields(&[&[
                ("variable_name", "A"),
                ("variable_value", "1"),
                ("variable_type", "ROOT_WORKFLOW")
            ]]),
            tag("replacevars", "N")
        ),
        &["SetVariables"],
        &["replaces", "not for the workflows"],
    );
    refused("SET_VARIABLES", "", "no variable to set");
    refused(
        "SET_VARIABLES",
        &tag("filename", "p.properties"),
        "properties file",
    );
    ok(
        "SHELL",
        &tags(&[
            ("insertScript", "Y"),
            ("script", "echo 1"),
            ("set_logfile", "Y"),
            ("work_directory", "w"),
        ]),
        &["echo 1", "\"w\""],
        &["inline script", "log file"],
    );
    ok(
        "SHELL",
        "<filename>run.sh</filename><arguments><argument>a</argument></arguments>",
        &["run.sh", "\"a\""],
        &[],
    );
    refused(
        "SHELL",
        &tag("arg_from_previous", "Y"),
        "once per result row",
    );
}

#[test]
fn simple_evaluations() {
    let eval = |extra: &[(&str, &str)]| {
        let mut v = vec![("variablename", "V")];
        v.extend_from_slice(extra);
        tags(&v)
    };
    ok(
        "SIMPLE_EVAL",
        &eval(&[("successwhenvarset", "Y")]),
        &["${V:-}", "NotEmpty"],
        &[],
    );
    ok(
        "SIMPLE_EVAL",
        &tags(&[("variablename", "${V}"), ("comparevalue", "1")]),
        &["Equal"],
        &[],
    );
    for (cond, ours) in [
        ("equal", "Equal"),
        ("different", "NotEqual"),
        ("contains", "Contains"),
        ("notcontains", "NotContains"),
        ("startswith", "StartsWith"),
        ("endswith", "EndsWith"),
        ("inlist", "In"),
        ("notinlist", "NotIn"),
    ] {
        ok(
            "SIMPLE_EVAL",
            &eval(&[("successcondition", cond), ("comparevalue", "x")]),
            &[ours],
            &[],
        );
    }
    for (cond, ours) in [
        ("equal", "Equal"),
        ("different", "NotEqual"),
        ("smaller", "Less"),
        ("smallequal", "LessOrEqual"),
        ("greater", "Greater"),
        ("greaterequal", "GreaterOrEqual"),
        ("inlist", "In"),
        ("notinlist", "NotIn"),
    ] {
        ok(
            "SIMPLE_EVAL",
            &eval(&[
                ("fieldtype", "number"),
                ("successnumbercondition", cond),
                ("comparevalue", "1"),
            ]),
            &[ours],
            &[],
        );
    }
    ok(
        "SIMPLE_EVAL",
        &eval(&[
            ("fieldtype", "number"),
            ("successnumbercondition", "between"),
            ("minvalue", "1"),
            ("maxvalue", "9"),
        ]),
        &["GreaterOrEqual", "LessOrEqual", "act (2)"],
        &[],
    );
    ok(
        "SIMPLE_EVAL",
        &eval(&[
            ("fieldtype", "boolean"),
            ("successbooleancondition", "true"),
        ]),
        &["In"],
        &[],
    );
    ok(
        "SIMPLE_EVAL",
        &eval(&[("fieldtype", "boolean")]),
        &["NotIn"],
        &[],
    );
    refused(
        "SIMPLE_EVAL",
        &eval(&[("successcondition", "regexp")]),
        "not supported",
    );
    refused(
        "SIMPLE_EVAL",
        &eval(&[("fieldtype", "number"), ("successnumbercondition", "x")]),
        "not supported",
    );
    refused("SIMPLE_EVAL", &tag("valuetype", "field"), "previous result");
}

#[test]
fn sftp_actions() {
    let own = [
        ("servername", "host"),
        ("serverport", "23"),
        ("username", "u"),
        ("password", "Encrypted"),
        ("sftpdirectory", "/r"),
        ("targetdirectory", "t"),
        ("localdirectory", "l"),
    ];
    let get = tags(&own);
    ok(
        "SFTP",
        &get,
        &["SftpGet", "password: None"],
        &["regular files"],
    );
    ok(
        "SFTPPUT",
        &format!(
            "{get}{}",
            tags(&[
                ("aftersftpput", "nothing"),
                ("isaddresult", "Y"),
                ("successWhenNoFile", "Y")
            ])
        ),
        &["SftpPut", "fail_if_empty: false"],
        &["not added to the workflow result"],
    );
    ok(
        "SFTP",
        &get.replace("Encrypted", "plain"),
        &["password: None"],
        &["not copied"],
    );
    ok("SFTP", &get.replace("Encrypted", "${PW}"), &["${PW}"], &[]);
    let dirs = tags(&[("sftpdirectory", "/r"), ("targetdirectory", "t")]);
    let named = |n: &str| format!("<connection>{n}</connection>{dirs}");
    ok("SFTP", &named("ok"), &["2222"], &["timeouts"]);
    ok(
        "SFTP",
        &named("hosts"),
        &["\"22\""],
        &["HOPPIN_SFTP_KNOWN_HOSTS", "not copied"],
    );
    for (conn, why) in [
        ("..", "invalid SFTP connection"),
        ("none", "was not found"),
        ("bad", "not valid JSON"),
        ("root", "userDirIsRoot"),
        ("enc", "encodings"),
        ("key", "key files"),
        ("proxy", "proxy"),
        ("zip", "compression"),
        ("nohost", "server is missing"),
        ("nouser", "user is missing"),
    ] {
        refused("SFTP", &named(conn), why);
    }
    for k in [
        "copyprevious",
        "copypreviousfiles",
        "remove",
        "usekeyfilename",
    ] {
        refused("SFTP", &format!("{get}{}", tag(k, "Y")), "not supported");
    }
    refused(
        "SFTPPUT",
        &format!("{get}{}", tag("aftersftpput", "delete")),
        "after SFTP",
    );
}

#[test]
fn tables_and_columns_exist() {
    let body = |extra: &str| format!("<connection>pg</connection>{extra}");
    let table = tags(&[("tablename", "t"), ("schemaname", "s")]);
    ok(
        "TABLE_EXISTS",
        &body(&table),
        &["SELECT * FROM s.t WHERE 1 = 0"],
        &[],
    );
    let columns = fields(&[&[("name", "a")], &[("name", "b")]]);
    ok(
        "COLUMNS_EXIST",
        &body(&format!("{}{columns}", tag("tablename", "t"))),
        &["SELECT a, b FROM t WHERE 1 = 0"],
        &[],
    );
    refused(
        "COLUMNS_EXIST",
        &body(&tag("tablename", "t")),
        "no column to look for",
    );
    refused("TABLE_EXISTS", &body(&tag("tablename", "a b")), "quoting");
    refused("TABLE_EXISTS", &table, "no database connection");
}
