//! `sftp://` files and the `sftp-get` / `sftp-put` actions against a small
//! in-process server over a temporary folder.
//!
//! The client reads its settings from the environment, so the server runs
//! in this process and the client in a child of it with those set.

use std::collections::HashMap;
use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use hoppin_engine::runner::RunOptions;
use hoppin_engine::workflow::{parse, run};
use russh::server::{Auth, ChannelOpenHandle, Msg, Session};
use russh::{Channel, ChannelId};
use russh_sftp::protocol::{
    Attrs, Data, File, FileAttributes, Handle, Name, OpenFlags, SftpHandle, SftpString, Status,
    StatusCode, Version,
};

struct Files {
    root: PathBuf,
    open: HashMap<String, fs::File>,
    listing: HashMap<String, Option<Vec<File>>>,
}

impl Files {
    fn path(&self, p: &SftpString) -> PathBuf {
        self.root.join(p.trim_start_matches('/'))
    }

    fn attrs(&self, id: u32, p: &SftpString) -> Result<Attrs, StatusCode> {
        let meta = fs::metadata(self.path(p)).map_err(status)?;
        Ok(Attrs {
            id,
            attrs: FileAttributes::from(&meta),
        })
    }
}

fn status(e: std::io::Error) -> StatusCode {
    match e.kind() {
        std::io::ErrorKind::NotFound => StatusCode::NoSuchFile,
        std::io::ErrorKind::PermissionDenied => StatusCode::PermissionDenied,
        _ => StatusCode::Failure,
    }
}

fn done(id: u32, result: std::io::Result<()>) -> Result<Status, StatusCode> {
    result.map_err(status)?;
    Ok(Status {
        id,
        status_code: StatusCode::Ok,
        error_message: String::new(),
        language_tag: String::new(),
    })
}

fn key(h: &SftpHandle) -> String {
    String::from_utf8_lossy(h.as_bytes()).into_owned()
}

impl russh_sftp::server::Handler for Files {
    type Error = StatusCode;

    fn unimplemented(&self) -> StatusCode {
        StatusCode::OpUnsupported
    }

    async fn init(&mut self, _: u32, _: HashMap<String, String>) -> Result<Version, StatusCode> {
        Ok(Version::new())
    }

    async fn open(
        &mut self,
        id: u32,
        filename: SftpString,
        pflags: OpenFlags,
        _: FileAttributes,
    ) -> Result<Handle, StatusCode> {
        let write = pflags.contains(OpenFlags::WRITE);
        let file = fs::OpenOptions::new()
            .read(!write)
            .write(write)
            .create(write)
            .truncate(write)
            .open(self.path(&filename))
            .map_err(status)?;
        let name = filename.clone();
        self.open.insert(name.clone(), file);
        Ok(Handle {
            id,
            handle: name.into(),
        })
    }

    async fn close(&mut self, id: u32, handle: SftpHandle) -> Result<Status, StatusCode> {
        self.open.remove(&key(&handle));
        self.listing.remove(&key(&handle));
        done(id, Ok(()))
    }

    async fn read(
        &mut self,
        id: u32,
        handle: SftpHandle,
        offset: u64,
        len: u32,
    ) -> Result<Data, StatusCode> {
        let file = self
            .open
            .get_mut(&key(&handle))
            .ok_or(StatusCode::Failure)?;
        file.seek(SeekFrom::Start(offset)).map_err(status)?;
        let mut data = vec![0; len as usize];
        let n = file.read(&mut data).map_err(status)?;
        if n == 0 {
            return Err(StatusCode::Eof);
        }
        data.truncate(n);
        Ok(Data { id, data })
    }

    async fn write(
        &mut self,
        id: u32,
        handle: SftpHandle,
        offset: u64,
        data: Vec<u8>,
    ) -> Result<Status, StatusCode> {
        let file = self
            .open
            .get_mut(&key(&handle))
            .ok_or(StatusCode::Failure)?;
        let written = file
            .seek(SeekFrom::Start(offset))
            .and_then(|_| file.write_all(&data));
        done(id, written)
    }

    async fn opendir(&mut self, id: u32, path: SftpString) -> Result<Handle, StatusCode> {
        let mut files = Vec::new();
        for entry in fs::read_dir(self.path(&path)).map_err(status)? {
            let entry = entry.map_err(status)?;
            let meta = entry.metadata().map_err(status)?;
            files.push(File::new(
                entry.file_name().to_string_lossy().into_owned(),
                FileAttributes::from(&meta),
            ));
        }
        let name = path.clone();
        self.listing.insert(name.clone(), Some(files));
        Ok(Handle {
            id,
            handle: name.into(),
        })
    }

