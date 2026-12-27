//! Files on an SFTP server: `sftp://user@host[:port]/path`.
//!
//! The server's host key must be in `~/.ssh/known_hosts` (or the file in
//! `HOPPIN_SFTP_KNOWN_HOSTS`); an unknown key stops the transfer with its
//! fingerprint, a changed key always stops it. Sign-in: the password in the
//! URL or `HOPPIN_SFTP_PASSWORD`, else the private key in
//! `HOPPIN_SFTP_KEY` (passphrase `HOPPIN_SFTP_KEY_PASSPHRASE`), else
//! `~/.ssh/id_ed25519`, `id_ecdsa` or `id_rsa`.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use russh::client;
use russh::keys::{HashAlg, PrivateKeyWithHashAlg, PublicKeyOrCertificate};
use russh_sftp::client::SftpSession;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// Where a file is on an SFTP server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SftpFile {
    pub user: String,
    pub password: Option<String>,
    pub host: String,
    pub port: u16,
    /// Absolute (`/data/x.csv`) or relative to the home folder (`x.csv`,
    /// written `/~/x.csv` in the URL).
    pub path: String,
}

impl SftpFile {
    pub fn parse(s: &str) -> Option<Result<SftpFile, String>> {
        let rest = s.strip_prefix("sftp://")?;
        let bad = || {
            format!(
                "`{}` is not a file on an SFTP server; write sftp://user@host/folder/file.csv (or sftp://user@host:2222/~/file.csv for a file in the home folder)",
                redact(s)
            )
        };
        Some((|| {
            let (auth_host, path) = rest.split_once('/').ok_or_else(bad)?;
            let (auth, hostport) = auth_host.rsplit_once('@').ok_or_else(bad)?;
            let (user, password) = match auth.split_once(':') {
                Some((u, p)) => (u, Some(decode(p))),
                None => (auth, None),
            };
            let (host, port) = match hostport.rsplit_once(':') {
                Some((h, p)) => (h, p.parse::<u16>().map_err(|_| bad())?),
                None => (hostport, 22),
            };
            if user.is_empty() || host.is_empty() || path.is_empty() || path.ends_with('/') {
                return Err(bad());
            }
            let path = match path.strip_prefix("~/") {
                Some(p) => decode(p),
                None => format!("/{}", decode(path)),
            };
            Ok(SftpFile {
                user: decode(user),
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

    pub fn download(&self, to: &Path) -> Result<(), String> {
        rt()?.block_on(async {
            let sftp = self.connect().await?;
            let mut f = sftp
                .open(self.path.as_str())
                .await
                .map_err(|e| self.file_err(e))?;
            let mut out =
                std::fs::File::create(to).map_err(|e| format!("{}: {e}", to.display()))?;
            let mut buf = vec![0u8; 256 * 1024];
            loop {
                let n = f.read(&mut buf).await.map_err(|e| self.err(e))?;
                if n == 0 {
                    break;
                }
                std::io::Write::write_all(&mut out, &buf[..n])
                    .map_err(|e| format!("{}: {e}", to.display()))?;
            }
            Ok(())
        })
    }

    /// Writes under a temporary name, then renames it over the target, so
    /// a broken transfer never leaves half a file in its place.
    pub fn upload(&self, from: &Path) -> Result<(), String> {
        rt()?.block_on(async {
            let sftp = self.connect().await?;
            // Create missing folders on the way, like `mkdir -p`.
            if let Some((dir, _)) = self.path.rsplit_once('/') {
                let mut at = String::new();
                for part in dir.split('/') {
                    if !at.is_empty() || dir.starts_with('/') {
                        at.push('/');
                    }
                    at.push_str(part);
                    if !part.is_empty() && sftp.metadata(at.as_str()).await.is_err() {
                        let _ = sftp.create_dir(at.as_str()).await;
                    }
                }
            }
            // Not to be guessed by others who can write to the folder.
            let temp = format!(
                "{}.hoppin-{}-{:016x}.tmp",
                self.path,
                std::process::id(),
                fastrand::u64(..)
            );
            let mut f = sftp
                .create(temp.as_str())
                .await
                .map_err(|e| self.file_err(e))?;
            let mut file =
                std::fs::File::open(from).map_err(|e| format!("{}: {e}", from.display()))?;
            let mut buf = vec![0u8; 256 * 1024];
            let copied = async {
                loop {
                    let n = file
                        .read(&mut buf)
                        .map_err(|e| format!("{}: {e}", from.display()))?;
                    if n == 0 {
                        break;
                    }
                    f.write_all(&buf[..n]).await.map_err(|e| self.err(e))?;
                }
                f.shutdown().await.map_err(|e| self.err(e))
            }
            .await;
            if let Err(e) = copied {
                let _ = sftp.remove_file(temp.as_str()).await;
                return Err(e);
            }
            if sftp
                .rename(temp.as_str(), self.path.as_str())
                .await
                .is_err()
            {
                // SFTP v3 servers refuse to rename over an existing file.
                let _ = sftp.remove_file(self.path.as_str()).await;
                if let Err(e) = sftp.rename(temp.as_str(), self.path.as_str()).await {
                    let _ = sftp.remove_file(temp.as_str()).await;
                    return Err(self.err(e));
                }
            }
            Ok(())
        })
    }

    async fn connect(&self) -> Result<SftpSession, String> {
        let config = Arc::new(client::Config::default());
        let refused = Arc::new(Mutex::new(None));
        let handler = HostCheck {
            host: self.host.clone(),
            port: self.port,
            known_hosts: known_hosts_file(),
            refused: refused.clone(),
        };
        let mut session =
            match client::connect(config, (self.host.as_str(), self.port), handler).await {
                Ok(s) => s,
                Err(e) => {
                    return Err(match refused.lock().expect("lock").take() {
                        Some(why) => format!("{self}: {why}"),
                        None => self.err(e),
                    });
                }
            };
        let password = self
            .password
            .clone()
            .or_else(|| std::env::var("HOPPIN_SFTP_PASSWORD").ok());
        let mut tried = Vec::new();
        let mut ok = false;
        if let Some(p) = password {
            tried.push("password".to_string());
            ok = session
                .authenticate_password(&self.user, p)
                .await
                .map_err(|e| self.err(e))?
                .success();
        }
        if !ok {
            for key in key_files() {
                if !key.exists() {
                    continue;
                }
                let pass = std::env::var("HOPPIN_SFTP_KEY_PASSPHRASE").ok();
                let k = russh::keys::load_secret_key(&key, pass.as_deref())
                    .map_err(|e| format!("{}: {e}", key.display()))?;
                tried.push(key.display().to_string());
                let hash = if k.algorithm().is_rsa() {
                    session
                        .best_supported_rsa_hash()
                        .await
                        .ok()
                        .flatten()
                        .flatten()
                        .or(Some(HashAlg::Sha256))
                } else {
                    None
                };
                ok = session
                    .authenticate_publickey(
                        &self.user,
                        PrivateKeyWithHashAlg::new(Arc::new(k), hash),
                    )
                    .await
                    .map_err(|e| self.err(e))?
                    .success();
                if ok {
                    break;
                }
            }
        }
        if !ok {
            return Err(if tried.is_empty() {
                format!(
                    "{self}: no way to sign in; put the password in HOPPIN_SFTP_PASSWORD or a private key in HOPPIN_SFTP_KEY"
                )
            } else {
                format!(
                    "{self}: sign-in as `{}` refused (tried {})",
                    self.user,
                    tried.join(", ")
                )
            });
        }
        let channel = session
            .channel_open_session()
            .await
            .map_err(|e| self.err(e))?;
        channel
            .request_subsystem(true, "sftp")
            .await
            .map_err(|e| self.err(e))?;
        SftpSession::new(channel.into_stream())
            .await
            .map_err(|e| self.err(e))
    }

    fn err(&self, e: impl std::fmt::Display) -> String {
        format!("{self}: {e}")
    }

    fn file_err(&self, e: russh_sftp::client::error::Error) -> String {
        let text = e.to_string();
        if text.contains("No such file") || text.contains("NoSuchFile") {
            format!("{self} does not exist")
        } else if text.contains("Permission denied") || text.contains("PermissionDenied") {
            format!("{self}: permission denied for `{}`", self.user)
        } else {
            self.err(text)
        }
    }
}

impl std::fmt::Display for SftpFile {
    /// The URL without the password.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let port = if self.port == 22 {
            String::new()
        } else {
            format!(":{}", self.port)
        };
        let path = match self.path.strip_prefix('/') {
            Some(p) => p.to_string(),
            None => format!("~/{}", self.path),
        };
        write!(f, "sftp://{}@{}{port}/{path}", self.user, self.host)
    }
}

/// `sftp://user:secret@host/x` → `sftp://user@host/x`, for messages.
pub(crate) fn redact(s: &str) -> String {
    match (s.find("://"), s.rfind('@')) {
        (Some(i), Some(at)) if at > i => {
            let auth = &s[i + 3..at];
            let user = auth.split(':').next().unwrap_or("");
            format!("{}{user}{}", &s[..i + 3], &s[at..])
        }
        _ => s.to_string(),
    }
}

pub(crate) fn decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3])
            && let Ok(b) = u8::from_str_radix(hex, 16)
        {
            out.push(b);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn rt() -> Result<tokio::runtime::Runtime, String> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

fn known_hosts_file() -> Option<PathBuf> {
    std::env::var_os("HOPPIN_SFTP_KNOWN_HOSTS")
        .map(PathBuf::from)
        .or_else(|| home().map(|h| h.join(".ssh").join("known_hosts")))
}

fn key_files() -> Vec<PathBuf> {
    if let Some(k) = std::env::var_os("HOPPIN_SFTP_KEY") {
        return vec![PathBuf::from(k)];
    }
    let Some(h) = home() else { return Vec::new() };
    ["id_ed25519", "id_ecdsa", "id_rsa"]
        .iter()
        .map(|n| h.join(".ssh").join(n))
        .collect()
}

/// Accepts the server only if its key is in known_hosts.
struct HostCheck {
    host: String,
    port: u16,
    known_hosts: Option<PathBuf>,
    /// Why the key was refused, for the message.
    refused: Arc<Mutex<Option<String>>>,
}

impl client::Handler for HostCheck {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        let PublicKeyOrCertificate::PublicKey { key, .. } = key else {
            *self.refused.lock().expect("lock") =
                Some("the server offers a host certificate; Hoppin checks plain host keys in known_hosts".into());
            return Ok(false);
        };
        let fingerprint = key.fingerprint(HashAlg::Sha256);
        let scan = if self.port == 22 {
            format!("ssh-keyscan {}", self.host)
        } else {
            format!("ssh-keyscan -p {} {}", self.port, self.host)
        };
        let file = self
            .known_hosts
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "~/.ssh/known_hosts".into());
        let result = match &self.known_hosts {
            Some(p) if p.exists() => {
                russh::keys::check_known_hosts_path(&self.host, self.port, key, p)
            }
            _ => Ok(false),
        };
        let why = match result {
            Ok(true) => return Ok(true),
            Err(russh::keys::Error::KeyChanged { line }) => format!(
                "the host key ({fingerprint}) is not the one in {file} (line {line}); \
                 the server was replaced or someone is in between. Ask the server's \
                 administrator before changing {file}"
            ),
            _ => format!(
                "the host key is not known ({fingerprint}); check the fingerprint with the \
                 server's administrator, then add it: `{scan} >> {file}`"
            ),
        };
        *self.refused.lock().expect("lock") = Some(why);
        Ok(false)
    }
}

#[cfg(test)]
#[path = "../tests/unit/sftp_tests.rs"]
mod tests;

/// Direction of a directory transfer in a workflow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransferDirection {
    Get,
    Put,
}

