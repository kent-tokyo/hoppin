//! `clickhouse-*`, `elasticsearch-*` and `trino-input` against real servers.
//!
//! Each test runs only when its address is set: `HOPPIN_TEST_CLICKHOUSE_URL`
//! (`http://user:password@host:8123`), `HOPPIN_TEST_ELASTICSEARCH_URL`,
//! `HOPPIN_TEST_OPENSEARCH_URL` (`http://host:9200`, without login) and
//! `HOPPIN_TEST_TRINO_URL` (`http://host:8080`, with the `memory` and `tpch`
//! catalogs of the official image).

use std::path::{Path, PathBuf};
use std::process::Command;

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hoppin-query-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Runs a pipeline and returns whether it succeeded, and its messages.
fn run(dir: &Path, input: &str, output: &str) -> (bool, String) {
    let definition =
        format!("[[steps]]\nname = \"i\"\n{input}\n[[steps]]\nname = \"o\"\n{output}\n");
    std::fs::write(dir.join("p.toml"), definition).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .current_dir(dir)
        .args(["run", "p.toml"])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stderr).into_owned();
    (out.status.success(), text)
}

fn ok(dir: &Path, input: &str, output: &str) {
    let (success, text) = run(dir, input, output);
    assert!(success, "{text}");
}

const CSV: &str = "type = \"csv-output\"\nfile = \"o.csv\"";

/// What `input` writes to a CSV file.
fn rows(dir: &Path, input: &str) -> String {
    ok(dir, input, CSV);
    std::fs::read_to_string(dir.join("o.csv")).unwrap()
}

/// What `input` says when it cannot be read to the end.
fn refused(dir: &Path, input: &str) -> String {
    let (success, text) = run(dir, input, CSV);
    assert!(!success, "the run should have failed");
    text
}

/// Sends a request to set up a server, and returns its answer.
fn http(method: &str, url: &str, body: &str) -> String {
    let (scheme, rest) = url.split_once("://").unwrap();
    let (login, address) = rest.split_once('@').unwrap_or(("", rest));
    let url = format!("{scheme}://{address}");
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .build()
        .into();
    let (user, password) = login.split_once(':').unwrap_or((login, ""));
    let request = ureq::http::Request::builder()
        .method(method)
        .uri(&url)
        .header("Content-Type", "application/json")
        .header(
            "X-ClickHouse-User",
            if user.is_empty() { "default" } else { user },
        )
        .header("X-ClickHouse-Key", password)
        .body(body.to_string())
        .unwrap();
    let mut response = agent.run(request).unwrap();
    let text = response.body_mut().read_to_string().unwrap();
    assert!(response.status().is_success(), "{url}: {text}");
    text
}

#[test]
fn clickhouse_types_and_failures() {
    let Ok(server) = std::env::var("HOPPIN_TEST_CLICKHOUSE_URL") else {
        return;
    };
    let id = std::process::id();
    let (source, copy) = (format!("t{id}"), format!("t{id}_copy"));
    let sql = |s: String| http("POST", &server, &s);
    for table in [&source, &copy] {
        sql(format!("DROP TABLE IF EXISTS {table}"));
    }
    sql(format!(
        "CREATE TABLE {source} (id UInt64, small Int64, d Decimal(38,10), f Float64, \
         r Nullable(Float32), s String, n Nullable(String), at DateTime64(9, 'UTC'), \
         a Array(Int32)) ENGINE = MergeTree ORDER BY id"
    ));
    sql(format!(
        "INSERT INTO {source} VALUES \
         (18446744073709551615, -9223372036854775808, '1234567890123456789012345678.0123456789', \
         nan, -inf, '日本語 \"q\",\\n改', NULL, '2026-12-31 23:59:59.123456789', [1,2]), \
         (1, 0, '-0.0000000001', inf, NULL, '', '', '1970-01-01 00:00:00.000000001', [])"
    ));
    sql(format!("CREATE TABLE {copy} AS {source}"));
    let dir = temp("clickhouse");
    let url =
        server
            .replacen("http://", "clickhouse://", 1)
            .replacen("https://", "clickhouses://", 1);
    let step =
        |kind: &str, rest: &str| format!("type = \"clickhouse-{kind}\"\nurl = \"{url}\"\n{rest}");

    let read = |table: &str| {
        rows(
            &dir,
            &step(
                "input",
                &format!("query = \"SELECT * FROM {table} ORDER BY id\""),
            ),
        )
    };
    let text = read(&source);
    for value in [
        "18446744073709551615",
        "-9223372036854775808",
        "1234567890123456789012345678.0123456789",
        "-0.0000000001",
        "2026-12-31 23:59:59.123456789",
        "\"日本語 \"\"q\"\",\n改\"",
        "NaN",
        "-inf",
    ] {
        assert!(text.contains(value), "{value} is missing: {text}");
    }
    ok(
        &dir,
        &step("input", &format!("table = \"{source}\"")),
        &step("output", &format!("table = \"{copy}\"")),
    );
    assert_eq!(read(&copy), text);

    // A failure after rows were sent must not end as a shorter result, not
    // even with one text column, where the message looks like a value.
    for columns in ["toString(number)", "number, toString(number)"] {
        let text = refused(
            &dir,
            &step(
                "input",
                &format!(
                    "query = \"SELECT {columns} FROM numbers(1000000) WHERE NOT throwIf(number = 900000, 'boom')\""
                ),
            ),
        );
        assert!(text.contains("boom"), "{text}");
    }
    let large = rows(
        &dir,
        &step("input", "query = \"SELECT number FROM numbers(200000)\""),
    );
    assert_eq!(large.lines().count(), 200001);
    for table in [&source, &copy] {
        sql(format!("DROP TABLE {table}"));
    }
}

