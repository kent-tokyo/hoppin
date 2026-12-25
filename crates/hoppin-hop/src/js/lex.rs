//! The tokens of a script.

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Tok {
    Word(String),
    Num(String),
    Str(String),
    Regex(String, bool),
    Op(String),
    /// `;` or a line break.
    Sep,
}

pub(super) fn lex(s: &str) -> Result<Vec<(Tok, usize)>, String> {
    let c: Vec<char> = s.chars().collect();
    let mut out = Vec::new();
    let (mut i, mut line) = (0, 1);
    // A line break ends a statement only when the statement looks done.
    while i < c.len() {
        let ch = c[i];
        if matches!(ch, '\n' | '\r' | '\u{2028}' | '\u{2029}') {
            out.push((Tok::Sep, line));
            line += 1;
            i += 1;
            if ch == '\r' && c.get(i) == Some(&'\n') {
                i += 1;
            }
        } else if ch.is_whitespace() {
            i += 1;
        } else if ch == '/' && c.get(i + 1) == Some(&'/') {
            while i < c.len() && !matches!(c[i], '\n' | '\r' | '\u{2028}' | '\u{2029}') {
                i += 1;
            }
        } else if ch == '/' && c.get(i + 1) == Some(&'*') {
            i += 2;
            while i < c.len() && !(c[i] == '*' && c.get(i + 1) == Some(&'/')) {
                if matches!(c[i], '\n' | '\r' | '\u{2028}' | '\u{2029}') {
                    out.push((Tok::Sep, line));
                    line += 1;
                    if c[i] == '\r' && c.get(i + 1) == Some(&'\n') {
                        i += 1;
                    }
                }
                i += 1;
            }
            if i + 1 >= c.len() {
                return Err(format!(
                    "line {line}: JavaScript block comment is not closed"
                ));
            }
            i += 2;
        } else if ch == '/'
            && matches!(out.last(), Some((Tok::Op(op), _)) if op == "(" || op == ",")
        {
            i += 1;
            let mut pattern = String::new();
            let mut in_class = false;
            while i < c.len()
                && !matches!(c[i], '\n' | '\r' | '\u{2028}' | '\u{2029}')
                && (c[i] != '/' || in_class)
            {
                match c[i] {
                    '\\' if i + 1 < c.len() => {
                        i += 1;
                        match c[i] {
                            '/' => pattern.push('/'),
                            'd' => pattern.push_str(if in_class { "0-9" } else { "[0-9]" }),
                            'n' | 'r' | 't' | '.' | '$' | '[' | ']' | '(' | ')' | '-' | '\\' => {
                                pattern.push('\\');
                                pattern.push(c[i]);
                            }
                            _ => {
                                return Err(format!(
                                    "line {line}: unsupported JavaScript regex escape"
                                ));
                            }
                        }
                    }
                    '[' => {
                        in_class = true;
                        pattern.push('[');
                    }
                    ']' => {
                        in_class = false;
                        pattern.push(']');
                    }
                    c => pattern.push(c),
                }
                i += 1;
            }
            if c.get(i) != Some(&'/') {
                return Err(format!("line {line}: regex literal is not closed"));
            }
            i += 1;
            let global = c.get(i) == Some(&'g');
            if global {
                i += 1;
            }
            if c.get(i).is_some_and(char::is_ascii_alphabetic) || pattern.contains("(?") {
                return Err(format!(
                    "line {line}: regex flags or special groups are not translated"
                ));
            }
            regex::Regex::new(&pattern)
                .map_err(|_| format!("line {line}: invalid or unsupported regex"))?;
            out.push((Tok::Regex(pattern, global), line));
        } else if ch == '"' || ch == '\'' {
            let (value, next, next_line) = js_string(&c, i, line)?;
            out.push((Tok::Str(value), line));
            i = next;
            line = next_line;
        } else if ch.is_ascii_digit()
            || (ch == '.' && c.get(i + 1).is_some_and(char::is_ascii_digit))
        {
            let start = i;
            while i < c.len() && (c[i].is_ascii_digit() || c[i] == '.') {
                i += 1;
            }
            out.push((Tok::Num(c[start..i].iter().collect()), line));
        } else if ch.is_alphabetic() || ch == '_' || ch == '$' {
            let start = i;
            while i < c.len() && (c[i].is_alphanumeric() || c[i] == '_' || c[i] == '$') {
                i += 1;
            }
            out.push((Tok::Word(c[start..i].iter().collect()), line));
        } else if ch == ';' {
            out.push((Tok::Sep, line));
            i += 1;
        } else {
            let three: String = c[i..(i + 3).min(c.len())].iter().collect();
            let two: String = c[i..(i + 2).min(c.len())].iter().collect();
            let op = if ["===", "!=="].contains(&three.as_str()) {
                three
            } else if ["==", "!=", "<=", ">=", "&&", "||"].contains(&two.as_str()) {
                two
            } else {
                ch.to_string()
            };
            i += op.chars().count();
            out.push((Tok::Op(op), line));
        }
    }
    // Join lines that continue an expression (a line ending or starting
    // with an operator).
    let mut joined: Vec<(Tok, usize)> = Vec::new();
    for (k, (t, l)) in out.iter().enumerate() {
        if *t == Tok::Sep {
            let prev_op = matches!(joined.last(), Some((Tok::Op(o), _)) if o != ")" && o != "]");
            let next_op = out[k + 1..]
                .iter()
                .find(|(t, _)| *t != Tok::Sep)
                .is_some_and(|(t, _)| matches!(t, Tok::Op(o) if o != "(" && o != "!" && o != "["));
            if prev_op || next_op {
                continue;
            }
        }
        joined.push((t.clone(), *l));
    }
    Ok(joined)
}