/// Transfer matching regular files in one folder. Credentials are kept in
/// `server` and must not be included in status messages.
#[derive(Clone)]
pub struct Transfer {
    pub server: SftpFile,
    pub local: PathBuf,
    pub pattern: String,
    pub direction: TransferDirection,
    pub preserve_time: bool,
    pub create_target: bool,
    pub fail_if_empty: bool,
}

impl Transfer {
    /// Copy matching files; return their count. Downloaded files are staged
    /// and renamed only after their content and optional timestamp are ready.
    pub fn run(&self) -> Result<usize, String> {
        let pattern = regex::Regex::new(&format!(r"\A(?:{})\z", self.pattern))
            .map_err(|e| format!("invalid SFTP filename pattern: {e}"))?;
        rt()?.block_on(async {
            let session = self.server.connect().await?;
            match self.direction {
                TransferDirection::Get => self.get(&session, &pattern).await,
                TransferDirection::Put => self.put(&session, &pattern).await,
            }
        })
    }
    async fn get(&self, session: &SftpSession, pattern: &regex::Regex) -> Result<usize, String> {
        let list = session
            .read_dir(self.server.path.as_str())
            .await
            .map_err(|e| self.server.err(e))?;
        let mut files = Vec::new();
        for entry in list {
            if !entry.metadata().is_regular() {
                continue;
            }
            let name = entry.file_name();
            if !safe_filename(&name) {
                return Err("remote folder contains an unsafe filename".into());
            }
            if pattern.is_match(&name) {
                files.push((name, entry.metadata().mtime));
            }
        }
        files.sort_by(|a, b| a.0.cmp(&b.0));
        if files.is_empty() && self.fail_if_empty {
            return Err("no SFTP files matched".into());
        }
        if self.create_target {
            std::fs::create_dir_all(&self.local)
                .map_err(|e| format!("{}: {e}", self.local.display()))?;
        }
        if !files.is_empty() && !self.local.is_dir() {
            return Err(format!("{} is not a folder", self.local.display()));
        }
        for (name, modified) in &files {
            let path = remote_child(&self.server.path, name);
            let mut source = session
                .open(path.as_str())
                .await
                .map_err(|e| self.server.err(e))?;
            let target = self.local.join(name);
            let mut output = hoppin_core::output::OutputFile::create(&target)
                .map_err(|e| format!("{}: {e}", target.display()))?;
            let mut buffer = vec![0; 256 * 1024];
            loop {
                let count = source
                    .read(&mut buffer)
                    .await
                    .map_err(|e| self.server.err(e))?;
                if count == 0 {
                    break;
                }
                std::io::Write::write_all(&mut output, &buffer[..count])
                    .map_err(|e| format!("{}: {e}", target.display()))?;
            }
            if self.preserve_time {
                let modified = modified
                    .ok_or_else(|| format!("{name}: server did not provide a modification time"))?;
                output
                    .set_modified(
                        std::time::UNIX_EPOCH + std::time::Duration::from_secs(modified as u64),
                    )
                    .map_err(|e| format!("{}: {e}", target.display()))?;
            }
            output
                .commit()
                .map_err(|e| format!("{}: {e}", target.display()))?;
        }
        Ok(files.len())
    }
    async fn put(&self, session: &SftpSession, pattern: &regex::Regex) -> Result<usize, String> {
        let mut files = Vec::new();
        for item in
            std::fs::read_dir(&self.local).map_err(|e| format!("{}: {e}", self.local.display()))?
        {
            let item = item.map_err(|e| e.to_string())?;
            if !item.file_type().map_err(|e| e.to_string())?.is_file() {
                continue;
            }
            let name = item
                .file_name()
                .into_string()
                .map_err(|_| "local filename is not UTF-8".to_string())?;
            if !safe_filename(&name) {
                return Err("local folder contains an unsafe filename".into());
            }
            if pattern.is_match(&name) {
                files.push((name, item.path()));
            }
        }
        files.sort_by(|a, b| a.0.cmp(&b.0));
        if files.is_empty() && self.fail_if_empty {
            return Err("no local files matched".into());
        }
        if !files.is_empty() {
            if self.create_target {
                create_remote_dir(session, &self.server.path)
                    .await
                    .map_err(|e| self.server.err(e))?;
            } else if !session
                .metadata(self.server.path.as_str())
                .await
                .map_err(|e| self.server.err(e))?
                .is_dir()
            {
                return Err(format!("{} is not a remote folder", self.server));
            }
        }
        for (name, path) in &files {
            let dest = remote_child(&self.server.path, name);
            let temp = format!(
                "{dest}.hoppin-{}-{:016x}.tmp",
                std::process::id(),
                fastrand::u64(..)
            );
            let result = async {
                let mut source =
                    std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
                let mut target = session
                    .create(temp.as_str())
                    .await
                    .map_err(|e| self.server.err(e))?;
                let mut buffer = vec![0; 256 * 1024];
                loop {
                    let count = source
                        .read(&mut buffer)
                        .map_err(|e| format!("{}: {e}", path.display()))?;
                    if count == 0 {
                        break;
                    }
                    target
                        .write_all(&buffer[..count])
                        .await
                        .map_err(|e| self.server.err(e))?;
                }
                target.shutdown().await.map_err(|e| self.server.err(e))?;
                if self.preserve_time {
                    let metadata = source
                        .metadata()
                        .map_err(|e| format!("{}: {e}", path.display()))?;
                    let seconds = |t: std::time::SystemTime| -> Result<u32, String> {
                        u32::try_from(
                            t.duration_since(std::time::UNIX_EPOCH)
                                .map_err(|_| "file timestamp precedes 1970")?
                                .as_secs(),
                        )
                        .map_err(|_| "file timestamp is outside SFTP's supported range".into())
                    };
                    let mtime = seconds(metadata.modified().map_err(|e| e.to_string())?)?;
                    let atime = metadata
                        .accessed()
                        .ok()
                        .and_then(|v| seconds(v).ok())
                        .unwrap_or(mtime);
                    let attrs = russh_sftp::protocol::FileAttributes {
                        mtime: Some(mtime),
                        atime: Some(atime),
                        ..Default::default()
                    };
                    session
                        .set_metadata(temp.as_str(), attrs)
                        .await
                        .map_err(|e| self.server.err(e))?;
                }
                // Prefer the server's atomic replace extension. If it is not
                // supported, never remove an existing target to force a rename.
                if !session
                    .posix_rename(temp.as_str(), dest.as_str())
                    .await
                    .map_err(|e| self.server.err(e))?
                {
                    session
                        .rename(temp.as_str(), dest.as_str())
                        .await
                        .map_err(|e| self.server.err(e))?;
                }
                Ok::<(), String>(())
            }
            .await;
            if let Err(e) = result {
                let _ = session.remove_file(temp.as_str()).await;
                return Err(e);
            }
        }
        Ok(files.len())
    }
}

fn safe_filename(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\\', '\0'])
}
fn remote_child(dir: &str, name: &str) -> String {
    if dir == "/" {
        format!("/{name}")
    } else {
        format!("{}/{name}", dir.trim_end_matches('/'))
    }
}
async fn create_remote_dir(
    session: &SftpSession,
    dir: &str,
) -> Result<(), russh_sftp::client::error::Error> {
    let mut at = String::new();
    for part in dir.split('/').filter(|p| !p.is_empty()) {
        if !at.is_empty() || dir.starts_with('/') {
            at.push('/');
        }
        at.push_str(part);
        if session.metadata(at.as_str()).await.is_err() {
            session.create_dir(at.as_str()).await?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "../tests/unit/sftp_transfer_tests.rs"]
mod transfer_tests;
