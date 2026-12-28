//! `neo4j-cypher` over Bolt, against a local server that speaks it.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;

use hoppin_engine::definition::parse;
use hoppin_engine::runner::{RunOptions, run};

/// A PackStream string shorter than 256 bytes.
fn s(text: &str) -> Vec<u8> {
    let mut out = if text.len() < 16 {
        vec![0x80 | text.len() as u8]
    } else {
        vec![0xD0, text.len() as u8]
    };
    out.extend(text.as_bytes());
    out
}

/// A map of fewer than 16 entries.
fn map(entries: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut out = vec![0xA0 | entries.len() as u8];
    for (k, v) in entries {
        out.extend(s(k));
        out.extend(v);
    }
    out
}

fn list(items: &[Vec<u8>]) -> Vec<u8> {
    let mut out = vec![0x90 | items.len() as u8];
    out.extend(items.concat());
    out
}

fn structure(tag: u8, fields: &[Vec<u8>]) -> Vec<u8> {
    let mut out = vec![0xB0 | fields.len() as u8, tag];
    out.extend(fields.concat());
    out
}

/// One message with one field, in a chunk, after an empty chunk that only
/// keeps the line open.
fn send(stream: &mut TcpStream, tag: u8, field: Vec<u8>) {
    let message = structure(tag, &[field]);
    let mut out = vec![0, 0];
    out.extend((message.len() as u16).to_be_bytes());
    out.extend(message);
    out.extend([0, 0]);
    let _ = stream.write_all(&out);
}

/// The tag of the next message.
fn receive(stream: &mut TcpStream) -> Option<u8> {
    let mut message = Vec::new();
    loop {
        let mut size = [0; 2];
        stream.read_exact(&mut size).ok()?;
        let size = u16::from_be_bytes(size) as usize;
        if size == 0 {
            return message.get(1).copied();
        }
        let at = message.len();
        message.resize(at + size, 0);
        stream.read_exact(&mut message[at..]).ok()?;
    }
}

/// What the server answers to a statement: the record it gives, or a
/// failure.
#[derive(Clone)]
enum Answer {
    Record(Vec<Vec<u8>>),
    Failure,
    /// A raw message in place of the record.
    Raw(Vec<u8>),
}

fn serve(version: u8, answer: Answer) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let answer = answer.clone();
            std::thread::spawn(move || {
                let mut hello = [0; 20];
                if stream.read_exact(&mut hello).is_err() {
                    return;
                }
                let _ = stream.write_all(&[0, 0, 0, version]);
                while let Some(tag) = receive(&mut stream) {
                    match (tag, &answer) {
                        (0x10, Answer::Failure) => send(
                            &mut stream,
                            0x7F,
                            map(&[("code", s("Bad.Code")), ("message", s("no"))]),
                        ),
                        (0x10, _) => send(
                            &mut stream,
                            0x70,
                            map(&[("fields", list(&[s("a"), s("b")]))]),
                        ),
                        (0x3F, Answer::Record(values)) => {
                            send(&mut stream, 0x71, list(values));
                            send(&mut stream, 0x70, map(&[]));
                        }
                        (0x3F, Answer::Raw(bytes)) => {
                            let mut out = (bytes.len() as u16).to_be_bytes().to_vec();
                            out.extend(bytes);
                            out.extend([0, 0]);
                            let _ = stream.write_all(&out);
                        }
                        _ => send(&mut stream, 0x70, map(&[])),
                    }
                }
            });
        }
    });
    address
}

fn temp_dir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "hoppin-bolt-{}-{}",
        std::process::id(),
        fastrand::u64(..)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn cypher(address: &str, auth: &str, extra: &str) -> Result<String, String> {
    let dir = temp_dir();
    let def = parse(&format!(
        "[[steps]]\nname = \"rows\"\ntype = \"data-grid\"\ncolumns = [\"name\"]\nrows = [[\"a\"]]\n\
         [[steps]]\nname = \"q\"\ntype = \"neo4j-cypher\"\nurl = \"bolt://{auth}{address}\"\nquery = \"RETURN 1\"\n{extra}\n\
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

const RETURNS: &str = "params = { name = \"name\" }\nreturns = { a = \"string\", b = \"string\" }";

#[test]
fn reads_every_kind_of_value() {
    let node = structure(
        b'N',
        &[vec![1], list(&[s("L")]), map(&[("name", s("node"))])],
    );
    let relationship = structure(
        b'R',
        &[vec![1], vec![2], vec![3], s("T"), map(&[("w", vec![7])])],
    );
    let long = "x".repeat(20);
    let values = list(&[
        vec![0xC0],
        vec![0xC2],
        vec![0xC3],
        vec![0xF0],
        vec![0xC8, 0x80],
        vec![0xC9, 1, 0],
        vec![0xCA, 0, 1, 0, 0],
        vec![0xCB, 0, 0, 0, 1, 0, 0, 0, 0],
        vec![0xC1, 0x3F, 0xF8, 0, 0, 0, 0, 0, 0],
        s(&long),
        relationship,
        structure(b'D', &[vec![5]]),
    ]);
    let address = serve(5, Answer::Record(vec![values, node]));
    let csv = cypher(&address, "u:p@", RETURNS).unwrap();
    for part in ["4294967296", "65536", "-128", "1.5", &long, "node"] {
        assert!(csv.contains(part), "{part} in {csv}");
    }
}

#[test]
fn reports_what_the_server_refuses() {
    let record = |bytes: &[u8]| Answer::Raw(bytes.to_vec());
    for (version, answer, part) in [
        (0, Answer::Failure, "no Bolt version in common"),
        (5, Answer::Failure, "Bad.Code: no"),
        (5, record(&[0xB1, 0x10, 0xC0]), "out of order"),
        (5, record(&[0x01]), "not a message"),
        (5, record(&[0xB1, 0x71, 0xC4]), "unknown Bolt marker"),
        (5, record(&[0xB1, 0x71, 0xCC, 1, 0]), "byte arrays"),
        (5, record(&[0xB1, 0x71, 0x85, b'a']), "cut short"),
    ] {
        let e = cypher(&serve(version, answer), "", RETURNS).unwrap_err();
        assert!(e.contains(part), "{part}: {e}");
    }
}
