//! JavaScript string operations use UTF-16 code-unit offsets, unlike Rust strings.
use hoppin_core::data::Value;

fn string(v: &Value) -> Result<&str, String> {
    match v {
        Value::Text(s) => Ok(s),
        _ => Err("JavaScript string operation requires a string".into()),
    }
}
fn offset(v: Option<&Value>, default: i64) -> Result<i64, String> {
    match v {
        None => Ok(default),
        Some(Value::Int(i)) => Ok(*i),
        _ => Err("JavaScript string position must be an integer".into()),
    }
}
fn found(h: &[u16], n: &[u16], start: usize) -> Option<usize> {
    if n.is_empty() {
        return Some(start.min(h.len()));
    }
    if n.len() > h.len() || start > h.len() - n.len() {
        return None;
    }
    (start..=h.len() - n.len()).find(|&i| h[i..].starts_with(n))
}
fn decode(v: &[u16]) -> Result<String, String> {
    String::from_utf16(v)
        .map_err(|_| "JavaScript string result contains an unpaired UTF-16 surrogate".into())
}
fn clamp(n: i64, len: usize) -> usize {
    n.max(0).min(len as i64) as usize
}
fn relative(n: i64, len: usize) -> usize {
    if n < 0 {
        (len as i64).saturating_add(n).max(0) as usize
    } else {
        clamp(n, len)
    }
}

pub(super) fn eval(method: &str, args: &[Value]) -> Result<Value, String> {
    let input = string(&args[0])?;
    let units: Vec<u16> = input.encode_utf16().collect();
    let len = units.len();
    match method {
        "hop_js_length" => Ok(Value::Int(len as i64)),
        "hop_js_char_at" => {
            let pos = offset(args.get(1), 0)?;
            if pos < 0 || pos >= len as i64 {
                Ok(Value::Text(String::new()))
            } else {
                Ok(Value::Text(decode(&units[pos as usize..pos as usize + 1])?))
            }
        }
        "hop_js_substring" | "hop_js_slice" => {
            let a = offset(args.get(1), 0)?;
            let b = offset(args.get(2), len as i64)?;
            let (a, b) = if method == "hop_js_slice" {
                (relative(a, len), relative(b, len))
            } else {
                (clamp(a, len), clamp(b, len))
            };
            let (a, b) = if method == "hop_js_substring" && a > b {
                (b, a)
            } else {
                (a, b.max(a))
            };
            Ok(Value::Text(decode(&units[a..b])?))
        }
        "hop_js_replace" => {
            let needle: Vec<u16> = string(&args[1])?.encode_utf16().collect();
            let replacement = string(&args[2])?;
            let Some(pos) = found(&units, &needle, 0) else {
                return Ok(Value::Text(input.to_owned()));
            };
            let before = decode(&units[..pos])?;
            let matched = decode(&units[pos..pos + needle.len()])?;
            let after = decode(&units[pos + needle.len()..])?;
            let mut out = before.clone();
            let mut chars = replacement.chars().peekable();
            while let Some(ch) = chars.next() {
                if ch == '$' {
                    match chars.peek().copied() {
                        Some('$') => {
                            chars.next();
                            out.push('$');
                        }
                        Some('&') => {
                            chars.next();
                            out.push_str(&matched);
                        }
                        Some('`') => {
                            chars.next();
                            out.push_str(&before);
                        }
                        Some('\'') => {
                            chars.next();
                            out.push_str(&after);
                        }
                        _ => out.push('$'),
                    }
                } else {
                    out.push(ch);
                }
            }
            out.push_str(&after);
            Ok(Value::Text(out))
        }
        _ => {
            let needle: Vec<u16> = string(&args[1])?.encode_utf16().collect();
            let pos = clamp(
                offset(
                    args.get(2),
                    if method == "hop_js_last_index_of" || method == "hop_js_ends_with" {
                        len as i64
                    } else {
                        0
                    },
                )?,
                len,
            );
            let result = match method {
                "hop_js_index_of" => {
                    Value::Int(found(&units, &needle, pos).map(|i| i as i64).unwrap_or(-1))
                }
                "hop_js_last_index_of" => {
                    let p = if needle.is_empty() {
                        Some(pos)
                    } else if needle.len() > len {
                        None
                    } else {
                        (0..=pos.min(len - needle.len()))
                            .rev()
                            .find(|&i| units[i..].starts_with(&needle))
                    };
                    Value::Int(p.map(|i| i as i64).unwrap_or(-1))
                }
                "hop_js_includes" => Value::Bool(found(&units, &needle, pos).is_some()),
                "hop_js_starts_with" => Value::Bool(units[pos..].starts_with(&needle)),
                "hop_js_ends_with" => {
                    Value::Bool(needle.len() <= pos && units[..pos].ends_with(&needle))
                }
                _ => return Err("unknown JavaScript string operation".into()),
            };
            Ok(result)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn t(s: &str) -> Value {
        Value::Text(s.into())
    }
    fn call(f: &str, a: &[Value]) -> Value {
        eval(f, a).unwrap()
    }
    #[test]
    fn string_methods_use_javascript_utf16_offsets() {
        assert_eq!(call("hop_js_length", &[t("A😀B")]), Value::Int(4));
        assert_eq!(
            call("hop_js_index_of", &[t("A😀B😀"), t("😀"), Value::Int(2)]),
            Value::Int(4)
        );
        assert_eq!(
            call(
                "hop_js_last_index_of",
                &[t("A😀B😀"), t("😀"), Value::Int(3)]
            ),
            Value::Int(1)
        );
        assert_eq!(
            call("hop_js_includes", &[t("abc"), t("b"), Value::Int(2)]),
            Value::Bool(false)
        );
        assert_eq!(
            call("hop_js_starts_with", &[t("abc"), t("b"), Value::Int(1)]),
            Value::Bool(true)
        );
        assert_eq!(
            call("hop_js_ends_with", &[t("abc"), t("b"), Value::Int(2)]),
            Value::Bool(true)
        );
        assert_eq!(
            call(
                "hop_js_substring",
                &[t("abc"), Value::Int(3), Value::Int(1)]
            ),
            t("bc")
        );
        assert_eq!(
            call("hop_js_slice", &[t("abcd"), Value::Int(-3), Value::Int(-1)]),
            t("bc")
        );
        assert_eq!(call("hop_js_char_at", &[t("abc"), Value::Int(9)]), t(""));
        assert!(eval("hop_js_char_at", &[t("😀"), Value::Int(0)]).is_err());
        assert!(eval("hop_js_length", &[Value::Null]).is_err());
    }
    #[test]
    fn replace_is_first_only_and_expands_javascript_tokens() {
        assert_eq!(
            call("hop_js_replace", &[t("aba"), t("a"), t("X")]),
            t("Xba")
        );
        assert_eq!(
            call("hop_js_replace", &[t("abc"), t("b"), t("$$:$&:$`:$'")]),
            t("a$:b:a:cc")
        );
        assert_eq!(
            call("hop_js_replace", &[t("abc"), t(""), t("X")]),
            t("Xabc")
        );
        assert_eq!(
            call("hop_js_replace", &[t("abc"), t("x"), t("X")]),
            t("abc")
        );
    }
}
