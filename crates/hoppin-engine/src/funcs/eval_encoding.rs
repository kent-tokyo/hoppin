//! Hashes, Base64 and byte text.

use super::*;

impl Func {
    pub(super) fn eval_encoding(&self, c: &Call) -> Result<Value, String> {
        let args = c.args;
        Ok(match self.f {
            F::Md5 | F::Sha1 | F::Sha256 | F::Sha384 | F::Sha512 | F::Crc32 | F::Adler32 => {
                // The values one after another (NULL as nothing), as UTF-8;
                // NULL when every value is NULL (as Hop).
                let mut all = String::new();
                let mut any = false;
                for i in 0..args.len() {
                    if let Some(t) = c.text(i)? {
                        all.push_str(&t);
                        any = true;
                    }
                }
                if !any {
                    return Ok(Value::Null);
                }
                checksum(&self.f, all.as_bytes())
            }
            F::Base64Encode => c.s(&|t| base64_encode(t.as_bytes()))?,
            F::Base64Decode => {
                let Some(t) = c.text(0)? else {
                    return Ok(Value::Null);
                };
                let bytes = base64_decode(&t).ok_or_else(|| {
                    format!(
                        "base64_decode(): `{}` is not Base64 text",
                        t.chars().take(40).collect::<String>()
                    )
                })?;
                Value::Text(String::from_utf8(bytes).map_err(|_| {
                    "base64_decode(): the decoded bytes are not UTF-8 text".to_string()
                })?)
            }
            F::VectorText => {
                let Some(t) = c.text(0)? else {
                    return Ok(Value::Null);
                };
                let inner = t.trim().trim_start_matches('[').trim_end_matches(']');
                let mut parts = Vec::new();
                for p in inner.split(',').map(str::trim).filter(|p| !p.is_empty()) {
                    let f: f32 = p
                        .parse()
                        .map_err(|_| format!("vector_text(): `{p}` in `{t}` is not a number"))?;
                    let s = f.to_string();
                    parts.push(if s.contains(['.', 'e', 'E', 'N', 'i']) {
                        s
                    } else {
                        format!("{s}.0")
                    });
                }
                Value::Text(format!("[{}]", parts.join(",")))
            }
            F::HexBytes => {
                // Hex text as its bytes in decimal, joined with `-`
                // (`e3b0` → `227-176`), as Hop writes a checksum as text.
                let Some(t) = c.text(0)? else {
                    return Ok(Value::Null);
                };
                let t = t.trim();
                if t.len() % 2 != 0 || !t.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Err(format!(
                        "hex_bytes(): `{t}` is not hex text (pairs of 0-9 and a-f, as md5() gives)"
                    ));
                }
                let parts: Vec<String> = (0..t.len())
                    .step_by(2)
                    .map(|i| {
                        u8::from_str_radix(&t[i..i + 2], 16)
                            .unwrap_or(0)
                            .to_string()
                    })
                    .collect();
                Value::Text(parts.join("-"))
            }
            _ => unreachable!("not one of these functions"),
        })
    }
}
