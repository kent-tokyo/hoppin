//! Elasticsearch, ClickHouse and Trino against small local HTTP servers that
//! give the answers the real services give.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use hoppin_engine::definition::parse;
use hoppin_engine::runner::{RunOptions, run};

/// `METHOD /path?query` and the body of each request.
type Log = Arc<Mutex<Vec<(String, String)>>>;

fn handle<F>(mut stream: TcpStream, own: &str, seen: &Log, answer: &Mutex<F>)
where
    F: Fn(&str, &str, &str) -> (u16, String),
{
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut first = String::new();
    if reader.read_line(&mut first).unwrap_or(0) == 0 {
        return;
    }
    let mut length = 0;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
            break;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse().unwrap();
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    let body = String::from_utf8_lossy(&body).into_owned();
    let request = first.rsplit_once(' ').map_or("", |x| x.0).to_string();
    seen.lock().unwrap().push((request.clone(), body.clone()));
    let (status, text) = answer.lock().unwrap()(&request, &body, own);
    let _ = write!(
        stream,
        "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
        text.len()
    );
}

/// Serves `answer(request line, body) -> (status, body)` until the test ends.
fn serve(answer: impl Fn(&str, &str, &str) -> (u16, String) + Send + 'static) -> (String, Log) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("127.0.0.1:{}", listener.local_addr().unwrap().port());
    let log: Log = Arc::default();
    let (own, seen) = (base.clone(), log.clone());
    let answer = Arc::new(Mutex::new(answer));
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { continue };
            let (own, seen, answer) = (own.clone(), seen.clone(), answer.clone());
            // One thread for each connection: an idle one blocks no other.
            std::thread::spawn(move || handle(stream, &own, &seen, &answer));
        }
    });
    (base, log)
}

fn temp_dir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "hoppin-stand-in-{}-{}",
        std::process::id(),
        fastrand::u64(..)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Reads with the step `body` and returns the CSV that came out.
fn read(body: &str) -> Result<String, String> {
    let dir = temp_dir();
    let def = parse(&format!(
        "name = \"r\"\n[[steps]]\nname = \"in\"\n{body}\n[[steps]]\nname = \"out\"\ntype = \"csv-output\"\nfile = \"out.csv\"\n[[hops]]\nfrom = \"in\"\nto = \"out\"\n"
    ))
    .unwrap();
    let opts = RunOptions {
        base_dir: dir.clone(),
        ..RunOptions::default()
    };
    run(&def, &opts).map_err(|e| e.to_string())?;
    Ok(std::fs::read_to_string(dir.join("out.csv"))
        .unwrap()
        .replace('\r', ""))
}

/// Writes `csv`, typed by `convert`, with the step `body`.
fn write(csv: &str, body: &str) -> Result<(), String> {
    let dir = temp_dir();
    std::fs::write(dir.join("in.csv"), csv).unwrap();
    let def = parse(&format!(
        "name = \"w\"\n[[steps]]\nname = \"in\"\ntype = \"csv-input\"\nfile = \"in.csv\"\n[[steps]]\nname = \"out\"\n{body}\n[[hops]]\nfrom = \"in\"\nto = \"out\"\n"
    ))
    .unwrap();
    let opts = RunOptions {
        base_dir: dir,
        ..RunOptions::default()
    };
    run(&def, &opts).map(|_| ()).map_err(|e| e.to_string())
}

fn fails(result: Result<impl std::fmt::Debug, String>, part: &str) {
    let e = result.expect_err(part);
    assert!(e.contains(part), "expected {part:?} in {e}");
}

const MAPPING: &str = r#"{"shop":{"mappings":{"properties":{
  "name":{"type":"keyword"},"qty":{"type":"integer"},"big":{"type":"unsigned_long"},
  "price":{"type":"scaled_float"},"rate":{"type":"double"},"open":{"type":"boolean"},
  "tags":{"type":"keyword"},"nested":{"properties":{}}}}}}"#;

fn hits(source: &str) -> String {
    format!(
        r#"{{"timed_out":false,"_shards":{{"failed":0}},"_scroll_id":"s1","hits":{{"hits":[{{"_id":"a","_source":{source}}}]}}}}"#
    )
}

