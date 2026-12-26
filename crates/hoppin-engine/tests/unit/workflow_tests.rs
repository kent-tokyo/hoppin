use super::*;

#[test]
fn fallback_child_checks_reject_changed_output_or_copy() {
    let candidate = r#"name = "candidate"
fail-on-rejected = true
[[steps]]
name = "source"
type = "data-grid"
columns = ["code"]
rows = [["1"]]
[[steps]]
name = "output"
type = "csv-output"
file = '${HOPPIN_FALLBACK_OUTPUT}'
min-rows = 1
"#;
    assert!(
        validate_fallback_pipeline(&definition::parse(candidate).unwrap(), "candidate").is_ok()
    );
    for option in [
        "header = false",
        "footer = true",
        "ending-line = 'END'",
        "line-ending = 'none'",
        "enclosure = ''",
        "enclosure = '${CSV_ENCLOSURE}'",
    ] {
        let changed = format!("{candidate}\n{option}\n");
        assert!(
            validate_fallback_pipeline(&definition::parse(&changed).unwrap(), "candidate").is_err(),
            "{option}"
        );
    }

    let csv_candidate = candidate.replace(
        "type = \"data-grid\"\ncolumns = [\"code\"]\nrows = [[\"1\"]]",
        "type = \"csv-input\"\nfile = \"input.csv\"\nmin-file-rows = 1",
    );
    assert!(
        validate_fallback_pipeline(&definition::parse(&csv_candidate).unwrap(), "candidate")
            .is_ok()
    );
    let unguarded = csv_candidate.replace("min-file-rows = 1", "min-file-rows = 0");
    assert!(
        validate_fallback_pipeline(&definition::parse(&unguarded).unwrap(), "candidate").is_err()
    );
    let changed = candidate.replace("${HOPPIN_FALLBACK_OUTPUT}", "s3://bucket/old.csv");
    assert!(
        validate_fallback_pipeline(&definition::parse(&changed).unwrap(), "candidate").is_err()
    );
    let copy = r#"name = "copy"
[[steps]]
name = "source"
type = "data-grid"
columns = ["trigger"]
rows = [["1"]]
[[steps]]
name = "sql"
type = "db-query"
url = "snowflake://"
query = "COPY INTO T FROM '${HOPPIN_FALLBACK_URI}' PURGE = FALSE"
execute = true
copy-expected-rows = "${HOPPIN_FALLBACK_EXPECTED_ROWS}"
"#;
    assert!(validate_fallback_pipeline(&definition::parse(copy).unwrap(), "copy").is_ok());
    let unguarded_purge = copy.replace(" PURGE = FALSE", "");
    assert!(
        validate_fallback_pipeline(&definition::parse(&unguarded_purge).unwrap(), "copy").is_err()
    );
    let purge_true = copy.replace("PURGE = FALSE", "PURGE = TRUE");
    assert!(validate_fallback_pipeline(&definition::parse(&purge_true).unwrap(), "copy").is_err());
    let changed = copy.replace("${HOPPIN_FALLBACK_URI}", "s3://bucket/old.csv");
    assert!(validate_fallback_pipeline(&definition::parse(&changed).unwrap(), "copy").is_err());
    let changed = copy.replace(
        "copy-expected-rows = \"${HOPPIN_FALLBACK_EXPECTED_ROWS}\"\n",
        "",
    );
    assert!(validate_fallback_pipeline(&definition::parse(&changed).unwrap(), "copy").is_err());
}

#[test]
fn live_snowflake_sql_action_reports_success_and_failure() {
    if std::env::var("HOPPIN_TEST_SNOWFLAKE").as_deref() != Ok("1") {
        return;
    }
    let definition = parse(
        r#"
[[actions]]
name = "query"
type = "sql"
url = "snowflake://"
sql = """
EXECUTE IMMEDIATE $$
BEGIN
  RETURN 1;
END;
$$
"""
"#,
    )
    .unwrap();
    let result = run(&definition, &RunOptions::default()).unwrap();
    assert!(result.ok, "{:?}", result.actions);
    let invalid = parse(
        r#"
[[actions]]
name = "query"
type = "sql"
url = "snowflake://"
sql = """
EXECUTE IMMEDIATE $$
DECLARE
  expected_failure EXCEPTION (-20001, 'hoppin test');
BEGIN
  RAISE expected_failure;
EXCEPTION
  WHEN OTHER THEN
RAISE;
END;
$$
"""
"#,
    )
    .unwrap();
    let result = run(&invalid, &RunOptions::default()).unwrap();
    assert!(!result.ok);
    assert!(result.actions[0].message.contains("hoppin test"));
}

#[test]
fn wildcards() {
    assert!(wildcard("売上_*.csv", "売上_202611.csv"));
    assert!(!wildcard("売上_*.csv", "売上_202611.xlsx"));
    assert!(wildcard("a?c", "abc"));
    assert!(wildcard("*", ""));
}

#[test]
fn action_description_round_trips() {
    let src = "[[actions]]\nname='取込'\ntype='success'\nnote=\"一行目\\n二行目\\t注意\"\n";
    let workflow = parse(src).unwrap();
    assert_eq!(
        workflow.actions[0].note.as_deref(),
        Some("一行目\n二行目\t注意")
    );
    let saved = workflow.to_toml();
    assert_eq!(
        parse(&saved).unwrap().actions[0].note,
        workflow.actions[0].note
    );
}

