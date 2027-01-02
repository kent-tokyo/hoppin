//! Replacing, matching, padding, joining and splitting text.

use super::*;

impl Func {
    pub(super) fn eval_patterns(&self, c: &Call) -> Result<Value, String> {
        let args = c.args;
        let row = c.row;
        Ok(match self.f {
            F::Replace => {
                let (Some(t), Some(from)) = (c.text(0)?, c.text_ref(1)?) else {
                    return Ok(Value::Null);
                };
                let to = c.text_ref(2)?.unwrap_or_default();
                // Most values hold nothing to replace: they are kept as read.
                if from.is_empty() || !t.contains(&*from) {
                    Value::Text(t)
                } else {
                    Value::Text(t.replace(&*from, &to))
                }
            }
            F::RegexReplace => {
                let Some(t) = c.text(0)? else {
                    return Ok(Value::Null);
                };
                let to = c.text_ref(2)?.unwrap_or_default();
                // A 4th argument `true` takes the replacement as written
                // (`$1` is not a group).
                let literal = match args.get(3) {
                    Some(a) => crate::expr::truth(a, &*a.value(row)?)?,
                    None => false,
                };
                // Asking whether there is a match is far cheaper than
                // looking for its groups.
                if self.re().is_match(&t) {
                    let to = if literal {
                        to
                    } else {
                        group_references(self.re(), &to)
                            .map_err(|e| format!("regex_replace(): {e}"))?
                    };
                    Value::Text(replace_all(self.re(), &t, &to, literal))
                } else {
                    Value::Text(t)
                }
            }
            F::HopJava => {
                let (program, fields) = self
                    .java
                    .as_deref()
                    .ok_or_else(|| "hop_java(): not compiled".to_string())?;
                let values = (0..fields.len())
                    .map(|i| c.arg(2 + 2 * i))
                    .collect::<Result<Vec<_>, _>>()?;
                program
                    .run(fields, &values)
                    .map_err(|e| format!("hop_java(): {e}"))?
            }
            F::RegexMatch => match c.text(0)? {
                Some(t) => Value::Bool(self.re().is_match(&t)),
                None => Value::Null,
            },
            F::RegexExtract => {
                let Some(t) = c.text(0)? else {
                    return Ok(Value::Null);
                };
                let re = self.re();
                let group = match args.get(2) {
                    Some(_) => c.int(2)?.unwrap_or(0).max(0) as usize,
                    None if re.captures_len() > 1 => 1,
                    None => 0,
                };
                re.captures(&t)
                    .and_then(|c| c.get(group))
                    .map(|m| Value::Text(m.as_str().to_string()))
                    .unwrap_or(Value::Null)
            }
            F::PadLeft | F::PadRight => {
                let (Some(t), Some(n)) = (c.text(0)?, c.int(1)?) else {
                    return Ok(Value::Null);
                };
                let fill = match args.get(2) {
                    Some(_) => c.text(2)?.unwrap_or_default(),
                    None => " ".into(),
                };
                let Some(c) = fill.chars().next() else {
                    return Ok(Value::Text(t));
                };
                let len = t.chars().count();
                let pad: String =
                    std::iter::repeat_n(c, (n.max(0) as usize).saturating_sub(len)).collect();
                Value::Text(if self.f == F::PadLeft {
                    pad + &t
                } else {
                    t + &pad
                })
            }
            // A Java String cut to a length and, if asked, padded to it:
            // lengths count UTF-16 units, and a cut through a surrogate pair
            // leaves `?`, as Java writes it.
            F::HopFixed => {
                let (Some(value), Some(size)) = (c.text(0)?, c.int(1)?) else {
                    return Ok(Value::Null);
                };
                let size = usize::try_from(size.max(0))
                    .unwrap_or(usize::MAX)
                    .min(1_000_000);
                let mut units: Vec<u16> = value.encode_utf16().take(size).collect();
                if c.int(2)?.unwrap_or(0) != 0 {
                    units.resize(size, u16::from(b' '));
                }
                Value::Text(
                    char::decode_utf16(units)
                        .map(|c| c.unwrap_or('?'))
                        .collect(),
                )
            }
            F::HopPadLeft | F::HopPadRight => {
                let (Some(value), Some(size)) = (c.text(0)?, c.int(1)?) else {
                    return Ok(Value::Null);
                };
                let filler = c.text(2)?.unwrap_or_default();
                if value.is_empty() || filler.is_empty() || size <= 0 {
                    return Ok(Value::Text(value));
                }
                let original: Vec<u16> = value.encode_utf16().collect();
                let size = usize::try_from(size).map_err(|_| "Hop padding length is too large")?;
                if original.len() >= size {
                    return Ok(Value::Text(value));
                }
                if size > 1_000_000 {
                    return Err("Hop padding length exceeds 1000000 UTF-16 units".into());
                }
                let needed = size - original.len();
                let mut padding: Vec<u16> = filler.encode_utf16().collect();
                while padding.len() < needed {
                    padding.extend_from_within(..);
                }
                let units = if self.f == F::HopPadLeft {
                    let mut units = padding[padding.len() - needed..].to_vec();
                    units.extend(original);
                    units
                } else {
                    let mut units = original;
                    units.extend_from_slice(&padding[..needed]);
                    units
                };
                Value::Text(
                    String::from_utf16(&units)
                        .map_err(|_| "Hop padding would split a UTF-16 surrogate pair")?,
                )
            }
            F::HopNumberRange => hop_number_range::evaluate(
                &c.arg(0)?,
                c.arg(1)?,
                self.ranges.as_deref().expect("compiled rules"),
            )?,
            F::Concat => {
                let mut out = String::new();
                for i in 0..args.len() {
                    out.push_str(&c.text(i)?.unwrap_or_default());
                }
                Value::Text(out)
            }
            F::CsvLine => {
                // csv_line(separator, enclosure, values...): enclosed when
                // a value holds the separator, the enclosure or a line
                // break (enclosure doubled), as in a CSV file.
                let sep = c.text(0)?.unwrap_or_default();
                let enc = c.text(1)?.unwrap_or_default();
                let mut out = String::new();
                for i in 2..args.len() {
                    if i > 2 {
                        out.push_str(&sep);
                    }
                    let t = c.text(i)?.unwrap_or_default();
                    let quote = !enc.is_empty()
                        && ((!sep.is_empty() && t.contains(sep.as_str()))
                            || t.contains(enc.as_str())
                            || t.contains(['\n', '\r']));
                    if quote {
                        out.push_str(&enc);
                        out.push_str(&t.replace(enc.as_str(), &format!("{enc}{enc}")));
                        out.push_str(&enc);
                    } else {
                        out.push_str(&t);
                    }
                }
                Value::Text(out)
            }
            F::JsonValue => {
                let (Some(doc), Some(path)) = (c.text(0)?, c.text(1)?) else {
                    return Ok(Value::Null);
                };
                let steps = json_path(&path).map_err(|e| {
                    format!(
                        "json_value(): {e} (for example {})",
                        usage(F::JsonValue).unwrap_or_default()
                    )
                })?;
                let parsed: serde_json::Value = serde_json::from_str(&doc)
                    .map_err(|e| format!("json_value(): the text is not JSON: {e}"))?;
                let Some(cur) = json_follow(&parsed, &steps) else {
                    return Ok(Value::Null);
                };
                match cur {
                    serde_json::Value::Null => Value::Null,
                    serde_json::Value::String(t) => Value::Text(t.clone()),
                    other => Value::Text(other.to_string()),
                }
            }
            F::OnlyDigits => c.s(&|t| t.chars().filter(char::is_ascii_digit).collect())?,
            F::RemoveDigits => c.s(&|t| t.chars().filter(|c| !c.is_ascii_digit()).collect())?,
            F::SplitPart => {
                let (Some(t), Some(sep), Some(n)) = (c.text(0)?, c.text(1)?, c.int(2)?) else {
                    return Ok(Value::Null);
                };
                if n < 1 || sep.is_empty() {
                    return Err(format!(
                        "split_part(): the part number starts at 1 and the separator can't be empty (for example {})",
                        usage(F::SplitPart).unwrap_or_default()
                    ));
                }
                t.split(sep.as_str())
                    .nth(n as usize - 1)
                    .map(|p| Value::Text(p.to_string()))
                    .unwrap_or(Value::Null)
            }
            F::NormalizeWidth => {
                c.s(&|t| hoppin_encoding::normalize::normalize_width(&t).into_owned())?
            }
            _ => unreachable!("not one of these functions"),
        })
    }
}
