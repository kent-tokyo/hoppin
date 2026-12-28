//! `neo4j-cypher` on FalkorDB, against a local server speaking its Redis
//! protocol.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::PathBuf;

use hoppin_engine::definition::parse;
use hoppin_engine::runner::{RunOptions, run};

/// Answers each command with `answer(its parts)`.
fn serve(answer: fn(&[String]) -> String) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            std::thread::spawn(move || {
                let mut line = || {
                    let mut line = String::new();
                    (reader.read_line(&mut line).unwrap_or(0) > 0)
                        .then(|| line.trim_end().to_string())
                };
                while let Some(head) = line() {
                    let parts: Vec<String> = (0..head[1..].parse().unwrap())
                        .map(|_| {
                            // The length, then the text (no line breaks here
                            // other than those of the statement).
                            let length: usize = line().unwrap()[1..].parse().unwrap();
                            let mut text = String::new();
                            while text.len() < length {
                                if !text.is_empty() {
                                    text.push_str("\r\n");
                                }
                                text.push_str(&line().unwrap());
                            }
                            text
                        })
                        .collect();
                    if stream.write_all(answer(&parts).as_bytes()).is_err() {
                        return;
                    }
                }
            });
        }
    });
    address
}

fn temp_dir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "hoppin-falkor-{}-{}",
        std::process::id(),
        fastrand::u64(..)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn cypher(address: &str, auth: &str, query: &str, extra: &str) -> Result<String, String> {
    let dir = temp_dir();
    let def = parse(&format!(
        "name = \"g\"\n[[steps]]\nname = \"rows\"\ntype = \"data-grid\"\ncolumns = [\"name\"]\nrows = [[\"a\"]]\n\
         [[steps]]\nname = \"q\"\ntype = \"neo4j-cypher\"\nurl = \"falkordb://{auth}{address}/g\"\nquery = \"{query}\"\n{extra}\n\
         [[steps]]\nname = \"out\"\ntype = \"csv-output\"\nfile = \"out.csv\"\n\
         [[hops]]\nfrom = \"rows\"\nto = \"q\"\n[[hops]]\nfrom = \"q\"\nto = \"out\"\n"
    ))?;
    let opts = RunOptions {
        base_dir: dir.clone(),
        ..RunOptions::default()
    };
    run(&def, &opts).map_err(|e| e.to_string())?;
    Ok(std::fs::read_to_string(dir.join("out.csv"))
        .unwrap_or_default()
        .replace('\r', ""))
}

#[test]
fn reads_the_rows_of_a_statement() {
    let address = serve(|parts| match parts[0].as_str() {
        "AUTH" => "+OK\r\n".into(),
        _ => "*3\r\n*2\r\n$1\r\nn\r\n$1\r\nl\r\n*1\r\n*2\r\n:7\r\n*2\r\n$1\r\nx\r\n$-1\r\n*0\r\n"
            .into(),
    });
    let csv = cypher(
        &address,
        ":pw@",
        "RETURN $name AS n, [] AS l",
        "params = { name = \"name\" }\nreturns = { n = \"integer\", l = \"string\" }",
    )
    .unwrap();
    assert!(csv.contains('7'), "{csv}");
}

#[test]
fn reports_what_the_server_refuses() {
    for (answer, part) in [
        (
            (|_| "-ERR bad query\r\n".into()) as fn(&[String]) -> String,
            "ERR bad query",
        ),
        (|_| "+OK\r\n".into(), "did not answer with a result"),
        (|_| "?\r\n".into(), "unknown answer"),
        (
            |_| "*3\r\n:1\r\n*0\r\n*0\r\n".into(),
            "did not name the columns",
        ),
        (
            |_| "*3\r\n*0\r\n:1\r\n*0\r\n".into(),
            "did not list the rows",
        ),
    ] {
        let e = cypher(
            &serve(answer),
            "",
            "RETURN 1 AS n",
            "returns = { n = \"integer\" }",
        )
        .unwrap_err();
        assert!(e.contains(part), "{part}: {e}");
    }
}

#[test]
fn an_index_that_is_there_already_is_not_an_error() {
    let address = serve(|_| "-Attribute is already indexed\r\n".into());
    cypher(&address, "", "CREATE INDEX FOR (n:A) ON (n.x)", "").unwrap();
}