const NO_HITS: &str =
    r#"{"timed_out":false,"_shards":{"failed":0},"_scroll_id":"s1","hits":{"hits":[]}}"#;

fn elastic(search: String) -> (String, Log) {
    serve(move |request, _, _| {
        let answer = if request.contains("/_mapping") {
            MAPPING.to_string()
        } else if request.starts_with("POST /shop/_search") {
            search.clone()
        } else if request.starts_with("POST /_search/scroll") {
            NO_HITS.to_string()
        } else {
            "{}".to_string()
        };
        (200, answer)
    })
}

#[test]
fn elasticsearch_reads_an_index() {
    let (host, log) = elastic(hits(
        r#"{"name":"tokyo","qty":[3],"big":18446744073709551615,"price":12.50,"rate":0.5,"open":true,"tags":["a","b"],"nested":{"x":1}}"#,
    ));
    let url = format!("url = \"http://u:p@{host}\"\nindex = \"shop\"");
    let csv = read(&format!("type = \"elasticsearch-input\"\n{url}")).unwrap();
    assert!(csv.starts_with("_id,"), "{csv}");
    assert!(csv.contains("18446744073709551615"), "{csv}");
    assert!(csv.contains("12.50"), "{csv}");
    // The lock is released at once: the server takes it for every request.
    assert!(
        log.lock()
            .unwrap()
            .iter()
            .any(|(r, _)| r.starts_with("DELETE /_search/scroll"))
    );

    let only_id = read(&format!(
        "type = \"elasticsearch-input\"\n{url}\ncolumns = [\"_id\"]\nquery = '{{\"match_all\":{{}}}}'"
    ))
    .unwrap();
    assert_eq!(only_id, "_id\na\n");
    fails(
        read(&format!(
            "type = \"elasticsearch-input\"\n{url}\ncolumns = [\"nmae\"]"
        )),
        "did you mean `name`",
    );
}

