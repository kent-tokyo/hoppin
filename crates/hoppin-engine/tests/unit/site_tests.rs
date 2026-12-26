use super::*;
use std::net::TcpListener;

// A certificate for `localhost`, valid 2026-01-01 to 2036-01-01, its key
// and the authority that signed it. Made for these tests only.
const CA: &[u8] = include_bytes!("../../src/testdata/site-ca.der");
const LEAF: &[u8] = include_bytes!("../../src/testdata/site-leaf.der");
const KEY: &[u8] = include_bytes!("../../src/testdata/site-leaf-key.der");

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