#[test]
fn layout_round_trip() {
    let src = "[[actions]]\nname='取込'\ntype='log'\ntext='x'\n[layout]\n'取込' = [40, 80]\ngone = [1, 2]\n";
    let d = parse(src).unwrap();
    assert!(d.layout.contains(&("取込".to_string(), (40, 80))));
    let text = d.to_toml();
    assert!(text.contains("[layout]\n\"取込\" = [40, 80]"), "{text}");
    assert!(!text.contains("gone"), "{text}");
    assert_eq!(parse(&text).unwrap().layout.len(), 1);
}

#[test]
fn sftp_action_password_must_be_a_reference() {
    let prefix = "format = 1\n[[actions]]\nname = 'send'\ntype = 'sftp-put'\nhost = 'host'\nuser = 'user'\nremote = '/data'\nlocal = 'data'\n";
    let workflow = parse(&format!("{prefix}password = '${{AUTH}}'\n")).unwrap();
    assert_eq!(parse(&workflow.to_toml()).unwrap(), workflow);
    let error = parse(&format!("{prefix}password = 'sensitive-literal'\n")).unwrap_err();
    assert!(error.contains("variable reference"));
    assert!(!error.contains("sensitive-literal"));
}

#[test]
fn parse_and_round_trip() {
    let d = parse(
        r#"
name = "月次"
[parameters]
YM = "202611"
[[actions]]
name = "取込"
type = "pipeline"
file = "load.toml"
params = { YM = "${YM}" }
retries = 2
retry-wait = 5
parallel = true
[[actions]]
name = "通知"
type = "notify"
url = "${HOOK}"
text = "done"
[[actions]]
name = "完了"
type = "log"
text = "done ${YM}"
[[actions]]
name = "失敗"
type = "fail"
[[hops]]
from = "取込"
to = "完了"
[[hops]]
from = "取込"
to = "失敗"
when = "failure"
"#,
    )
    .unwrap();
    assert_eq!(parse(&d.to_toml()).unwrap(), d);
    for (src, msg) in [
        (
            "[[actions]]\nname='a'\ntype='pipline'\nfile='x'",
            "did you mean `pipeline`",
        ),
        (
            "[[actions]]\nname='a'\ntype='log'\ntext='x'\n[[hops]]\nfrom='a'\nto='b'",
            "does not exist",
        ),
        (
            "[[actions]]\nname='a'\ntype='log'\ntext='x'\n[[hops]]\nfrom='a'\nto='a'",
            "nowhere to start",
        ),
        (
            "[[actions]]\nname='a'\ntype='log'\ntxt='x'",
            "did you mean `text`",
        ),
    ] {
        let e = parse(src).unwrap_err();
        assert!(e.contains(msg), "{src}: {e}");
    }
}

#[test]
fn shell_settings_round_trip() {
    let src = "[[actions]]\nname = \"a\"\ntype = \"shell\"\nprogram = \"a.bat\"\n";
    for (extra, written) in [
        (
            "timeout = 1800\nencoding = \"sjis\"",
            "timeout = 1800\nencoding = \"cp932\"",
        ),
        ("timeout = \"${LIMIT}\"", "timeout = \"${LIMIT}\""),
    ] {
        let d = parse(&format!("{src}{extra}")).unwrap();
        assert!(d.to_toml().contains(written), "{}", d.to_toml());
        assert_eq!(parse(&d.to_toml()).unwrap(), d);
    }
    for bad in ["0", "-1", "\"30m\""] {
        let e = parse(&format!("{src}timeout = {bad}")).unwrap_err();
        assert!(e.contains("whole number of seconds"), "{e}");
    }
}

#[test]
fn check_site_round_trips() {
    let one = "[[actions]]\nname = \"a\"\ntype = \"check-site\"\nurl = \"https://example.com/\"\n";
    let many = "[[actions]]\nname = \"a\"\ntype = \"check-site\"\nurls = [\"https://example.com/\", \"https://example.org/\"]\nstatus = \"200, 401\"\ncert-days = 30\ntimeout = 5\nresult-variable = \"PROBLEM\"\n";
    for source in [one, many] {
        let d = parse(source).unwrap();
        assert_eq!(parse(&d.to_toml()).unwrap(), d);
    }
    for (wrong, says) in [
        ("status = 42", "`status` takes HTTP statuses"),
        ("cert-days = -1", "`cert-days` is a whole number"),
        ("timeout = 0", "`timeout` is a number of seconds"),
        ("urls = \"x\"", "`urls` is a list"),
    ] {
        let e = parse(&format!("{one}{wrong}\n")).unwrap_err();
        assert!(e.contains(says), "{e}");
    }
}

#[test]
fn description_and_tags_round_trip() {
    let src = "name = \"月次\"\ndescription = \"月初に実行\"\ntags = [\"月次\", \" 経理 \", \"月次\"]\n\n[[actions]]\nname = \"x\"\ntype = \"success\"\n";
    let def = parse(src).unwrap();
    assert_eq!(def.description.as_deref(), Some("月初に実行"));
    assert_eq!(def.tags, ["月次", "経理"]);
    assert_eq!(parse(&def.to_toml()).unwrap(), def);
}
