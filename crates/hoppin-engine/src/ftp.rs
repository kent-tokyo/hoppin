//! Files on an FTP server: `ftp://user@host/path`, or `ftps://` with TLS.
//!
//! Without a user the sign-in is anonymous; the password is the one in the
//! URL or `HOPPIN_FTP_PASSWORD`. `ftps://` starts TLS on port 21 (explicit),
//! or at once on port 990, and checks the server's certificate; a private
//! certificate authority is named in `HOPPIN_FTP_CA` (a PEM file). Plain
//! `ftp://` sends the password and the data unencrypted, and says so.

use std::io::Write;
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use suppaftp::rustls::pki_types::CertificateDer;
use suppaftp::rustls::pki_types::pem::PemObject;
use suppaftp::rustls::{ClientConfig, RootCertStore};
use suppaftp::types::FileType;
use suppaftp::{FtpError, FtpResult, FtpStream, ImplFtpStream, RustlsConnector, RustlsFtpStream,
    TlsStream};

use crate::sftp::{decode, redact};

const CONNECT: Duration = Duration::from_secs(30);
/// The longest wait for the server during a transfer.
const IDLE: Duration = Duration::from_secs(300);

/// Where a file is on an FTP server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FtpFile {
    pub tls: bool,
    pub user: Option<String>,
    pub password: Option<String>,
    pub host: String,
    pub port: u16,
    /// Absolute, or relative to the folder the sign-in starts in (written
    /// `/~/x.csv` in the URL).
    pub path: String,
}

impl FtpFile {
    pub fn parse(s: &str) -> Option<Result<FtpFile, String>> {
        let (tls, rest) = match s.strip_prefix("ftps://") {
            Some(r) => (true, r),
            None => (false, s.strip_prefix("ftp://")?),
        };
        let scheme = if tls { "ftps" } else { "ftp" };
        let bad = || {
            format!(
                "`{}` is not a file on an FTP server; write {scheme}://user@host/folder/file.csv",
                redact(s)
            )
        };
        Some((|| {
            let (auth_host, path) = rest.split_once('/').ok_or_else(bad)?;
            let (auth, hostport) = match auth_host.rsplit_once('@') {
                Some((a, h)) => (Some(a), h),
                None => (None, auth_host),
            };
            let (user, password) = match auth.map(|a| a.split_once(':').unwrap_or((a, "\0"))) {
                Some((u, p)) => (
                    Some(decode(u)),
                    (p != "\0").then(|| decode(p)),
                ),
                None => (None, None),
            };
            let (host, port) = match hostport.rsplit_once(':') {
                Some((h, p)) if !p.ends_with(']') => (h, p.parse::<u16>().map_err(|_| bad())?),
                _ => (hostport, 21),
            };
            if host.is_empty()
                || user.as_deref() == Some("")
                || path.is_empty()
                || path.ends_with('/')
            {
                return Err(bad());
            }
            let path = match path.strip_prefix("~/") {
                Some(p) => decode(p),
                None => format!("/{}", decode(path)),
            };
            // A line break would end the FTP command and start another.
            if [Some(&path), user.as_ref(), password.as_ref()]
                .into_iter()
                .flatten()
                .any(|v| v.contains(['\r', '\n', '\0']))
            {
                return Err(format!("`{}` contains a line break", redact(s)));
            }
            Ok(FtpFile {
                tls,
                user,
                password,
                host: host.trim_matches(['[', ']']).to_string(),
                port,
                path,
            })
        })())
    }