    async fn readdir(&mut self, id: u32, handle: SftpHandle) -> Result<Name, StatusCode> {
        match self.listing.get_mut(&key(&handle)).and_then(Option::take) {
            Some(files) => Ok(Name { id, files }),
            None => Err(StatusCode::Eof),
        }
    }

    async fn stat(&mut self, id: u32, path: SftpString) -> Result<Attrs, StatusCode> {
        self.attrs(id, &path)
    }

    async fn lstat(&mut self, id: u32, path: SftpString) -> Result<Attrs, StatusCode> {
        self.attrs(id, &path)
    }

    async fn mkdir(
        &mut self,
        id: u32,
        path: SftpString,
        _: FileAttributes,
    ) -> Result<Status, StatusCode> {
        done(id, fs::create_dir(self.path(&path)))
    }

    async fn remove(&mut self, id: u32, filename: SftpString) -> Result<Status, StatusCode> {
        done(id, fs::remove_file(self.path(&filename)))
    }

    async fn rename(
        &mut self,
        id: u32,
        oldpath: SftpString,
        newpath: SftpString,
    ) -> Result<Status, StatusCode> {
        // Like SFTP v3: never over an existing file.
        if self.path(&newpath).exists() {
            return Err(StatusCode::Failure);
        }
        done(id, fs::rename(self.path(&oldpath), self.path(&newpath)))
    }

    async fn setstat(
        &mut self,
        id: u32,
        _: SftpString,
        _: FileAttributes,
    ) -> Result<Status, StatusCode> {
        done(id, Ok(()))
    }
}

struct Ssh {
    root: PathBuf,
    channel: Option<Channel<Msg>>,
}

impl russh::server::Handler for Ssh {
    type Error = russh::Error;

    async fn auth_password(&mut self, _: &str, password: &str) -> Result<Auth, Self::Error> {
        Ok(if password == "secret" {
            Auth::Accept
        } else {
            Auth::reject()
        })
    }

    async fn channel_open_session(
        &mut self,
        channel: Channel<Msg>,
        reply: ChannelOpenHandle,
        _: &mut Session,
    ) -> Result<(), Self::Error> {
        self.channel = Some(channel);
        reply.accept().await;
        Ok(())
    }

    async fn subsystem_request(
        &mut self,
        id: ChannelId,
        _: &str,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        session.channel_success(id)?;
        let files = Files {
            root: self.root.clone(),
            open: HashMap::new(),
            listing: HashMap::new(),
        };
        if let Some(channel) = self.channel.take() {
            russh_sftp::server::run(channel.into_stream(), files).await;
        }
        Ok(())
    }
}

/// Serves `root` on a free port and returns it.
fn serve(root: PathBuf, host_key: &Path) -> u16 {
    let config = Arc::new(russh::server::Config {
        keys: vec![russh::keys::load_secret_key(host_key, None).unwrap()],
        auth_rejection_time: std::time::Duration::ZERO,
        ..Default::default()
    });
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let listener = tokio::net::TcpListener::from_std(listener).unwrap();
            while let Ok((stream, _)) = listener.accept().await {
                let handler = Ssh {
                    root: root.clone(),
                    channel: None,
                };
                let config = config.clone();
                tokio::spawn(async move {
                    if let Ok(session) = russh::server::run_stream(config, stream, handler).await {
                        let _ = session.await;
                    }
                });
            }
        });
    });
    port
}

#[test]
fn files_and_folders_over_sftp() {
    let dir = std::env::temp_dir().join(format!("hoppin-sftp-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("server/in")).unwrap();
    fs::create_dir_all(dir.join("work/send")).unwrap();
    fs::write(dir.join("server/in/a.csv"), "a\n1\n").unwrap();
    fs::write(dir.join("server/in/b.csv"), "a\n2\n").unwrap();
    fs::write(dir.join("work/send/up.csv"), "a\n3\n").unwrap();
    let host_key = dir.join("host_key");
    let made = Command::new("ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", "", "-f"])
        .arg(&host_key)
        .status()
        .unwrap();
    assert!(made.success());
    let port = serve(dir.join("server"), &host_key);
    let public = fs::read_to_string(dir.join("host_key.pub")).unwrap();
    fs::write(
        dir.join("known_hosts"),
        format!("[127.0.0.1]:{port} {public}"),
    )
    .unwrap();

    let child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "sftp_stand_in::client", "--nocapture"])
        .env("SFTP_STAND_IN", format!("{port}"))
        .env("SFTP_STAND_IN_DIR", &dir)
        .env("HOPPIN_SFTP_KNOWN_HOSTS", dir.join("known_hosts"))
        .env_remove("HOPPIN_SFTP_PASSWORD")
        .env_remove("HOPPIN_SFTP_KEY")
        .env("HOME", &dir)
        .output()
        .unwrap();
    assert!(
        child.status.success(),
        "{}{}",
        String::from_utf8_lossy(&child.stdout),
        String::from_utf8_lossy(&child.stderr)
    );
    assert!(String::from_utf8_lossy(&child.stdout).contains("1 passed"));
    assert_eq!(
        fs::read_to_string(dir.join("server/out/new/up.csv")).unwrap(),
        "a\n3\n"
    );
    fs::remove_dir_all(&dir).unwrap();
}

