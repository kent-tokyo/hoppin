use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;

use super::*;

/// Request line, `Authorization` header and body.
type Asked = (String, String, J);

/// Answers one request per `(status, body)`; returns what was asked:
/// request line, `Authorization` header and body.
fn server(answers: Vec<(u16, &'static str)>) -> (String, std::thread::JoinHandle<Vec<Asked>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!(
        "neo4j+http://u:p@ss/w@{}/graph",
        listener.local_addr().unwrap()
    );
    let handle = std::thread::spawn(move || {
        let mut seen = Vec::new();
        for (status, body) in answers {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream);
            let mut first = String::new();
            reader.read_line(&mut first).unwrap();
            let (mut auth, mut length) = (String::new(), 0);
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line.trim().is_empty() {
                    break;
                }
                let (k, v) = line.split_once(':').unwrap();
                match k.to_ascii_lowercase().as_str() {
                    "authorization" => auth = v.trim().to_string(),
                    "content-length" => length = v.trim().parse().unwrap(),
                    _ => {}
                }
            }
            let mut sent = vec![0; length];
            reader.read_exact(&mut sent).unwrap();
            seen.push((
                first.trim().to_string(),
                auth,
                serde_json::from_slice(&sent).unwrap(),
            ));
            write!(
                reader.get_mut(),
                "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
        seen
    });
    (url, handle)
}

fn schema(names: &[&str]) -> Schema {
    Schema::new(
        names
            .iter()
            .map(|n| Field::new(*n, DataType::String))
            .collect(),
    )
}

fn row(n: u64, values: &[&str]) -> Row {
    Row {
        row: n,
        values: values.iter().map(|v| Value::Text(v.to_string())).collect(),
    }
}

#[test]
fn each_row_sends_parameters_and_adds_what_comes_back() {
    let (url, server) = server(vec![(
        202,
        r#"{"data":{"fields":["n","name"],"values":[[1,"a"],[2,null]]}}"#,
    )]);
    let mut step = Cypher::new(
        "c",
        CypherOptions {
            url,
            query: "MATCH (p {id: $id}) RETURN p.n AS n, p.name AS name".into(),
            params: vec![("id".into(), "ID".into())],
            param_types: vec![("id".into(), "integer".into())],
            returns: vec![
                ("name".into(), "string".into()),
                ("n".into(), "integer".into()),
            ],
            ..CypherOptions::default()
        },
    );
    let out = step.output_schema(&schema(&["ID"])).unwrap();
    assert_eq!(out.fields.len(), 3);
    let Outcome::Many(rows) = step.apply(row(1, &[" 7"])).unwrap() else {
        panic!()
    };
    assert_eq!(rows.len(), 2);
    assert_eq!(
        rows[0].values[1..],
        [Value::Text("a".into()), Value::Int(1)]
    );
    assert_eq!(rows[1].values[1..], [Value::Null, Value::Int(2)]);
    let seen = server.join().unwrap();
    assert_eq!(seen[0].0, "POST /db/graph/query/v2 HTTP/1.1");
    // "u:p@ss/w" in base64.
    assert_eq!(seen[0].1, "Basic dTpwQHNzL3c=");
    assert_eq!(seen[0].2["parameters"], json!({"id": 7}));
}

#[test]
fn unwind_sends_rows_as_one_list() {
    let ok = r#"{"data":{"fields":[],"values":[]}}"#;
    let (url, server) = server(vec![(202, ok), (202, ok)]);
    let mut step = Cypher::new(
        "c",
        CypherOptions {
            url,
            query: "UNWIND $events AS e CREATE (:E {id: e.id})".into(),
            params: vec![("id".into(), "ID".into())],
            unwind: Some("events".into()),
            batch_size: 2,
            ..CypherOptions::default()
        },
    );
    step.output_schema(&schema(&["ID"])).unwrap();
    for n in 1..=3 {
        step.apply(row(n, &[&n.to_string()])).unwrap();
    }
    assert_eq!(step.finish().unwrap().count(), 0);
    let seen = server.join().unwrap();
    assert_eq!(
        seen[0].2["parameters"],
        json!({"events": [{"id": "1"}, {"id": "2"}]})
    );
    assert_eq!(seen[1].2["parameters"], json!({"events": [{"id": "3"}]}));
}

#[test]
fn a_script_is_one_transaction() {
    let (url, server) = server(vec![
        (
            202,
            r#"{"data":{"fields":[],"values":[]},"transaction":{"id":"t1"}}"#,
        ),
        (202, r#"{"data":{"fields":[],"values":[]}}"#),
        (202, "{}"),
    ]);
    assert_eq!(
        run_script(&url, "CREATE (:A {t: 'x;y'})\n;\nCREATE (:B)\n;\n").unwrap(),
        2
    );
    let asked: Vec<String> = server.join().unwrap().into_iter().map(|s| s.0).collect();
    assert_eq!(
        asked,
        [
            "POST /db/graph/query/v2/tx HTTP/1.1",
            "POST /db/graph/query/v2/tx/t1 HTTP/1.1",
            "POST /db/graph/query/v2/tx/t1/commit HTTP/1.1",
        ]
    );
}

#[test]
fn a_server_without_the_query_api_gets_the_older_one_and_errors_show() {
    let (url, server) = server(vec![
        (404, ""),
        (
            200,
            r#"{"results":[{"columns":["x"],"data":[{"row":[1]}]}],"errors":[]}"#,
        ),
        (
            200,
            r#"{"results":[],"errors":[{"code":"Neo.ClientError.Statement.SyntaxError","message":"bad"}]}"#,
        ),
    ]);
    let mut client = Client::new(&url).unwrap();
    let none = json!({});
    let records = client.run(&[("RETURN 1 AS x", &none)]).unwrap();
    assert_eq!(records[0].rows, [[json!(1)]]);
    let error = client.run(&[("RETRN", &none)]).unwrap_err();
    assert!(
        error.contains("SyntaxError") && !error.contains("p@ss"),
        "{error}"
    );
    let asked: Vec<String> = server.join().unwrap().into_iter().map(|s| s.0).collect();
    assert_eq!(asked[1], "POST /db/graph/tx/commit HTTP/1.1");
}

#[test]
fn urls() {
    assert!(Client::new("bolt://h:7687").is_err());
    assert!(Client::new("neo4j+http://").is_err());
    let c = Client::new("neo4j+https://h:7473").unwrap();
    assert_eq!(c.base, "https://h:7473/db/neo4j");
    assert_eq!(split_script("RETURN 1;\n"), ["RETURN 1"]);
}
