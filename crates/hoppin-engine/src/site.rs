//! Checks that web sites answer as expected and that their TLS certificates
//! are not about to expire (the `check-site` workflow action).

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use rustls::client::WebPkiServerVerifier;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{CertificateError, DigitallySignedStruct, RootCertStore, SignatureScheme};
use ureq::http::Uri;

/// Days a certificate must have left unless the action says otherwise.
/// Automatic renewal usually happens about 30 days before the end, so fewer
/// than this means that it did not.
const CERT_DAYS: u32 = 14;
/// Sites checked at the same time.
const AT_ONCE: usize = 16;
const DAY: u64 = 86_400;

pub(crate) struct Expect {
    /// Statuses that are fine; none means any 2xx.
    pub status: Vec<u16>,
    pub cert_days: Option<u32>,
    pub timeout: Duration,
}

/// Checks every site. `Err` lists what is wrong, `Ok` what was found.
pub(crate) fn check(urls: &[String], expect: &Expect) -> Result<String, String> {
    let mut found = Vec::new();
    let mut problems = Vec::new();
    for some in urls.chunks(AT_ONCE) {
        let results: Vec<Result<String, String>> = std::thread::scope(|scope| {
            let running: Vec<_> = some
                .iter()
                .map(|url| scope.spawn(move || check_one(url, expect)))
                .collect();
            running
                .into_iter()
                .map(|h| {
                    h.join()
                        .unwrap_or_else(|_| Err("the site check crashed".into()))
                })
                .collect()
        });
        for r in results {
            match r {
                Ok(m) => found.push(m),
                Err(m) => problems.push(m),
            }
        }
    }
    if problems.is_empty() {
        Ok(found.join("; "))
    } else {
        Err(problems.join("; "))
    }
}

fn check_one(url: &str, expect: &Expect) -> Result<String, String> {
    let shown = crate::rest::redact(url);
    let uri: Uri = url
        .parse()
        .map_err(|_| format!("`{shown}` is not a URL; write it like https://example.com/"))?;
    let https = match uri.scheme_str() {
        Some("https") => true,
        Some("http") => false,
        _ => {
            return Err(format!("`{shown}` must start with https:// (or http://)"));
        }
    };
    if !https && expect.cert_days.is_some() {
        return Err(format!(
            "{shown} has no certificate to check; write https://, or remove `cert-days`"
        ));
    }
    let mut good = Vec::new();
    let mut bad = Vec::new();
    if https {
        let proxy = ureq::Proxy::try_from_env().filter(|p| !p.is_no_proxy(&uri));
        let roots = RootCertStore {
            roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
        };
        match certificate(&uri, proxy.as_ref(), roots, UnixTime::now(), expect.timeout) {
            Ok(end) => {
                let (ok, text) = judge(end, UnixTime::now(), expect.cert_days.unwrap_or(CERT_DAYS));
                if ok { &mut good } else { &mut bad }.push(text);
            }
            // The request would fail for the same reason.
            Err(e) => return Err(format!("{shown}: {e}")),
        }
    }
    match status(url, expect) {
        Ok(code) if fine(code, &expect.status) => good.insert(0, format!("HTTP {code}")),
        Ok(code) => bad.insert(
            0,
            if expect.status.is_empty() {
                format!("answered HTTP {code}")
            } else {
                let wanted: Vec<String> = expect.status.iter().map(u16::to_string).collect();
                format!("answered HTTP {code}, not {}", wanted.join(" or "))
            },
        ),
        Err(e) => bad.insert(0, e),
    }
    if bad.is_empty() {
        Ok(format!("{shown}: {}", good.join(", ")))
    } else {
        Err(format!("{shown}: {}", bad.join(", ")))
    }
}

fn fine(code: u16, wanted: &[u16]) -> bool {
    if wanted.is_empty() {
        (200..300).contains(&code)
    } else {
        wanted.contains(&code)
    }
}

/// The status a GET answers. Redirects are followed, unless a redirect is
/// what the caller expects.
fn status(url: &str, expect: &Expect) -> Result<u16, String> {
    let agent: ureq::Agent = crate::redirect::manual(ureq::Agent::config_builder())
        .timeout_global(Some(expect.timeout))
        .http_status_as_error(false)
        .build()
        .into();
    let get = |at: &str| {
        agent
            .get(at)
            .header("User-Agent", concat!("hoppin/", env!("CARGO_PKG_VERSION")))
            // Some sites (crates.io) answer 404 unless a page is asked for.
            .header("Accept", "text/html,application/xhtml+xml,*/*;q=0.8")
            .call()
    };
    let sent = if expect.status.iter().any(|s| (300..400).contains(s)) {
        get(url)
    } else {
        crate::redirect::follow(url, "GET", |at, _, _| get(at))
    };
    sent.map(|r| r.status().as_u16()).map_err(|e| {
        format!(
            "could not be reached ({})",
            match e {
                ureq::Error::Timeout(_) => "timed out".to_string(),
                ureq::Error::HostNotFound => "host not found".to_string(),
                ureq::Error::Io(e) => e.kind().to_string(),
                other => crate::rest::redact(&other.to_string()),
            }
        )
    })
}

