//! Trimming, case, substrings, JavaScript and XML string functions.

use super::*;

impl Func {
    pub(super) fn eval_strings(&self, c: &Call) -> Result<Value, String> {
        let args = c.args;
        let row = c.row;
        Ok(match self.f {
            F::HopJsLength
            | F::HopJsCharAt
            | F::HopJsSubstring
            | F::HopJsSlice
            | F::HopJsReplace
            | F::HopJsIndexOf
            | F::HopJsLastIndexOf
            | F::HopJsIncludes
            | F::HopJsStartsWith
            | F::HopJsEndsWith => {
                let values = args
                    .iter()
                    .map(|a| a.value(row).map(|v| v.into_owned()))
                    .collect::<Result<Vec<_>, _>>()?;
                hop_js_string::eval(self.name, &values)?
            }
            F::Trim => c.s(&|t| t.trim().to_string())?,
            F::Ltrim => c.s(&|t| t.trim_start().to_string())?,
            F::Rtrim => c.s(&|t| t.trim_end().to_string())?,
            F::Upper => c.s(&|t| t.to_uppercase())?,
            F::Lower => c.s(&|t| t.to_lowercase())?,
            F::InitCap => c.s(&initcap)?,
            F::HopInitCap => c.s(&hop_init_cap)?,
            F::Length => match c.text(0)? {
                Some(t) => Value::Int(t.chars().count() as i64),
                None => Value::Null,
            },
            F::Left | F::Right => {
                let (Some(t), Some(n)) = (c.text(0)?, c.int(1)?) else {
                    return Ok(Value::Null);
                };
                let n = n.max(0) as usize;
                let len = t.chars().count();
                Value::Text(if self.f == F::Left {
                    t.chars().take(n).collect()
                } else {
                    t.chars().skip(len.saturating_sub(n)).collect()
                })
            }
            F::Substr => {
                let (Some(t), Some(start)) = (c.text(0)?, c.int(1)?) else {
                    return Ok(Value::Null);
                };
                let skip = (start.max(1) - 1) as usize;
                let it = t.chars().skip(skip);
                Value::Text(match args.get(2) {
                    Some(_) => match c.int(2)? {
                        Some(n) => it.take(n.max(0) as usize).collect(),
                        None => return Ok(Value::Null),
                    },
                    None => it.collect(),
                })
            }
            F::JsLength => Value::Int(c.js_source()?.encode_utf16().count() as i64),
            F::JsSubstring | F::JsCharAt | F::JsIndexOf => {
                let source = c.js_source()?;
                let units: Vec<u16> = source.encode_utf16().collect();
                let clamp = |n: i64| n.max(0).min(units.len() as i64) as usize;
                match self.f {
                    F::JsSubstring => {
                        let start = clamp(c.int(1)?.unwrap_or(0));
                        let end = if args.len() == 3 {
                            clamp(c.int(2)?.unwrap_or(0))
                        } else {
                            units.len()
                        };
                        let (start, end) = (start.min(end), start.max(end));
                        Value::Text(String::from_utf16(&units[start..end]).map_err(
                            |_| "JavaScript substring produced an unpaired UTF-16 surrogate",
                        )?)
                    }
                    F::JsCharAt => {
                        let index = if args.len() == 2 {
                            c.int(1)?.unwrap_or(0)
                        } else {
                            0
                        };
                        if index < 0 || index as usize >= units.len() {
                            Value::Text(String::new())
                        } else {
                            Value::Text(String::from_utf16(&units[index as usize..index as usize + 1]).map_err(|_| "JavaScript charAt produced an unpaired UTF-16 surrogate")?)
                        }
                    }
                    _ => {
                        let search = c.text(1)?.unwrap_or_else(|| "null".into());
                        let needle: Vec<u16> = search.encode_utf16().collect();
                        let start = if args.len() == 3 {
                            clamp(c.int(2)?.unwrap_or(0))
                        } else {
                            0
                        };
                        let pos = if needle.is_empty() {
                            Some(start)
                        } else {
                            units[start..]
                                .windows(needle.len())
                                .position(|w| w == needle)
                                .map(|p| p + start)
                        };
                        Value::Int(pos.map_or(-1, |p| p as i64))
                    }
                }
            }
            F::JsIncludes | F::JsStartsWith | F::JsEndsWith => {
                let source = c.js_source()?;
                let search = c.text(1)?.unwrap_or_else(|| "null".into());
                Value::Bool(match self.f {
                    F::JsIncludes => source.contains(&search),
                    F::JsStartsWith => source.starts_with(&search),
                    _ => source.ends_with(&search),
                })
            }
            F::JsReplace => {
                let source = c.js_source()?;
                let search = c.text(1)?.unwrap_or_else(|| "null".into());
                let replacement = c.text(2)?.unwrap_or_else(|| "null".into());
                Value::Text(js_replace_first(&source, &search, &replacement))
            }
            F::HopStringCut => {
                let (Some(t), Some(from), Some(to)) = (c.text(0)?, c.int(1)?, c.int(2)?) else {
                    return Ok(Value::Null);
                };
                hop_string_cut(&t, from, to)?
            }
            F::HopEscapeXml10 => c.s(&|t| hop_escape_xml10(&t))?,
            F::HopXmlCdata => c.s(&|t| {
                if t.is_empty() {
                    t
                } else {
                    format!("<![CDATA[{t}]]>")
                }
            })?,
            _ => unreachable!("not one of these functions"),
        })
    }
}
