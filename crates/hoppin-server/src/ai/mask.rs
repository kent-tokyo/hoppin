//! Keeps secrets written into a definition away from the AI service: each
//! is replaced by a placeholder, and put back into what comes out.
//!
//! What can be told is masked: values of secret-looking settings and
//! parameters, passwords and secret query values in URLs, webhook addresses
//! and `Authorization` values. A secret written inside free text such as
//! SQL cannot be told from other text.

use toml::{Table, Value};

use crate::pipeline::Pipeline;

const PREFIX: &str = "__HOPPIN_SECRET_";

fn secret_name(name: &str) -> bool {
    let n = name.to_ascii_lowercase().replace('-', "_");
    matches!(n.as_str(), "pass" | "pwd" | "key" | "auth" | "sig")
        || [
            "password",
            "passwd",
            "passphrase",
            "_pass",
            "_pwd",
            "secret",
            "token",
            "api_key",
            "apikey",
            "private_key",
            "access_key",
            "authorization",
            "cookie",
            "webhook",
            "signature",
            "credential",
        ]
        .iter()
        .any(|w| n.contains(w))
}

/// Not a secret: a reference, or empty.
fn open(v: &str) -> bool {
    v.is_empty() || (v.starts_with("${") && v.ends_with('}'))
}

/// Whether the URL itself is the secret, as for incoming webhooks.
fn webhook(url: &str) -> bool {
    let (host, path) = url.split_once('/').unwrap_or((url, ""));
    let host = host.rsplit('@').next().unwrap_or(host).to_ascii_lowercase();
    let host = host.split(':').next().unwrap_or_default();
    let under = |domain: &str| host == domain || host.ends_with(&format!(".{domain}"));
    under("hooks.slack.com")
        || under("webhook.office.com")
        || under("logic.azure.com")
        || under("hooks.zapier.com")
        || (under("outlook.office.com") && path.starts_with("webhook"))
        || ((under("discord.com") || under("discordapp.com")) && path.starts_with("api/webhooks"))
        || (under("chat.googleapis.com") && path.contains("key="))
}

/// Secrets inside a string: webhook addresses, URL passwords and query
/// values, bearer tokens.
fn inside(s: &str, out: &mut Vec<String>) {
    let mut rest = s;
    while let Some(at) = rest.find("://") {
        let tail = &rest[at + 3..];
        let end = tail
            .find(|c: char| c == '"' || c == '\'' || c.is_whitespace())
            .unwrap_or(tail.len());
        let url = &tail[..end];
        if webhook(url) {
            // What follows the host is what lets anyone post.
            if let Some((_, path)) = url.split_once('/')
                && !open(path)
            {
                out.push(path.into());
            }
        }
        let host_end = if crate::history::slash_in_password(&rest[..at + 3]) {
            url.len()
        } else {
            url.find(['/', '?', '#']).unwrap_or(url.len())
        };
        if let Some((auth, _)) = url[..host_end].rsplit_once('@') {
            let pw = auth.split_once(':').map_or(auth, |x| x.1);
            if !open(pw) {
                out.push(pw.into());
            }
        }
        if let Some((_, query)) = url.split_once('?') {
            for pair in query.split(['&', '#']) {
                if let Some((k, v)) = pair.split_once('=')
                    && secret_name(k)
                    && !open(v)
                {
                    out.push(v.into());
                }
            }
        }
        rest = &tail[end..];
    }
    for scheme in ["Bearer ", "Basic "] {
        if let Some((_, after)) = s.split_once(scheme) {
            let token = after
                .split(|c: char| c == '"' || c.is_whitespace())
                .next()
                .unwrap_or_default();
            if token.len() >= 8 && !open(token) {
                out.push(token.into());
            }
        }
    }
}

fn walk(name: &str, v: &Value, out: &mut Vec<String>) {
    match v {
        Value::String(s) => {
            if secret_name(name) && !open(s) {
                out.push(s.clone());
            } else {
                inside(s, out);
            }
        }
        Value::Integer(n) if secret_name(name) => out.push(n.to_string()),
        Value::Array(a) => a.iter().for_each(|v| walk(name, v, out)),
        Value::Table(t) => {
            // `{ name = "Authorization", value = "…" }` pairs.
            let labelled = ["name", "key", "header"]
                .iter()
                .filter_map(|k| t.get(*k).and_then(Value::as_str))
                .any(secret_name);
            for (k, v) in t {
                let k = if labelled && k == "value" {
                    "secret"
                } else if secret_name(name) {
                    name
                } else {
                    k
                };
                walk(k, v, out);
            }
        }
        _ => {}
    }
}

/// The secrets written into `p`, longest first.
pub(crate) fn secrets(p: &Pipeline) -> Vec<String> {
    let mut out = Vec::new();
    for (k, v) in &p.parameters {
        walk(k, &Value::String(v.clone()), &mut out);
    }
    for (step, f) in p
        .steps
        .iter()
        .flat_map(|s| s.fields.iter().map(move |f| (s, f)))
    {
        // A `notify` action posts to a webhook, whatever the host.
        let name = if step.ty == "notify" && f.key == "url" {
            "webhook"
        } else {
            &f.key
        };
        match format!("x = {}", f.value).parse::<Table>() {
            Ok(mut t) => {
                if let Some(v) = t.remove("x") {
                    walk(name, &v, &mut out);
                }
            }
            // Not valid yet: judge the text itself.
            Err(_) => walk(name, &Value::String(f.value.clone()), &mut out),
        }
    }
    out.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
    out.dedup();
    out
}