    pub fn file_name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }

    fn err(&self, e: impl std::fmt::Display) -> String {
        format!("{self}: {e}")
    }

    fn file_err(&self, e: FtpError) -> String {
        match &e {
            FtpError::UnexpectedResponse(r) if r.status.code() == 550 => format!(
                "{self}: the server refused the file (550): it does not exist, or the user may not access it"
            ),
            _ => self.err(e),
        }
    }

    fn credentials(&self) -> (String, String) {
        let password = self
            .password
            .clone()
            .or_else(|| std::env::var("HOPPIN_FTP_PASSWORD").ok());
        match &self.user {
            Some(u) => (u.clone(), password.unwrap_or_default()),
            None => ("anonymous".into(), "anonymous@".into()),
        }
    }

    fn open_tcp(&self) -> Result<TcpStream, String> {
        let addresses = (self.host.as_str(), self.port)
            .to_socket_addrs()
            .map_err(|e| self.err(format!("cannot find the server: {e}")))?;
        let mut last = None;
        for a in addresses {
            match TcpStream::connect_timeout(&a, CONNECT) {
                Ok(s) => {
                    s.set_read_timeout(Some(IDLE)).map_err(|e| self.err(e))?;
                    s.set_write_timeout(Some(IDLE)).map_err(|e| self.err(e))?;
                    return Ok(s);
                }
                Err(e) => last = Some(e),
            }
        }
        Err(self.err(match last {
            Some(e) => format!("cannot connect: {e}"),
            None => "cannot find the server".into(),
        }))
    }

    fn tls_config(&self) -> Result<Arc<ClientConfig>, String> {
        let mut roots = RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        if let Some(file) = std::env::var_os("HOPPIN_FTP_CA") {
            let bad = |e: &dyn std::fmt::Display| format!("HOPPIN_FTP_CA: {e}");
            for cert in CertificateDer::pem_file_iter(&file).map_err(|e| bad(&e))? {
                roots
                    .add(cert.map_err(|e| bad(&e))?)
                    .map_err(|e| bad(&e))?;
            }
        }
        let provider = Arc::new(suppaftp::rustls::crypto::aws_lc_rs::default_provider());
        Ok(Arc::new(
            ClientConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .map_err(|e| self.err(e))?
                .with_root_certificates(roots)
                .with_no_client_auth(),
        ))
    }

    /// Signs in and runs `transfer` in binary mode.
    fn session(&self, transfer: impl Transfer) -> Result<(), String> {
        if self.tls {
            let connector = RustlsConnector::from(self.tls_config()?);
            let secure = |e: FtpError| {
                self.err(format!(
                    "the TLS connection failed: {e} (a private certificate authority goes in HOPPIN_FTP_CA)"
                ))
            };
            let stream = if self.port == 990 {
                #[allow(deprecated)]
                RustlsFtpStream::connect_secure_implicit_with_stream(
                    self.open_tcp()?,
                    connector,
                    &self.host,
                )
                .map_err(secure)?
            } else {
                RustlsFtpStream::connect_with_stream(self.open_tcp()?)
                    .map_err(|e| self.err(e))?
                    .into_secure(connector, &self.host)
                    .map_err(secure)?
            };
            self.signed_in(stream, |s| transfer.run(self, s))
        } else {
            eprintln!(
                "warning: {self}: FTP is not encrypted, so the password and the data can be read on the way; use ftps:// or sftp:// where the server has it"
            );
            let stream =
                FtpStream::connect_with_stream(self.open_tcp()?).map_err(|e| self.err(e))?;
            self.signed_in(stream, |s| transfer.run(self, s))
        }
    }

    fn signed_in<T: TlsStream>(
        &self,
        stream: ImplFtpStream<T>,
        run: impl FnOnce(&mut ImplFtpStream<T>) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut stream = stream.passive_stream_builder(|address: SocketAddr| -> FtpResult<_> {
            let s = TcpStream::connect_timeout(&address, CONNECT)
                .map_err(FtpError::ConnectionError)?;
            s.set_read_timeout(Some(IDLE))
                .and_then(|()| s.set_write_timeout(Some(IDLE)))
                .map_err(FtpError::ConnectionError)?;
            Ok(s)
        });
        // Data goes to the server's own address, whatever it answers.
        stream.set_passive_nat_workaround(true);
        let (user, password) = self.credentials();
        stream.login(user.as_str(), password.as_str()).map_err(|e| {
            self.err(format!(
                "cannot sign in as `{user}`: {e}; set HOPPIN_FTP_PASSWORD"
            ))
        })?;
        stream
            .transfer_type(FileType::Binary)
            .map_err(|e| self.err(e))?;
        run(&mut stream)?;
        let _ = stream.quit();
        Ok(())
    }

    pub fn download(&self, to: &Path) -> Result<(), String> {
        self.session(Download(to))
    }

    /// Writes under a temporary name, then renames it over the target, so
    /// a broken transfer never leaves half a file in its place.
    pub fn upload(&self, from: &Path) -> Result<(), String> {
        self.session(Upload(from))
    }
}

/// What a session does, for both kinds of connection.
trait Transfer {
    fn run<T: TlsStream>(
        &self,
        file: &FtpFile,
        stream: &mut ImplFtpStream<T>,
    ) -> Result<(), String>;
}

struct Download<'a>(&'a Path);