/// Whether a certificate that ends at `end` has `days` left, and the words.
fn judge(end: UnixTime, now: UnixTime, days: u32) -> (bool, String) {
    let left = end.as_secs().saturating_sub(now.as_secs()) / DAY;
    let text = format!(
        "{} on {} ({left} {} left)",
        if left < u64::from(days) {
            "the certificate expires"
        } else {
            "certificate valid, ends"
        },
        date(end),
        if left == 1 { "day" } else { "days" },
    );
    (left >= u64::from(days), text)
}

fn date(t: UnixTime) -> String {
    i64::try_from(t.as_secs())
        .ok()
        .and_then(|s| chrono::DateTime::from_timestamp(s, 0))
        .map_or_else(
            || "an unknown date".into(),
            |d| d.format("%Y-%m-%d").to_string(),
        )
}

/// Connects, has the certificate verified as for any request, and returns
/// when it ends.
fn certificate(
    uri: &Uri,
    proxy: Option<&ureq::Proxy>,
    roots: RootCertStore,
    now: UnixTime,
    timeout: Duration,
) -> Result<UnixTime, String> {
    let host = uri.host().ok_or("the URL has no host")?;
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    let port = uri.port_u16().unwrap_or(443);
    let name = ServerName::try_from(bare.to_string())
        .map_err(|_| format!("`{bare}` is not a host name"))?;
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let inner = WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider.clone())
        .build()
        .map_err(|e| format!("cannot check certificates: {e}"))?;
    let seen = Arc::new(Seen {
        inner,
        now,
        end: Mutex::new(None),
        error: Mutex::new(None),
    });
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| format!("cannot start TLS: {e}"))?
        // Not less safe: `Seen` passes on the usual verifier's answer.
        .dangerous()
        .with_custom_certificate_verifier(seen.clone())
        .with_no_client_auth();
    let mut tls = rustls::ClientConnection::new(Arc::new(config), name)
        .map_err(|e| format!("cannot start TLS: {e}"))?;
    let unreachable = |e: std::io::Error| {
        format!(
            "could not be reached ({})",
            match e.kind() {
                // A socket's read timeout is `WouldBlock` on Unix.
                std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut =>
                    "timed out".to_string(),
                std::io::ErrorKind::Other => e.to_string(),
                kind => kind.to_string(),
            }
        )
    };
    let mut socket = match proxy {
        None => connect(bare, port, timeout).map_err(unreachable)?,
        Some(p) => tunnel(p, host, port, timeout)?,
    };
    let done = tls.complete_io(&mut socket);
    if let Some(e) = seen.error.lock().unwrap_or_else(|e| e.into_inner()).take() {
        return Err(reason(&e, bare));
    }
    done.map_err(
        |e| match e.get_ref().and_then(|e| e.downcast_ref::<rustls::Error>()) {
            Some(e) => format!("no TLS connection ({e})"),
            None => unreachable(e),
        },
    )?;
    let end = *seen.end.lock().unwrap_or_else(|e| e.into_inner());
    end.ok_or_else(|| "the certificate's end date could not be read".into())
}

/// Why a certificate was refused, in words.
fn reason(e: &rustls::Error, host: &str) -> String {
    match e {
        rustls::Error::InvalidCertificate(CertificateError::ExpiredContext {
            not_after, ..
        }) => format!("the certificate expired on {}", date(*not_after)),
        rustls::Error::InvalidCertificate(CertificateError::NotValidYetContext {
            not_before,
            ..
        }) => format!("the certificate is not valid before {}", date(*not_before)),
        rustls::Error::InvalidCertificate(
            CertificateError::NotValidForName | CertificateError::NotValidForNameContext { .. },
        ) => format!("the certificate is not for {host}"),
        rustls::Error::InvalidCertificate(CertificateError::UnknownIssuer) => {
            "the certificate is not from a trusted authority (self-signed, or the server does not send the intermediate certificate)".into()
        }
        e => format!("the certificate cannot be trusted ({e})"),
    }
}