/// The client side; does nothing unless the test above started it.
#[test]
fn client() {
    let (Ok(port), Ok(dir)) = (
        std::env::var("SFTP_STAND_IN"),
        std::env::var("SFTP_STAND_IN_DIR"),
    ) else {
        return;
    };
    let work = Path::new(&dir).join("work");
    let workflow = |text: String| {
        let definition = parse(&text).unwrap_or_else(|e| panic!("{text}: {e}"));
        let options = RunOptions {
            base_dir: work.clone(),
            ..RunOptions::default()
        };
        let result = run(&definition, &options).unwrap_or_else(|e| panic!("{text}: {e}"));
        (result.ok, result.actions[0].message.clone())
    };
    let transfer = |ty: &str, remote: &str, local: &str, extra: &str| {
        workflow(format!(
            "[parameters]\nSFTP_PASSWORD = \"secret\"\n\
             [[actions]]\nname = \"t\"\ntype = \"{ty}\"\nhost = \"127.0.0.1\"\nport = \"{port}\"\n\
             user = \"etl\"\npassword = \"${{SFTP_PASSWORD}}\"\nremote = \"{remote}\"\n\
             local = \"{local}\"\n{extra}"
        ))
    };
    let (ok, m) = transfer(
        "sftp-get",
        "/in",
        "got",
        "pattern = \".*\\\\.csv\"\ncreate-target = true\npreserve-time = true\n",
    );
    assert!(ok && m.contains("2 files"), "{m}");
    assert_eq!(
        fs::read_to_string(work.join("got/b.csv")).unwrap(),
        "a\n2\n"
    );
    let (ok, m) = transfer(
        "sftp-get",
        "/in",
        "got",
        "pattern = \"none\"\nfail-if-empty = true\n",
    );
    assert!(!ok && m.contains("no SFTP files matched"), "{m}");
    let (ok, m) = transfer("sftp-get", "/missing", "got", "");
    assert!(!ok, "{m}");
    let (ok, m) = transfer("sftp-get", "/in", "send/up.csv", "");
    assert!(!ok && m.contains("not a folder"), "{m}");

    let (ok, m) = transfer(
        "sftp-put",
        "/sent/today",
        "send",
        "create-target = true\npreserve-time = true\n",
    );
    assert!(ok && m.contains("1 files"), "{m}");
    let (ok, m) = transfer("sftp-put", "/nowhere", "send", "");
    assert!(!ok, "{m}");
    let (ok, m) = transfer(
        "sftp-put",
        "/sent",
        "send",
        "pattern = \"none\"\nfail-if-empty = true\n",
    );
    assert!(!ok && m.contains("no local files matched"), "{m}");

    // Single files as the input and output of a pipeline.
    let url = |path: &str| format!("sftp://etl:secret@127.0.0.1:{port}{path}");
    let pipeline = |from: String, to: String| {
        let text = format!(
            "[[steps]]\nname = \"in\"\ntype = \"csv-input\"\nfile = \"{from}\"\n\
             [[steps]]\nname = \"out\"\ntype = \"csv-output\"\nfile = \"{to}\"\n\
             [[hops]]\nfrom = \"in\"\nto = \"out\"\n"
        );
        fs::write(work.join("p.toml"), text).unwrap();
        workflow("[[actions]]\nname = \"p\"\ntype = \"pipeline\"\nfile = \"p.toml\"\n".into())
    };
    for _ in 0..2 {
        // The second run replaces the file already there.
        let (ok, m) = pipeline(url("/in/a.csv"), url("/out/new/up.csv"));
        assert!(ok, "{m}");
    }
    let (ok, m) = pipeline(url("/sent/today/up.csv"), url("/out/new/up.csv"));
    assert!(ok, "{m}");
    let (ok, m) = pipeline(url("/in/none.csv"), "x.csv".into());
    assert!(!ok && m.contains("does not exist"), "{m}");
    let wrong = format!("sftp://etl:bad@127.0.0.1:{port}/in/a.csv");
    let (ok, m) = pipeline(wrong, "x.csv".into());
    assert!(!ok && m.contains("refused"), "{m}");
    let other = format!("sftp://etl:secret@localhost:{port}/in/a.csv");
    let (ok, m) = pipeline(other, "x.csv".into());
    assert!(!ok && m.contains("host key is not known"), "{m}");
}