impl Transfer for Download<'_> {
    fn run<T: TlsStream>(
        &self,
        file: &FtpFile,
        stream: &mut ImplFtpStream<T>,
    ) -> Result<(), String> {
        let local = |e: std::io::Error| format!("{}: {e}", self.0.display());
        // Not every server has SIZE.
        let size = stream.size(&file.path).ok().map(|s| s as u64);
        let mut out = std::fs::File::create(self.0).map_err(local)?;
        let copied = stream
            .retr(&file.path, |r| {
                let mut buf = vec![0u8; 256 * 1024];
                let mut total = 0_u64;
                loop {
                    let n = match r.read(&mut buf) {
                        Ok(n) => n,
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(e) => return Err(FtpError::ConnectionError(e)),
                    };
                    if n == 0 {
                        return Ok(total);
                    }
                    out.write_all(&buf[..n])
                        .map_err(FtpError::ConnectionError)?;
                    total += n as u64;
                }
            })
            .map_err(|e| file.file_err(e))?;
        match size {
            Some(size) if size != copied => Err(file.err(format!(
                "only {copied} of {size} bytes arrived; try again"
            ))),
            _ => Ok(()),
        }
    }
}

struct Upload<'a>(&'a Path);

impl Transfer for Upload<'_> {
    fn run<T: TlsStream>(
        &self,
        file: &FtpFile,
        stream: &mut ImplFtpStream<T>,
    ) -> Result<(), String> {
        let local = |e: std::io::Error| format!("{}: {e}", self.0.display());
        // Create missing folders on the way; those there refuse.
        if let Some((dir, _)) = file.path.rsplit_once('/') {
            let mut at = String::new();
            for part in dir.split('/') {
                if !at.is_empty() || dir.starts_with('/') {
                    at.push('/');
                }
                at.push_str(part);
                if !part.is_empty() {
                    let _ = stream.mkdir(&at);
                }
            }
        }
        let suffix = format!(".hoppin-{:016x}", fastrand::u64(..));
        let temp = format!("{}{suffix}.tmp", file.path);
        let mut source = std::fs::File::open(self.0).map_err(local)?;
        let size = source.metadata().map_err(local)?.len();
        let sent = stream
            .put_file(&temp, &mut source)
            .map_err(|e| file.file_err(e))
            .and_then(|_| match stream.size(&temp) {
                Ok(s) if s as u64 != size => Err(file.err(format!(
                    "the server holds {s} of {size} bytes; try again"
                ))),
                _ => Ok(()),
            });
        if let Err(e) = sent {
            let _ = stream.rm(&temp);
            return Err(e);
        }
        if stream.rename(&temp, &file.path).is_ok() {
            return Ok(());
        }
        // Some servers do not rename onto a file that is there: move it
        // aside, and back if the new one cannot take its place.
        let old = format!("{}{suffix}.old", file.path);
        let moved = stream.rename(&file.path, &old).is_ok();
        match stream.rename(&temp, &file.path) {
            Ok(()) => {
                if moved {
                    let _ = stream.rm(&old);
                }
                Ok(())
            }
            Err(e) => {
                if moved && stream.rename(&old, &file.path).is_err() {
                    return Err(file.err(format!(
                        "cannot put the file in place: {e}; the earlier file is now {old}"
                    )));
                }
                let _ = stream.rm(&temp);
                Err(file.err(format!("cannot put the file in place: {e}")))
            }
        }
    }
}

impl std::fmt::Display for FtpFile {
    /// The URL without the password.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let scheme = if self.tls { "ftps" } else { "ftp" };
        let user = self
            .user
            .as_ref()
            .map(|u| format!("{u}@"))
            .unwrap_or_default();
        let port = if self.port == 21 {
            String::new()
        } else {
            format!(":{}", self.port)
        };
        let path = match self.path.strip_prefix('/') {
            Some(p) => p.to_string(),
            None => format!("~/{}", self.path),
        };
        write!(f, "{scheme}://{user}{}{port}/{path}", self.host)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls() {
        let f = FtpFile::parse("ftps://u:p%40ss@host:990/in/売上.csv")
            .unwrap()
            .unwrap();
        assert_eq!(
            (f.tls, f.password.as_deref(), f.port, f.path.as_str()),
            (true, Some("p@ss"), 990, "/in/売上.csv")
        );
        assert_eq!(f.to_string(), "ftps://u@host:990/in/売上.csv");
        let f = FtpFile::parse("ftp://host/~/a.csv").unwrap().unwrap();
        assert_eq!((f.user.clone(), f.path.as_str()), (None, "a.csv"));
        for bad in [
            "ftp://host",
            "ftp://u:secret@host/dir/",
            "ftp://u:secret@host/a%0D%0ADELE%20x",
        ] {
            let e = FtpFile::parse(bad).unwrap().unwrap_err();
            assert!(!e.contains("secret"), "{e}");
        }
    }
}