fn connect(host: &str, port: u16, timeout: Duration) -> std::io::Result<TcpStream> {
    let mut last = std::io::Error::new(std::io::ErrorKind::NotFound, "host not found");
    let addresses = (host, port)
        .to_socket_addrs()
        .map_err(|_| std::io::Error::other("host not found"))?;
    for a in addresses {
        match TcpStream::connect_timeout(&a, timeout) {
            Ok(s) => {
                s.set_read_timeout(Some(timeout))?;
                s.set_write_timeout(Some(timeout))?;
                return Ok(s);
            }
            Err(e) => last = e,
        }
    }
    Err(last)
}

/// A connection to `host` through an HTTP proxy (`CONNECT`).
fn tunnel(
    proxy: &ureq::Proxy,
    host: &str,
    port: u16,
    timeout: Duration,
) -> Result<TcpStream, String> {
    if proxy.protocol() != ureq::ProxyProtocol::Http {
        return Err("the certificate can be checked only through an http:// proxy".into());
    }
    let failed = |e: std::io::Error| format!("the proxy could not be reached ({})", e.kind());
    let mut socket = connect(proxy.host(), proxy.port(), timeout).map_err(failed)?;
    let mut request = format!("CONNECT {host}:{port} HTTP/1.1\r\nHost: {host}:{port}\r\n");
    if let Some(user) = proxy.username() {
        let login = format!("{user}:{}", proxy.password().unwrap_or(""));
        let login = base64::engine::general_purpose::STANDARD.encode(login);
        request.push_str(&format!("Proxy-Authorization: Basic {login}\r\n"));
    }
    request.push_str("\r\n");
    socket.write_all(request.as_bytes()).map_err(failed)?;
    // Byte by byte: what follows the empty line belongs to TLS.
    let mut head = Vec::new();
    let mut byte = [0];
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() > 16_384 {
            return Err("the proxy's answer is too long".into());
        }
        socket.read_exact(&mut byte).map_err(failed)?;
        head.push(byte[0]);
    }
    let head = String::from_utf8_lossy(&head);
    let code = head.split_whitespace().nth(1).unwrap_or("");
    if code.len() == 3 && code.starts_with('2') {
        Ok(socket)
    } else {
        Err(format!("the proxy refused the connection (HTTP {code})"))
    }
}

/// The usual verifier, noting what it said and when the certificate ends.
#[derive(Debug)]
struct Seen {
    inner: Arc<WebPkiServerVerifier>,
    now: UnixTime,
    end: Mutex<Option<UnixTime>>,
    error: Mutex<Option<rustls::Error>>,
}

