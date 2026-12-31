//! The `mail` action: one plain or HTML message over SMTP (Hop's Mail).

use lettre::message::{Mailbox, header::ContentType};
use lettre::transport::smtp::authentication::Credentials;
use lettre::{Message, SmtpTransport, Transport};

/// How long one step of the conversation with the server may take.
const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MailSpec {
    pub server: String,
    /// Empty: 587 with `starttls`, 465 with `tls`, 25 with `none`.
    pub port: String,
    /// `starttls`, `tls` or `none`.
    pub security: String,
    pub user: Option<String>,
    pub password: Option<String>,
    pub from: String,
    pub from_name: Option<String>,
    /// Addresses separated by spaces, commas or semicolons.
    pub to: String,
    pub cc: Option<String>,
    pub bcc: Option<String>,
    pub reply_to: Option<String>,
    pub subject: String,
    pub body: String,
    pub html: bool,
    /// Add `Message date: ...` under the body.
    pub date: bool,
}

/// The settings, in the order they are written.
impl MailSpec {
    pub(super) fn texts(&mut self) -> [(&'static str, Option<&mut String>); 13] {
        [
            ("server", Some(&mut self.server)),
            ("port", Some(&mut self.port)),
            ("security", Some(&mut self.security)),
            ("user", self.user.as_mut()),
            ("password", self.password.as_mut()),
            ("from", Some(&mut self.from)),
            ("from-name", self.from_name.as_mut()),
            ("to", Some(&mut self.to)),
            ("cc", self.cc.as_mut()),
            ("bcc", self.bcc.as_mut()),
            ("reply-to", self.reply_to.as_mut()),
            ("subject", Some(&mut self.subject)),
            ("body", Some(&mut self.body)),
        ]
    }
}

fn addresses(what: &str, list: &str) -> Result<Vec<Mailbox>, String> {
    list.split([' ', ',', ';'])
        .filter(|a| !a.is_empty())
        .map(|a| {
            a.parse()
                .map_err(|_| format!("`{what}`: {a} is not an e-mail address"))
        })
        .collect()
}

/// The message; `now` is the date written under the body.
fn message(spec: &MailSpec, now: &str) -> Result<Message, String> {
    let mut from: Mailbox = spec
        .from
        .parse()
        .map_err(|_| format!("`from`: {} is not an e-mail address", spec.from))?;
    if let Some(name) = spec.from_name.as_ref().filter(|n| !n.is_empty()) {
        from.name = Some(name.clone());
    }
    let mut m = Message::builder().from(from);
    let to = addresses("to", &spec.to)?;
    if to.is_empty() {
        return Err("`to` names nobody".into());
    }
    for a in to {
        m = m.to(a);
    }
    for a in addresses("cc", spec.cc.as_deref().unwrap_or(""))? {
        m = m.cc(a);
    }
    for a in addresses("bcc", spec.bcc.as_deref().unwrap_or(""))? {
        m = m.bcc(a);
    }
    for a in addresses("reply-to", spec.reply_to.as_deref().unwrap_or(""))? {
        m = m.reply_to(a);
    }
    if !spec.subject.is_empty() {
        m = m.subject(&spec.subject);
    }
    let end = if spec.html { "<br>" } else { "\n" };
    let mut body = String::new();
    if !spec.body.is_empty() {
        body.push_str(&spec.body);
        body.push_str("\n\n");
    }
    if spec.date {
        body.push_str(&format!("{end}Message date: {now}{end}{end}"));
    }
    m.header(if spec.html {
        ContentType::TEXT_HTML
    } else {
        ContentType::TEXT_PLAIN
    })
    .body(body)
    .map_err(|e| format!("cannot write the message: {e}"))
}

/// Sends the message and says to whom.
pub(super) fn send(spec: &MailSpec, now: &str) -> Result<String, String> {
    let message = message(spec, now)?;
    if spec.server.is_empty() {
        return Err("`server` is empty".into());
    }
    crate::tls::install_default_provider();
    let cannot =
        |e: lettre::transport::smtp::Error| format!("cannot send through {}: {e}", spec.server);
    let (builder, port) = match spec.security.as_str() {
        "starttls" => (
            SmtpTransport::starttls_relay(&spec.server).map_err(cannot)?,
            587,
        ),
        "tls" => (SmtpTransport::relay(&spec.server).map_err(cannot)?, 465),
        "none" => (SmtpTransport::builder_dangerous(&spec.server), 25),
        other => return Err(format!("`security` is starttls, tls or none, not {other}")),
    };
    let port = match spec.port.as_str() {
        "" => port,
        p => p
            .parse()
            .map_err(|_| "`port` must be a number from 1 to 65535".to_string())?,
    };
    let mut builder = builder.port(port).timeout(Some(TIMEOUT));
    if let Some(user) = spec.user.as_ref().filter(|u| !u.is_empty()) {
        builder = builder.credentials(Credentials::new(
            user.clone(),
            spec.password.clone().unwrap_or_default(),
        ));
    }
    builder.build().send(&message).map_err(cannot)?;
    Ok(format!("sent to {}", spec.to))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> MailSpec {
        MailSpec {
            from: "etl@example.com".into(),
            from_name: Some("ETL".into()),
            to: "a@example.com b@example.com".into(),
            subject: "done".into(),
            body: "finished".into(),
            date: true,
            ..Default::default()
        }
    }

    #[test]
    fn the_body_is_the_comment_and_the_date_as_in_hop() {
        let m = message(&spec(), "2026/12/31 01:02:03.000").unwrap();
        let text = String::from_utf8(m.formatted()).unwrap();
        assert!(text.contains("From: ETL <etl@example.com>"), "{text}");
        assert!(text.contains("To: a@example.com, b@example.com"), "{text}");
        assert!(
            text.ends_with("finished\r\n\r\n\r\nMessage date: 2026/12/31 01:02:03.000\r\n\r\n"),
            "{text:?}"
        );
    }

    #[test]
    fn a_wrong_address_is_named() {
        let mut s = spec();
        s.to = "nobody".into();
        assert!(message(&s, "").unwrap_err().contains("nobody"));
    }
}