#[test]
fn elasticsearch_stops_on_answers_that_are_not_complete() {
    for (search, part) in [
        (hits(r#"{"other":1}"#), "that the mapping does not"),
        (hits(r#"{"qty":[1,2]}"#), "several values"),
        (hits(r#"{"qty":"x"}"#), "not a whole number"),
        (hits(r#"{"rate":"x"}"#), "not a number"),
        (hits(r#"{"price":"x"}"#), "not a decimal"),
        (hits(r#"{"open":"x"}"#), "not true or false"),
        (hits("null"), "has no _source"),
        (r#"{"timed_out":true}"#.to_string(), "timed out"),
        (
            r#"{"timed_out":false,"_shards":{"failed":1}}"#.to_string(),
            "failed on some shards",
        ),
        (
            r#"{"timed_out":false,"_shards":{"failed":0}}"#.to_string(),
            "has no hits",
        ),
        ("not json".to_string(), "not readable"),
    ] {
        let (host, _) = elastic(search);
        fails(
            read(&format!(
                "type = \"elasticsearch-input\"\nurl = \"http://{host}\"\nindex = \"shop\""
            )),
            part,
        );
    }
    for (status, body, part) in [
        (401, "no", "refused the user or password"),
        (404, "index_not_found_exception", "there is no index"),
        (302, "", "redirect"),
        (500, "boom", "Elasticsearch error (500)"),
    ] {
        let (host, _) = serve(move |_, _, _| (status, body.to_string()));
        fails(
            read(&format!(
                "type = \"elasticsearch-input\"\nurl = \"http://{host}\"\nindex = \"shop\""
            )),
            part,
        );
    }
}

#[test]
fn elasticsearch_indexes_rows_after_the_run() {
    let (host, log) = serve(|request, _, _| {
        let answer = if request.contains("/_bulk") {
            r#"{"items":[{"index":{}},{"index":{}}]}"#
        } else {
            "{}"
        };
        (200, answer.to_string())
    });
    let body = format!(
        "type = \"elasticsearch-output\"\nurl = \"http://{host}\"\nindex = \"shop\"\nid-column = \"id\""
    );
    write("id,name\n1,a\n2,b\n", &body).unwrap();
    let sent = log.lock().unwrap().last().unwrap().1.clone();
    assert!(sent.contains(r#""_id":"1""#), "{sent}");
    fails(write("id,name\n,a\n", &body), "the id is empty");
    fails(write("other\n1\n", &body), "have no column `id`");

    let (host, _) = serve(|request, _, _| {
        let answer = if request.contains("/_bulk") {
            r#"{"items":[{"index":{}},{"index":{"error":{"type":"mapper","reason":"bad"}}}]}"#
        } else {
            "{}"
        };
        (200, answer.to_string())
    });
    fails(
        write(
            "name\na\nb\n",
            &format!("type = \"elasticsearch-output\"\nurl = \"http://{host}\"\nindex = \"shop\""),
        ),
        "a document was refused (mapper: bad). 1 of 2 rows",
    );
}

const NAMES: &str = r#"["b","i","u","big","f","d","s","fx","day","at","ms","o"]"#;
const TYPES: &str = r#"["Bool","Nullable(Int32)","UInt64","Int128","Float64","Decimal(10, 2)","LowCardinality(String)","FixedString(4)","Date32","DateTime('UTC')","DateTime64(3)","Array(String)"]"#;
const ROW: &str = r#"["true",null,"18446744073709551615","170141183460469231731687303715884105727","1.5","12.30","x","ab\u0000\u0000","2026-01-02","2026-01-02 03:04:05","2026-01-02 03:04:05.123",["a"]]"#;

#[test]
fn clickhouse_reads_every_kind_of_column() {
    let (host, log) = serve(|_, _, _| (200, format!("{NAMES}\n{TYPES}\n{ROW}\n")));
    let url = format!("url = \"clickhouse://u%40x:p@{host}/shop\"");
    let csv = read(&format!(
        "type = \"clickhouse-input\"\n{url}\ntable = \"shop.t\""
    ))
    .unwrap();
    assert!(csv.contains("2026-01-02 03:04:05.123"), "{csv}");
    assert!(csv.contains(",ab,"), "{csv}");
    let log = log.lock().unwrap();
    assert!(log[0].1.contains("FROM `shop`.`t`"), "{}", log[0].1);

    for (status, body, part) in [
        (200, "".to_string(), "gave no columns"),
        (
            200,
            "[\"a\"]\n[\"Int8\"]\nnot json\n".to_string(),
            "stopped before the last row",
        ),
        (
            200,
            "[\"a\"]\n[\"Int8\"]\n[1,2]\n".to_string(),
            "2 values for 1 columns",
        ),
        (
            200,
            "[\"a\"]\n[\"Int8\"]\n[\"x\"]\n".to_string(),
            "not a whole number",
        ),
        (
            200,
            "[\"a\"]\n[\"Date\"]\n[\"x\"]\n".to_string(),
            "not a date",
        ),
        (403, "no".to_string(), "refused the user or password"),
        (307, "".to_string(), "redirect"),
        (500, "boom".to_string(), "ClickHouse error (500)"),
    ] {
        let (host, _) = serve(move |_, _, _| (status, body.clone()));
        fails(
            read(&format!(
                "type = \"clickhouse-input\"\nurl = \"clickhouse://{host}\"\nquery = \"select 1;\""
            )),
            part,
        );
    }
}

/// A ClickHouse with one table of the given columns.
fn clickhouse(columns: &'static [(&'static str, &'static str)]) -> (String, Log) {
    serve(move |_, body, _| {
        let answer = if body.starts_with("DESCRIBE") {
            columns
                .iter()
                .map(|(name, ty)| {
                    let default = if *name == "computed" { "ALIAS" } else { "" };
                    format!("[\"{name}\",\"{ty}\",\"{default}\"]\n")
                })
                .collect()
        } else {
            String::new()
        };
        (200, answer)
    })
}

#[test]
fn clickhouse_appends_rows_and_refuses_values_that_do_not_fit() {
    const COLUMNS: &[(&str, &str)] = &[
        ("b", "Bool"),
        ("i", "Int8"),
        ("big", "UInt128"),
        ("f", "Float64"),
        ("d", "Decimal(10, 2)"),
        ("s", "String"),
        ("fx", "FixedString(2)"),
        ("day", "Date"),
        ("day32", "Date32"),
        ("at", "DateTime"),
        ("ms", "DateTime64(3)"),
        ("list", "Array(String)"),
        ("n", "Nullable(Int32)"),
        ("computed", "Int32"),
    ];
    let (host, log) = clickhouse(COLUMNS);
    let body =
        format!("type = \"clickhouse-output\"\nurl = \"clickhouse://{host}\"\ntable = \"t\"");
    write(
        "b,i,big,f,d,s,fx,day,day32,at,ms,list,n\ntrue,1,9,1.5,2.50,a,ab,2026-01-02,1900-01-02,2026-01-02 03:04:05,2026-01-02 03:04:05.5,[1],\n0,-1,1,2,3,[x,u,2026-01-02,2026-01-02,2026-01-02 00:00:00,2026-01-02 00:00:00,plain,4\n",
        &body,
    )
    .unwrap();
    let sent = log.lock().unwrap().last().unwrap().1.clone();
    assert!(sent.contains("[true,1,\"9\",1.5"), "{sent}");
    for (csv, part) in [
        ("b\nyes\n", "not true or false"),
        ("i\n200\n", "out of range for Int8"),
        ("fx\nabc\n", "is 3 bytes"),
        ("day\n1960-01-01\n", "out of range for Date"),
        ("at\n2200-01-01 00:00:00\n", "out of range for DateTime"),
        ("at\n2026-01-01 00:00:00.5\n", "more decimal places"),
        ("i\n\"\"\n", "not Nullable"),
        ("computed\n1\n", "is computed by ClickHouse"),
        ("dya\n1\n", "has no column `dya`"),
    ] {
        fails(write(csv, &body), part);
    }
}

#[test]
fn trino_reads_page_by_page() {
    let (host, log) = serve(|request, _, own| {
        let answer = if request.starts_with("POST /v1/statement") {
            format!(r#"{{"nextUri":"http://{own}/1"}}"#)
        } else if request.starts_with("GET /1") {
            format!(
                r#"{{"nextUri":"http://{own}/2","columns":[
                {{"name":"b","type":"boolean"}},{{"name":"i","type":"bigint"}},
                {{"name":"f","type":"double"}},{{"name":"d","type":"decimal(10,2)"}},
                {{"name":"day","type":"date"}},{{"name":"at","type":"timestamp(6)"}},
                {{"name":"z","type":"timestamp(3) with time zone"}},
                {{"name":"x","type":"varbinary"}},{{"name":"m","type":"map(varchar,integer)"}}],
                "data":[[true,1,1.5,"2.50","2026-01-02","2026-01-02 03:04:05.000001","2026-01-02 00:00:00 UTC","AQI=",{{"k":1}}]]}}"#
            )
        } else {
            r#"{"data":[[false,null,null,null,null,null,null,null,null]]}"#.to_string()
        };
        (200, answer)
    });
    let url = format!("url = \"trino://me@{host}/hive/default\"");
    let csv = read(&format!("type = \"trino-input\"\n{url}\ntable = \"a.b\"")).unwrap();
    assert!(csv.contains("0102"), "{csv}");
    assert!(csv.contains("2026-01-02 03:04:05.000001"), "{csv}");
    assert_eq!(csv.lines().count(), 3, "{csv}");
    assert!(log.lock().unwrap()[0].1.contains("\"a\".\"b\""));

    for (status, body, part) in [
        (
            200,
            r#"{"error":{"message":"no such table"}}"#,
            "Trino: no such table",
        ),
        (200, "{}", "gave no columns"),
        (200, r#"{"nextUri":"http://elsewhere/1"}"#, "not http://127"),
        (
            200,
            r#"{"columns":[{"name":"a","type":"integer"}],"data":[[1,2]]}"#,
            "2 values for 1 columns",
        ),
        (
            200,
            r#"{"columns":[{"name":"a","type":"integer"}],"data":[1]}"#,
            "not a list",
        ),
        (
            200,
            r#"{"columns":[{"name":"a","type":"integer"}],"data":[["x"]]}"#,
            "not a whole number",
        ),
        (200, "x", "not readable"),
        (401, "no", "refused the user or password"),
        (500, "boom", "Trino error (500)"),
    ] {
        let (host, _) = serve(move |_, _, _| (status, body.to_string()));
        fails(
            read(&format!(
                "type = \"trino-input\"\nurl = \"trino://{host}\"\nquery = \"select 1\""
            )),
            part,
        );
    }
}