/// Decode a JavaScript string literal without silently changing its value.
/// Hoppin strings are UTF-8, so unmatched JavaScript surrogate code units
/// cannot be represented and are rejected.
pub(super) fn js_string(
    c: &[char],
    start: usize,
    mut line: usize,
) -> Result<(String, usize, usize), String> {
    let delimiter = c[start];
    let mut i = start + 1;
    let mut units = Vec::<u16>::new();
    let hex = |start: usize, count: usize, line: usize| -> Result<u16, String> {
        let mut value = 0u16;
        for j in start..start + count {
            let digit = c
                .get(j)
                .and_then(|v| v.to_digit(16))
                .ok_or_else(|| format!("line {line}: invalid JavaScript hexadecimal escape"))?;
            value = value * 16 + digit as u16;
        }
        Ok(value)
    };
    while let Some(&ch) = c.get(i) {
        if ch == delimiter {
            let value = String::from_utf16(&units).map_err(|_| {
                format!("line {line}: JavaScript string has an unpaired UTF-16 surrogate")
            })?;
            return Ok((value, i + 1, line));
        }
        if matches!(ch, '\n' | '\r' | '\u{2028}' | '\u{2029}') {
            return Err(format!("line {line}: a text value is not closed"));
        }
        if ch != '\\' {
            units.extend(ch.encode_utf16(&mut [0; 2]).iter().copied());
            i += 1;
            continue;
        }
        i += 1;
        let Some(&escaped) = c.get(i) else {
            return Err(format!("line {line}: a text value is not closed"));
        };
        match escaped {
            '\n' => {
                line += 1;
                i += 1;
            }
            '\r' => {
                line += 1;
                i += 1;
                if c.get(i) == Some(&'\n') {
                    i += 1;
                }
            }
            '\u{2028}' | '\u{2029}' => {
                line += 1;
                i += 1;
            }
            'x' => {
                units.push(hex(i + 1, 2, line)?);
                i += 3;
            }
            'u' => {
                units.push(hex(i + 1, 4, line)?);
                i += 5;
            }
            '0' if !c.get(i + 1).is_some_and(char::is_ascii_digit) => {
                units.push(0);
                i += 1;
            }
            '0'..='9' => {
                return Err(format!(
                    "line {line}: legacy octal or decimal escape is not translated"
                ));
            }
            'n' | 'r' | 't' | 'b' | 'f' | 'v' => {
                units.push(match escaped {
                    'n' => 10,
                    'r' => 13,
                    't' => 9,
                    'b' => 8,
                    'f' => 12,
                    _ => 11,
                });
                i += 1;
            }
            other => {
                units.extend(other.encode_utf16(&mut [0; 2]).iter().copied());
                i += 1;
            }
        }
    }
    Err(format!("line {line}: a text value is not closed"))
}
