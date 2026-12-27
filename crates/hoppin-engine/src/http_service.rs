//! What the steps that talk to a service over HTTP (Elasticsearch, Trino)
//! share: the client, the URL with its sign-in, and errors.

use std::io::Read;
use std::time::Duration;

use base64::Engine;

/// The parts of `scheme://[user[:password]@]host[:port][/path]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ServiceUrl {
    pub scheme: String,
    pub host: String,
    pub user: Option<String>,
    pub password: Option<String>,
    /// Without the leading `/`; may be empty.
    pub path: String,
}

impl ServiceUrl {
    /// `None` when the form is wrong. The caller words the message, without
    /// repeating the url (it may hold a password).
    pub fn parse(url: &str) -> Option<ServiceUrl> {
        let (scheme, rest) = url.split_once("://")?;
        let scheme = scheme.to_ascii_lowercase();
        // In a web address a `/` in the password is written `%2F`; other
        // schemes may hold it as it is.
        let end = if scheme.starts_with("http") {
            rest.find('/').unwrap_or(rest.len())
        } else {
            rest.len()
        };
        let (auth, rest) = match rest[..end].rfind('@') {
            Some(at) => (Some(&rest[..at]), &rest[at + 1..]),
            None => (None, rest),
        };
        let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
        if host.is_empty() || host.contains(['?', '#']) || path.contains(['?', '#']) {
            return None;
        }
        let (user, password) = match auth {
            Some(a) => match a.split_once(':') {
                Some((u, p)) => (Some(crate::sftp::decode(u)), Some(crate::sftp::decode(p))),
                None => (Some(crate::sftp::decode(a)), None),
            },
            None => (None, None),
        };
        Some(ServiceUrl {
            scheme,
            host: host.to_string(),
            user,
            password,
            path: path.trim_end_matches('/').to_string(),
        })
    }
}

pub(crate) fn basic(user: &str, password: &str) -> String {
    format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(format!("{user}:{password}"))
    )
}

pub(crate) fn agent() -> ureq::Agent {
    crate::redirect::manual(ureq::Agent::config_builder())
        .timeout_connect(Some(Duration::from_secs(30)))
        .timeout_recv_response(Some(Duration::from_secs(600)))
        .http_status_as_error(false)
        .build()
        .into()
}

pub(crate) const USER_AGENT: &str = concat!("hoppin/", env!("CARGO_PKG_VERSION"));

/// The start of an error response, for messages.
pub(crate) fn text_of(reader: &mut impl Read) -> String {
    let mut text = Vec::new();
    // Best effort: the status is the error either way.
    let _ = reader.take(2048).read_to_end(&mut text);
    String::from_utf8_lossy(&text).trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_web_address_ends_its_sign_in_before_the_path() {
        let u = ServiceUrl::parse("http://host:9200/a@b").unwrap();
        assert_eq!(
            (u.user, u.host.as_str(), u.path.as_str()),
            (None, "host:9200", "a@b")
        );
        let u = ServiceUrl::parse("trino://me:p/w@host/hive").unwrap();
        assert_eq!(
            (u.password.as_deref(), u.host.as_str(), u.path.as_str()),
            (Some("p/w"), "host", "hive")
        );
    }
}