/// Placeholders and the text each stands for.
#[derive(Debug, Default)]
pub(super) struct Mask(Vec<(String, String)>);

impl Mask {
    /// The mask for the secrets of `p`, applied to its definition `text`.
    pub(super) fn new(p: &Pipeline, text: &str) -> (Mask, String) {
        let mut text = text.to_string();
        let mut mask = Mask::default();
        for s in secrets(p) {
            // As it is, and escaped as a TOML basic string.
            let quoted = serde_json::to_string(&s).unwrap_or_default();
            let escaped = quoted
                .get(1..quoted.len().saturating_sub(1))
                .unwrap_or_default();
            for form in [escaped, s.as_str()] {
                if !form.is_empty() && text.contains(form) && !PREFIX.contains(form) {
                    let placeholder = format!("{PREFIX}{}__", mask.0.len() + 1);
                    text = replace_outside(&text, form, &placeholder);
                    mask.0.push((placeholder, form.to_string()));
                }
            }
        }
        (mask, text)
    }

    pub(super) fn restore(&self, text: &str) -> String {
        let mut text = text.to_string();
        for (placeholder, secret) in &self.0 {
            text = text.replace(placeholder, secret);
        }
        text
    }
}

/// Replaces `from` everywhere except inside placeholders already there.
fn replace_outside(text: &str, from: &str, to: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(PREFIX) {
        out.push_str(&rest[..at].replace(from, to));
        let after = &rest[at + PREFIX.len()..];
        let end = after.find("__").map_or(after.len(), |e| e + 2);
        out.push_str(&rest[at..at + PREFIX.len() + end]);
        rest = &after[end..];
    }
    out.push_str(&rest.replace(from, to));
    out
}

/// Whether every line of `after` that holds a placeholder was already in
/// `before`, no more often: a secret must not be moved or copied.
pub(super) fn secrets_unmoved(before: &str, after: &str) -> bool {
    let mut kept = std::collections::HashMap::new();
    for line in before.lines().map(str::trim) {
        *kept.entry(line).or_insert(0u32) += 1;
    }
    after
        .lines()
        .map(str::trim)
        .filter(|l| l.contains(PREFIX))
        .all(|l| match kept.get_mut(l) {
            Some(n) if *n > 0 => {
                *n -= 1;
                true
            }
            _ => false,
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pipeline::{Field, Step};

    #[test]
    fn secrets_in_settings_urls_and_headers_are_masked_and_put_back() {
        let field = |key: &str, value: &str| Field {
            key: key.into(),
            value: value.into(),
        };
        let p = Pipeline {
            parameters: vec![("API_TOKEN".into(), "tok-123456".into())],
            steps: vec![Step {
                name: "api".into(),
                ty: "http".into(),
                fields: vec![
                    field("url", "\"https://a.example/x?api_key=abc999&page=2\""),
                    field("headers", "{ Authorization = \"Bearer zzz-bearer-1\" }"),
                    field("password", "\"pa\\\"ss\""),
                    field("user", "\"${API_USER}\""),
                ],
            }],
            ..Pipeline::default()
        };
        let text: String = p
            .parameters
            .iter()
            .map(|(k, v)| format!("{k} = \"{v}\"\n"))
            .chain(
                p.steps[0]
                    .fields
                    .iter()
                    .map(|f| format!("{} = {}\n", f.key, f.value)),
            )
            .collect();
        let (mask, masked) = Mask::new(&p, &text);
        for secret in ["tok-123456", "abc999", "zzz-bearer-1", "pa\\\"ss"] {
            assert!(!masked.contains(secret), "{secret} in {masked}");
        }
        assert!(masked.contains("page=2") && masked.contains("${API_USER}"));
        assert_eq!(mask.restore(&masked), text);
    }

    #[test]
    fn webhook_addresses_are_secrets() {
        let field = |key: &str, value: &str| Field {
            key: key.into(),
            value: value.into(),
        };
        let step = |ty: &str, url: &str| Step {
            name: ty.into(),
            ty: ty.into(),
            fields: vec![field("url", url)],
        };
        let p = Pipeline {
            parameters: vec![(
                "HOOK".into(),
                "https://hooks.slack.com/services/T0/B0/par4meter".into(),
            )],
            steps: vec![
                step("notify", "\"https://chat.example/hook/n0tify\""),
                step("http", "\"https://discord.com/api/webhooks/1/d1scord\""),
                step("http", "\"https://example.com/api/orders\""),
            ],
            ..Pipeline::default()
        };
        let text = "a = \"https://hooks.slack.com/services/T0/B0/par4meter\"\n\
                    b = \"https://chat.example/hook/n0tify\"\n\
                    c = \"https://discord.com/api/webhooks/1/d1scord\"\n\
                    d = \"https://example.com/api/orders\"\n";
        let (mask, masked) = Mask::new(&p, text);
        for secret in ["par4meter", "n0tify", "d1scord"] {
            assert!(!masked.contains(secret), "{secret} in {masked}");
        }
        assert!(masked.contains("example.com/api/orders"));
        assert_eq!(mask.restore(&masked), text);
    }

    #[test]
    fn a_secret_line_cannot_be_copied() {
        let before = "a\npassword = \"__HOPPIN_SECRET_1__\"\n";
        assert!(secrets_unmoved(before, before));
        assert!(!secrets_unmoved(
            before,
            &format!("{before}password = \"__HOPPIN_SECRET_1__\"\n")
        ));
    }
}
