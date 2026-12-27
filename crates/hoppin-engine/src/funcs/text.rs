//! Text, encoding and JSON path helpers.

use super::*;

/// JavaScript String.replace with a string search: only the first match is replaced.
pub(super) fn js_replace_first(source: &str, search: &str, replacement: &str) -> String {
    let Some(at) = source.find(search) else {
        return source.into();
    };
    let after = at + search.len();
    let mut out = String::from(&source[..at]);
    let mut chars = replacement.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '$' {
            match chars.peek().copied() {
                Some('$') => {
                    out.push('$');
                    chars.next();
                    continue;
                }
                Some('&') => {
                    out.push_str(search);
                    chars.next();
                    continue;
                }
                Some('`') => {
                    out.push_str(&source[..at]);
                    chars.next();
                    continue;
                }
                Some('\'') => {
                    out.push_str(&source[after..]);
                    chars.next();
                    continue;
                }
                _ => {}
            }
        }
        out.push(c);
    }
    out.push_str(&source[after..]);
    out
}

pub(super) const B64: &[u8; 64] =
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub(super) fn base64_encode(b: &[u8]) -> String {
    let mut out = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= c.len() {
                out.push(B64[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// Standard or URL-safe Base64, with or without padding; `None` if it
/// is not Base64.
pub(super) fn base64_decode(t: &str) -> Option<Vec<u8>> {
    let t = t.trim().trim_end_matches('=');
    let mut out = Vec::with_capacity(t.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0);
    for c in t.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    (bits < 6).then_some(out)
}

/// A replacement with each group reference in braces, so that `$1x` is
/// group 1 and then `x` as in Java and Hop, not a group named `1x`. As in
/// Java, more digits join the number only while there is such a group.
pub(super) fn group_references<'a>(
    re: &regex::Regex,
    to: &'a str,
) -> Result<std::borrow::Cow<'a, str>, String> {
    if !to.contains('$') {
        return Ok(to.into());
    }
    let groups = re.captures_len() - 1;
    let named = |name: &str| re.capture_names().flatten().any(|n| n == name);
    let missing = |name: &str| {
        format!(
            "the replacement refers to group `{name}`, which the pattern does not have (write `$$` \
             for a dollar sign)"
        )
    };
    let mut out = String::with_capacity(to.len() + 4);
    let mut rest = to;
    while let Some(at) = rest.find('$') {
        out.push_str(&rest[..at]);
        rest = &rest[at + 1..];
        if let Some(after) = rest.strip_prefix('$') {
            out.push_str("$$");
            rest = after;
        } else if let Some((name, after)) = rest.strip_prefix('{').and_then(|r| r.split_once('}')) {
            if !name
                .parse()
                .map_or_else(|_| named(name), |n: usize| n <= groups)
            {
                return Err(missing(name));
            }
            out.push_str("${");
            out.push_str(name);
            out.push('}');
            rest = after;
        } else if rest.starts_with(|c: char| c.is_ascii_digit()) {
            let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
            let mut take = 1;
            while take < digits && rest[..=take].parse().is_ok_and(|n: usize| n <= groups) {
                take += 1;
            }
            let (name, after) = rest.split_at(take);
            if !name.parse().is_ok_and(|n: usize| n <= groups) {
                return Err(missing(name));
            }
            out.push_str("${");
            out.push_str(name);
            out.push('}');
            rest = after;
        } else {
            let len = rest.len()
                - rest
                    .trim_start_matches(|c: char| c.is_ascii_alphanumeric() || c == '_')
                    .len();
            if len == 0 {
                out.push_str("$$");
            } else {
                let (name, after) = rest.split_at(len);
                if !named(name) {
                    return Err(missing(name));
                }
                out.push_str("${");
                out.push_str(name);
                out.push('}');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    Ok(out.into())
}

/// Replaces every match like Java and Python do: an empty match right
/// after another match counts too (`\s*` → " " turns "a b" into " a  b ").
pub(super) fn replace_all(re: &regex::Regex, t: &str, to: &str, literal: bool) -> String {
    let mut out = String::with_capacity(t.len());
    let (mut at, mut copied) = (0, 0);
    while at <= t.len() {
        let Some(c) = re.captures_at(t, at) else {
            break;
        };
        let m = c.get(0).map_or(at..at, |m| m.range());
        out.push_str(&t[copied..m.start]);
        if literal {
            out.push_str(to);
        } else {
            c.expand(to, &mut out);
        }
        copied = m.end;
        at = if m.is_empty() {
            match t[m.end..].chars().next() {
                Some(ch) => m.end + ch.len_utf8(),
                None => break,
            }
        } else {
            m.end
        };
    }
    out.push_str(&t[copied..]);
    out
}

pub(super) fn initcap(t: String) -> String {
    let mut out = String::with_capacity(t.len());
    let mut start = true;
    for c in t.chars() {
        if start {
            out.extend(c.to_uppercase());
        } else {
            out.extend(c.to_lowercase());
        }
        start = !c.is_alphanumeric();
    }
    out
}

/// Apache Hop's InitCap: a new word starts only after a space, `,`, `-`,
/// `:`, `;` or `_` (not after `.` or `(`).
pub(super) fn hop_init_cap(t: String) -> String {
    let mut out = String::with_capacity(t.len());
    let mut start = true;
    for c in t.to_lowercase().chars() {
        if matches!(c, ' ' | ',' | '-' | ':' | ';' | '_') {
            start = true;
            out.push(c);
        } else if std::mem::take(&mut start) {
            // Java keeps `ß` here: it has no one-letter capital.
            let mut upper = c.to_uppercase();
            match (upper.next(), upper.next()) {
                (Some(u), None) => out.push(u),
                _ => out.push(c),
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Apache Hop String Cut indexes Java UTF-16 code units, with an exclusive
/// end. Rust strings cannot hold a lone surrogate, so reject such a cut.
// Matches Apache Commons Text escapeXml10, used by Hop String Operations.
pub(super) fn hop_escape_xml10(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for c in input.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\u{0}'..='\u{8}'
            | '\u{b}'
            | '\u{c}'
            | '\u{e}'..='\u{1f}'
            | '\u{fffe}'
            | '\u{ffff}' => {}
            '\u{7f}'..='\u{84}' | '\u{86}'..='\u{9f}' => out.push_str(&format!("&#{};", c as u32)),
            _ => out.push(c),
        }
    }
    out
}

pub(super) fn hop_string_cut(text: &str, from: i64, mut to: i64) -> Result<Value, String> {
    if text.is_empty() {
        return Ok(Value::Text(String::new()));
    }
    if i32::try_from(from).is_err() || i32::try_from(to).is_err() {
        return Err("hop_string_cut(): positions must fit a 32-bit integer".into());
    }
    let units: Vec<u16> = text.encode_utf16().collect();
    let len = i64::try_from(units.len()).map_err(|_| "hop_string_cut(): input too long")?;
    if (from >= 0 && to >= 0 && (from > len || to < from))
        || (from < 0 && to < 0 && (from < -len || from < to))
    {
        return Ok(Value::Null);
    }
    // Hop's Java negation of Integer.MIN_VALUE overflows and leads to an
    // invalid substring range instead of clamping to the start.
    if from <= 0 && to == i32::MIN as i64 {
        return Err("hop_string_cut(): invalid UTF-16 range".into());
    }
    if to > len {
        to = len;
    }
    if to < 0 && from <= 0 && to < -len {
        to = -len;
    }
    let range = if from >= 0 && to > 0 {
        Some((from, to))
    } else if from < 0 && to < 0 {
        Some((len + to, len + from))
    } else if from == 0 && to < 0 {
        Some((len + to, len))
    } else {
        None
    };
    match range {
        None => Ok(Value::Text(text.to_owned())),
        Some((start, end)) => {
            let slice = units
                .get(start as usize..end as usize)
                .ok_or("hop_string_cut(): invalid UTF-16 range")?;
            String::from_utf16(slice)
                .map(Value::Text)
                .map_err(|_| "hop_string_cut(): cut splits a UTF-16 surrogate pair".into())
        }
    }
}

/// The value `steps` lead to inside `doc`, if there is one.
pub(crate) fn json_follow<'a>(
    doc: &'a serde_json::Value,
    steps: &[JsonStep],
) -> Option<&'a serde_json::Value> {
    let mut cur = doc;
    for st in steps {
        cur = match (st, cur) {
            (JsonStep::Key(k), serde_json::Value::Object(m)) => m.get(k)?,
            (JsonStep::Index(i), serde_json::Value::Array(a)) => {
                let i = if *i < 0 { a.len() as i64 + i } else { *i };
                a.get(usize::try_from(i).ok()?)?
            }
            _ => return None,
        };
    }
    Some(cur)
}

/// One step of a `json_value` path.
#[derive(Debug, PartialEq)]
pub(crate) enum JsonStep {
    Key(String),
    Index(i64),
}

/// `$.a.b[0]`, `a.b`, `$['a b'][-1]`: keys and array positions (negative
/// counts from the end). Wildcards and functions are not paths of one value.
pub(crate) fn json_path(path: &str) -> Result<Vec<JsonStep>, String> {
    let p = path.trim();
    let p = p.strip_prefix('$').unwrap_or(p);
    let mut out = Vec::new();
    let mut chars = p.chars().peekable();
    let mut key = String::new();
    let flush = |key: &mut String, out: &mut Vec<JsonStep>| {
        if !key.is_empty() {
            out.push(JsonStep::Key(std::mem::take(key)));
        }
    };
    while let Some(c) = chars.next() {
        match c {
            '.' if chars.peek() == Some(&'.') => {
                return Err(format!(
                    "path `{path}` searches at every depth (`..`); name each key instead"
                ));
            }
            '.' => flush(&mut key, &mut out),
            '[' => {
                flush(&mut key, &mut out);
                let mut inner = String::new();
                for c in chars.by_ref() {
                    if c == ']' {
                        break;
                    }
                    inner.push(c);
                }
                let inner = inner.trim();
                if let Some(q) = inner
                    .strip_prefix('\'')
                    .and_then(|x| x.strip_suffix('\''))
                    .or_else(|| inner.strip_prefix('"').and_then(|x| x.strip_suffix('"')))
                {
                    out.push(JsonStep::Key(q.to_string()));
                } else {
                    let n = inner
                        .parse::<i64>()
                        .map_err(|_| format!("`[{inner}]` in path `{path}` is not one position"))?;
                    out.push(JsonStep::Index(n));
                }
            }
            '*' | '(' | '?' => {
                return Err(format!(
                    "path `{path}` names several values; use a path to one value"
                ));
            }
            c => key.push(c),
        }
    }
    flush(&mut key, &mut out);
    Ok(out)
}

/// A digest as lowercase hex text, or a CRC-32 / Adler-32 as a number.
pub(super) fn checksum(f: &F, b: &[u8]) -> Value {
    use sha2::Digest as _;
    fn hex(d: &[u8]) -> Value {
        let mut s = String::with_capacity(d.len() * 2);
        for x in d {
            s.push_str(&format!("{x:02x}"));
        }
        Value::Text(s)
    }
    match f {
        F::Md5 => hex(&<md5::Md5 as md5::Digest>::digest(b)),
        F::Sha1 => hex(&<sha1::Sha1 as sha1::Digest>::digest(b)),
        F::Sha256 => hex(&sha2::Sha256::digest(b)),
        F::Sha384 => hex(&sha2::Sha384::digest(b)),
        F::Sha512 => hex(&sha2::Sha512::digest(b)),
        F::Crc32 => Value::Int(i64::from(crc32fast::hash(b))),
        F::Adler32 => {
            let (mut a, mut s) = (1u32, 0u32);
            for x in b {
                a = (a + u32::from(*x)) % 65521;
                s = (s + a) % 65521;
            }
            Value::Int(i64::from((s << 16) | a))
        }
        _ => unreachable!("checksum functions only"),
    }
}
