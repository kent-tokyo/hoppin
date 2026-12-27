//! A TCP connection, plain or TLS, for the protocols that are not HTTP.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(600);

pub(super) trait Stream: Read + Write + Send {}
impl<T: Read + Write + Send> Stream for T {}

pub(super) fn connect(host: &str, port: u16, tls: bool) -> Result<Box<dyn Stream>, String> {
    let fail = |e: std::io::Error| format!("{host}:{port} could not be reached ({})", e.kind());
    let address = std::net::ToSocketAddrs::to_socket_addrs(&(host, port))
        .map_err(fail)?
        .next()
        .ok_or_else(|| format!("{host}: host not found"))?;
    let tcp = TcpStream::connect_timeout(&address, Duration::from_secs(30)).map_err(fail)?;
    tcp.set_read_timeout(Some(TIMEOUT)).map_err(fail)?;
    tcp.set_write_timeout(Some(TIMEOUT)).map_err(fail)?;
    tcp.set_nodelay(true).map_err(fail)?;
    if !tls {
        return Ok(Box::new(tcp));
    }
    let roots = rustls::RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(|e| e.to_string())?
    .with_root_certificates(roots)
    .with_no_client_auth();
    let name = rustls::pki_types::ServerName::try_from(host.to_string())
        .map_err(|_| format!("`{host}` is not a host name"))?;
    let session =
        rustls::ClientConnection::new(Arc::new(config), name).map_err(|e| e.to_string())?;
    Ok(Box::new(rustls::StreamOwned::new(session, tcp)))
}

/// `user:password@host:port/rest` after a scheme.
pub(super) struct Address {
    pub(super) user: String,
    pub(super) password: String,
    pub(super) host: String,
    pub(super) port: u16,
    pub(super) path: String,
}

impl Address {
    pub(super) fn parse(rest: &str, port: u16) -> Result<Address, String> {
        // The password may hold `/` or `@`.
        let (login, rest) = rest.rsplit_once('@').unwrap_or(("", rest));
        let (user, password) = login.split_once(':').unwrap_or((login, ""));
        let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
        let (host, port) = match host.rsplit_once(':') {
            Some((h, p)) => (
                h,
                p.parse()
                    .map_err(|_| format!("`{p}` is not a port number"))?,
            ),
            None => (host, port),
        };
        let host = host.trim_start_matches('[').trim_end_matches(']');
        if host.is_empty() {
            return Err("the url needs a host".into());
        }
        Ok(Address {
            user: user.into(),
            password: password.into(),
            host: host.into(),
            port,
            path: path.trim_end_matches('/').into(),
        })
    }
}
