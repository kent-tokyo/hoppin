//! CSV files on an FTP server, against a small local one.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use hoppin_engine::definition::parse;
use hoppin_engine::runner::{RunOptions, run};

type Files = Arc<Mutex<HashMap<String, Vec<u8>>>>;

/// What the server does wrong.
#[derive(Clone, Copy, PartialEq)]
enum Fault {
    None,
    Login,
    WrongSize,
    Rename,
}

fn serve(fault: Fault, files: Files) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    std::thread::spawn(move || {
        for control in listener.incoming() {
            let Ok(mut control) = control else { continue };
            let files = files.clone();
            std::thread::spawn(move || {
                let mut reader = BufReader::new(control.try_clone().unwrap());
                let mut reply = move |text: &str| {
                    let _ = control.write_all(format!("{text}\r\n").as_bytes());
                };
                reply("220 ready");
                let mut passive = None;
                let mut from = String::new();
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 {
                        return;
                    }
                    let line = line.trim_end();
                    let (command, path) = line.split_once(' ').unwrap_or((line, ""));
                    match command {
                        "USER" => reply("331 password"),
                        "PASS" if fault == Fault::Login => reply("530 no"),
                        "PASS" => reply("230 in"),
                        "PASV" => {
                            let data = TcpListener::bind("127.0.0.1:0").unwrap();
                            let port = data.local_addr().unwrap().port();
                            passive = Some(data);
                            reply(&format!(
                                "227 passive (127,0,0,1,{},{})",
                                port / 256,
                                port % 256
                            ));
                        }
                        "SIZE" => match files.lock().unwrap().get(path) {
                            Some(f) if fault == Fault::WrongSize => {
                                reply(&format!("213 {}", f.len() + 1))
                            }
                            Some(f) => reply(&format!("213 {}", f.len())),
                            None => reply("550 none"),
                        },
                        "RETR" => {
                            let file = files.lock().unwrap().get(path).cloned();
                            match (file, passive.take()) {
                                (Some(file), Some(data)) => {
                                    reply("150 sending");
                                    let (mut stream, _) = data.accept().unwrap();
                                    stream.write_all(&file).unwrap();
                                    drop(stream);
                                    reply("226 sent");
                                }
                                _ => reply("550 none"),
                            }
                        }
                        "STOR" => {
                            reply("150 receiving");
                            let (mut stream, _) = passive.take().unwrap().accept().unwrap();
                            let mut file = Vec::new();
                            stream.read_to_end(&mut file).unwrap();
                            files.lock().unwrap().insert(path.to_string(), file);
                            reply("226 stored");
                        }
                        "RNFR" => {
                            from = path.to_string();
                            reply("350 to what");
                        }
                        "RNTO" if fault == Fault::Rename => reply("553 no"),
                        "RNTO" => {
                            let mut files = files.lock().unwrap();
                            let file = files.remove(&from).unwrap_or_default();
                            files.insert(path.to_string(), file);
                            reply("250 renamed");
                        }
                        "DELE" => {
                            files.lock().unwrap().remove(path);
                            reply("250 deleted");
                        }
                        "MKD" => reply("257 made"),
                        "QUIT" => reply("221 bye"),
                        _ => reply("200 ok"),
                    }
                }
            });
        }
    });
    address
}

fn temp_dir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "hoppin-ftp-{}-{}",
        std::process::id(),
        fastrand::u64(..)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn convert(input: &str, output: &str) -> Result<PathBuf, String> {
    let dir = temp_dir();
    std::fs::write(dir.join("in.csv"), "a\n1\n").unwrap();
    let def = parse(&format!(
        "[[steps]]\nname = \"in\"\ntype = \"csv-input\"\nfile = \"{input}\"\n\
         [[steps]]\nname = \"out\"\ntype = \"csv-output\"\nfile = \"{output}\"\n\
         [[hops]]\nfrom = \"in\"\nto = \"out\"\n"
    ))?;
    let opts = RunOptions {
        base_dir: dir.clone(),
        ..RunOptions::default()
    };
    run(&def, &opts).map_err(|e| e.to_string())?;
    Ok(dir)
}

#[test]
fn files_are_downloaded_and_uploaded() {
    let files: Files = Arc::default();
    let host = serve(Fault::None, files.clone());
    convert("in.csv", &format!("ftp://u:p@{host}/a/b/out.csv")).unwrap();
    let sent = files.lock().unwrap().get("/a/b/out.csv").cloned().unwrap();
    assert!(sent.starts_with(b"a"));
    // Again, over the file that is there, and without a user.
    convert("in.csv", &format!("ftp://{host}/~/out.csv")).unwrap();
    convert("in.csv", &format!("ftp://{host}/~/out.csv")).unwrap();
    let dir = convert(&format!("ftp://u:p@{host}/a/b/out.csv"), "down.csv").unwrap();
    assert!(dir.join("down.csv").exists());
    assert_eq!(files.lock().unwrap().len(), 2);
}

#[test]
fn a_broken_transfer_is_reported() {
    let files: Files = Arc::default();
    files
        .lock()
        .unwrap()
        .insert("/x.csv".into(), b"a\n1\n".to_vec());
    for (fault, part) in [
        (Fault::Login, "cannot sign in"),
        (Fault::WrongSize, "bytes arrived"),
    ] {
        let host = serve(fault, files.clone());
        let e = convert(&format!("ftp://u:p@{host}/x.csv"), "down.csv").unwrap_err();
        assert!(e.contains(part), "{e}");
    }
    let host = serve(Fault::None, files.clone());
    let e = convert(&format!("ftp://{host}/none.csv"), "down.csv").unwrap_err();
    assert!(e.contains("refused the file (550)"), "{e}");
    for (fault, part) in [(Fault::WrongSize, "server holds"), (Fault::Rename, "553")] {
        let host = serve(fault, files.clone());
        let e = convert("in.csv", &format!("ftp://{host}/up.csv")).unwrap_err();
        assert!(e.contains(part), "{e}");
    }
    // Neither failure left a file behind under the target's name.
    assert!(!files.lock().unwrap().contains_key("/up.csv"));
}