/// Copies an index and compares the documents.
fn copy_an_index(server: &str, name: &str) {
    let id = std::process::id();
    let (source, copy) = (format!("t{id}"), format!("t{id}-copy"));
    let mapping = r#"{"mappings":{"properties":{
        "u":{"type":"long"},"price":{"type":"scaled_float","scaling_factor":100},
        "s":{"type":"text"},"day":{"type":"date"},"o":{"properties":{"a":{"type":"integer"}}},
        "n":{"type":"nested"},"g":{"type":"geo_point"}}}}"#;
    for index in [&source, &copy] {
        http("PUT", &format!("{server}/{index}"), mapping);
    }
    let documents = [
        r#"{"u":9223372036854775807,"price":1234567.89,"s":"日本語 {not json}","day":"2026-12-31T23:59:59.123Z","o":{"a":1},"n":[{"x":1},{"x":2}],"g":{"lat":35.5,"lon":139.7}}"#,
        r#"{"u":-1,"price":-0.05,"s":"[1]","day":null}"#,
    ];
    for (i, document) in documents.iter().enumerate() {
        http(
            "PUT",
            &format!("{server}/{source}/_doc/{i}?refresh=true"),
            document,
        );
    }
    let dir = temp(name);
    let step = |kind: &str, index: &str| {
        format!("type = \"elasticsearch-{kind}\"\nurl = \"{server}\"\nindex = \"{index}\"")
    };
    ok(&dir, &step("input", &source), &step("output", &copy));
    http("POST", &format!("{server}/{copy}/_refresh"), "");
    let read = |index: &str| {
        let text = rows(&dir, &step("input", index));
        let mut lines: Vec<String> = text.lines().map(String::from).collect();
        lines.sort();
        lines
    };
    let text = read(&source);
    assert_eq!(read(&copy), text);
    assert_eq!(text.len(), 3, "{text:?}");
    let written = http("GET", &format!("{server}/{copy}/_doc/0"), "");
    for part in [r#""g":{"#, r#""n":[{"#, "9223372036854775807", "1234567.89"] {
        assert!(written.contains(part), "{part} is missing: {written}");
    }
    let written = http("GET", &format!("{server}/{copy}/_doc/1"), "");
    assert!(written.contains(r#""s":"[1]""#), "{written}");
    for index in [&source, &copy] {
        http("DELETE", &format!("{server}/{index}"), "");
    }
}

#[test]
fn elasticsearch_round_trip() {
    if let Ok(server) = std::env::var("HOPPIN_TEST_ELASTICSEARCH_URL") {
        copy_an_index(&server, "elasticsearch");
    }
}

#[test]
fn opensearch_round_trip() {
    if let Ok(server) = std::env::var("HOPPIN_TEST_OPENSEARCH_URL") {
        copy_an_index(&server, "opensearch");
    }
}

#[test]
fn trino_types_and_failures() {
    let Ok(server) = std::env::var("HOPPIN_TEST_TRINO_URL") else {
        return;
    };
    let dir = temp("trino");
    let url = format!(
        "{}/tpch/sf1",
        server.replacen("http://", "trino://hoppin@", 1)
    );
    let step = |rest: &str| format!("type = \"trino-input\"\nurl = \"{url}\"\n{rest}");
    let query = |sql: &str| step(&format!("query = '''{sql}'''"));
    let text = rows(
        &dir,
        &query(
            "SELECT DECIMAL '1234567890123456789012345678.0123456789', \
             BIGINT '-9223372036854775808', nan(), '日本語', X'00ff', \
             TIMESTAMP '2026-12-31 23:59:59.123456789', \
             TIMESTAMP '2026-12-31 23:59:59 Asia/Tokyo', CAST(NULL AS decimal(10,2))",
        ),
    );
    assert_eq!(
        text.lines().nth(1).unwrap(),
        "1234567890123456789012345678.0123456789,-9223372036854775808,NaN,日本語,00ff,\
         2026-12-31 23:59:59.123456789,2026-12-31 23:59:59 Asia/Tokyo,"
    );
    // Many pages, and a failure after some of them.
    let large = rows(
        &dir,
        &query("SELECT orderkey FROM orders WHERE orderkey <= 800000"),
    );
    assert!(large.lines().count() > 190000);
    let text = refused(
        &dir,
        &query(
            "SELECT orderkey FROM orders WHERE IF(orderkey > 3000000, CAST('x' AS bigint), 1) = 1",
        ),
    );
    assert!(text.contains("Cannot cast"), "{text}");
}