impl ServerCertVerifier for Seen {
    fn verify_server_cert(
        &self,
        certificate: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        name: &ServerName<'_>,
        ocsp: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        // Asked about the far future, the verifier refuses the certificate
        // and says when it ends, so nothing here has to parse it.
        let future = UnixTime::since_unix_epoch(Duration::from_secs(u64::from(u32::MAX) * 1_000));
        if let Err(rustls::Error::InvalidCertificate(CertificateError::ExpiredContext {
            not_after,
            ..
        })) = self
            .inner
            .verify_server_cert(certificate, intermediates, name, ocsp, future)
        {
            *self.end.lock().unwrap_or_else(|e| e.into_inner()) = Some(not_after);
        }
        let answer =
            self.inner
                .verify_server_cert(certificate, intermediates, name, ocsp, self.now);
        if let Err(e) = &answer {
            *self.error.lock().unwrap_or_else(|e| e.into_inner()) = Some(e.clone());
        }
        answer
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signed: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.inner
            .verify_tls12_signature(message, certificate, signed)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signed: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.inner
            .verify_tls13_signature(message, certificate, signed)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.inner.supported_verify_schemes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    // A certificate for `localhost`, valid 2026-01-01 to 2036-01-01, its key
    // and the authority that signed it. Made for these tests only.
    const CA: &[u8] = include_bytes!("testdata/site-ca.der");
    const LEAF: &[u8] = include_bytes!("testdata/site-leaf.der");
    const KEY: &[u8] = include_bytes!("testdata/site-leaf-key.der");

    fn at(day: &str) -> UnixTime {
        let t = chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d")
            .unwrap()
            .and_hms_opt(0, 0, 0)
            .unwrap()
            .and_utc()
            .timestamp();
        UnixTime::since_unix_epoch(Duration::from_secs(t as u64))
    }

    fn trusted() -> RootCertStore {
        let mut roots = RootCertStore::empty();
        roots.add(CertificateDer::from(CA)).unwrap();
        roots
    }

    /// Answers one TLS handshake.
    fn tls_server(mut socket: TcpStream) {
        let config = rustls::ServerConfig::builder_with_provider(Arc::new(
            rustls::crypto::aws_lc_rs::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![CertificateDer::from(LEAF)],
            rustls::pki_types::PrivatePkcs8KeyDer::from(KEY).into(),
        )
        .unwrap();
        let mut tls = rustls::ServerConnection::new(Arc::new(config)).unwrap();
        let _ = tls.complete_io(&mut socket);
    }

    /// What `certificate` says about a server on this computer on `day`.
    fn ask(host: &str, roots: RootCertStore, day: &str) -> Result<UnixTime, String> {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || tls_server(listener.accept().unwrap().0));
        let uri: Uri = format!("https://{host}:{port}/").parse().unwrap();
        let r = certificate(&uri, None, roots, at(day), Duration::from_secs(10));
        server.join().unwrap();
        r
    }

    #[test]
    fn reads_when_the_certificate_ends() {
        assert_eq!(
            ask("localhost", trusted(), "2035-12-22"),
            Ok(at("2036-01-01"))
        );
    }

    #[test]
    fn says_what_is_wrong_with_the_certificate() {
        assert_eq!(
            ask("localhost", trusted(), "2036-01-02").unwrap_err(),
            "the certificate expired on 2036-01-01"
        );
        assert_eq!(
            ask("127.0.0.1", trusted(), "2035-01-01").unwrap_err(),
            "the certificate is not for 127.0.0.1"
        );
        let e = ask(
            "localhost",
            RootCertStore {
                roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
            },
            "2035-01-01",
        )
        .unwrap_err();
        assert!(e.contains("not from a trusted authority"), "{e}");
    }

    #[test]
    fn goes_through_a_proxy() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let mut socket = listener.accept().unwrap().0;
            let mut head = Vec::new();
            let mut byte = [0];
            while !head.ends_with(b"\r\n\r\n") {
                socket.read_exact(&mut byte).unwrap();
                head.push(byte[0]);
            }
            socket
                .write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
                .unwrap();
            tls_server(socket);
            String::from_utf8(head).unwrap()
        });
        let proxy = ureq::Proxy::new(&format!("http://me:pw@127.0.0.1:{port}")).unwrap();
        let end = certificate(
            &"https://localhost/x".parse().unwrap(),
            Some(&proxy),
            trusted(),
            at("2035-01-01"),
            Duration::from_secs(10),
        );
        let head = server.join().unwrap();
        assert_eq!(end, Ok(at("2036-01-01")));
        assert!(
            head.starts_with("CONNECT localhost:443 HTTP/1.1\r\n"),
            "{head}"
        );
        assert!(
            head.contains("Proxy-Authorization: Basic bWU6cHc=\r\n"),
            "{head}"
        );
    }

    #[test]
    fn a_server_without_tls_is_reported() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let mut socket = listener.accept().unwrap().0;
            let _ = socket.write_all(b"HTTP/1.1 400 Bad Request\r\n\r\n");
            // Closing with unread bytes would reset the connection, and
            // Windows then drops the answer.
            let _ = socket.shutdown(std::net::Shutdown::Write);
            let _ = std::io::copy(&mut socket, &mut std::io::sink());
        });
        let e = certificate(
            &format!("https://localhost:{port}/").parse().unwrap(),
            None,
            trusted(),
            at("2035-01-01"),
            Duration::from_secs(10),
        )
        .unwrap_err();
        server.join().unwrap();
        assert!(e.starts_with("no TLS connection ("), "{e}");
    }

    #[test]
    fn days_left() {
        let end = at("2036-01-01");
        assert_eq!(
            judge(end, at("2035-12-18"), 14),
            (
                true,
                "certificate valid, ends on 2036-01-01 (14 days left)".into()
            )
        );
        assert_eq!(
            judge(end, at("2035-12-31"), 14),
            (
                false,
                "the certificate expires on 2036-01-01 (1 day left)".into()
            )
        );
        assert!(judge(end, at("2035-12-31"), 0).0);
    }

    #[test]
    fn refuses_urls_it_cannot_check() {
        let expect = Expect {
            status: Vec::new(),
            cert_days: Some(30),
            timeout: Duration::from_secs(1),
        };
        let e = check(
            &["example.com".into(), "http://example.com/?k=1".into()],
            &expect,
        )
        .unwrap_err();
        assert!(e.contains("`example.com` must start with https://"), "{e}");
        assert!(e.contains("http://example.com/ has no certificate"), "{e}");
    }
}
