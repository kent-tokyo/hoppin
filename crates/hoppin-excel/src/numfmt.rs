//! Classify Excel number formats: is a numeric cell a date, a time, or a number?
//!
//! Calamine already recognises the common date formats. This classifier is
//! used on top of it for formats that it (and Apache POI) miss, mainly CJK
//! ones: Japanese era formats with a locale / calendar prefix such as
//! `[$-1030411]ggge"年"m"月"d"日"` (as LibreOffice writes them), `[DBNum1]`
//! formats, and the built-in CJK format ids 27–36 and 50–58.

/// What a number format makes of a numeric cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormatKind {
    /// `General`, or no format.
    General,
    /// A number format (`0.00`, `#,##0`, `0%`, ...).
    Number,
    /// Text format (`@`).
    Text,
    /// Date only (`yyyy/m/d`, `ggge"年"m"月"d"日"`).
    Date,
    /// Date and time (`yyyy/m/d h:mm`).
    DateTime,
    /// Time of day only (`h:mm:ss`, `h"時"mm"分"`).
    Time,
    /// Elapsed time (`[h]:mm:ss`).
    Duration,
}

impl FormatKind {
    pub fn is_date_or_time(self) -> bool {
        matches!(
            self,
            FormatKind::Date | FormatKind::DateTime | FormatKind::Time | FormatKind::Duration
        )
    }
}

/// Kind of a built-in format id (ECMA-376 Part 1, 18.8.30, including the
/// ids reserved for CJK locales), used when a file gives only the id.
pub fn builtin_kind(id: u32) -> Option<FormatKind> {
    Some(match id {
        0 => FormatKind::General,
        1..=13 | 37..=44 | 48 => FormatKind::Number,
        14..=17 | 27..=31 | 34..=36 | 50..=58 => FormatKind::Date,
        22 => FormatKind::DateTime,
        18..=21 | 32 | 33 => FormatKind::Time,
        45 | 47 => FormatKind::Time,
        46 => FormatKind::Duration,
        49 => FormatKind::Text,
        _ => return None,
    })
}

fn starts_with_ci(chars: &[char], prefix: &str) -> bool {
    let mut it = chars.iter();
    prefix
        .chars()
        .all(|p| it.next().is_some_and(|c| c.eq_ignore_ascii_case(&p)))
}

/// The number of digits of a format that only pads with zeros (`000000`),
/// which is how Excel keeps the leading zeros of a code stored as a number.
pub fn zero_width(code: &str) -> Option<usize> {
    let first = code.split(';').next().unwrap_or_default().trim();
    (first.len() >= 2 && first.bytes().all(|b| b == b'0')).then_some(first.len())
}

/// Classifies a format code. Only the first section (before `;`) is used,
/// which is the one Excel applies to positive numbers and dates.
pub fn classify(code: &str) -> FormatKind {
    let code = code.trim();
    if code.is_empty() || code.eq_ignore_ascii_case("general") {
        return FormatKind::General;
    }
    let chars: Vec<char> = code.chars().collect();
    let (mut date, mut time, mut number, mut text, mut elapsed) =
        (false, false, false, false, false);
    // Whether the last date/time token was an hour, for `m` (month or minute).
    let mut last_was_hour = false;
    let mut pending_minutes: Vec<usize> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match c {
            ';' => break,
            '"' => {
                i += 1;
                while i < chars.len() && chars[i] != '"' {
                    i += 1;
                }
            }
            '\\' | '_' | '*' => i += 1,
            '[' => {
                let start = i + 1;
                while i < chars.len() && chars[i] != ']' {
                    i += 1;
                }
                let inner: String = chars[start..i.min(chars.len())].iter().collect();
                let lower = inner.to_ascii_lowercase();
                if !lower.is_empty() && lower.chars().all(|c| matches!(c, 'h' | 'm' | 's')) {
                    elapsed = true;
                }
                // Locale / calendar (`$-411`, `$-1030411`), `DBNum1`, colors
                // and conditions do not change the kind.
            }
            '@' => text = true,
            '0' | '#' | '?' => number = true,
            'E' | 'e' if matches!(chars.get(i + 1), Some('+') | Some('-')) => {
                // Scientific notation.
                number = true;
                i += 1;
            }
            _ => {
                let lc = c.to_ascii_lowercase();
                match lc {
                    // y: year, d: day, e: era year, g: era name, b: Buddhist year.
                    'y' | 'd' | 'e' | 'g' | 'b' => {
                        date = true;
                        last_was_hour = false;
                    }
                    'h' => {
                        time = true;
                        last_was_hour = true;
                    }
                    's' => {
                        time = true;
                        // `mm:ss`: minutes before seconds.
                        if let Some(&p) = pending_minutes.last()
                            && p + 3 >= i
                        {
                            pending_minutes.pop();
                        }
                        last_was_hour = false;
                    }
                    'm' => {
                        let mut j = i;
                        while j + 1 < chars.len() && chars[j + 1].eq_ignore_ascii_case(&'m') {
                            j += 1;
                        }
                        if last_was_hour {
                            time = true;
                        } else {
                            pending_minutes.push(j);
                        }
                        i = j;
                        last_was_hour = false;
                    }
                    'a' if starts_with_ci(&chars[i..], "am/pm") => {
                        time = true;
                        i += 4;
                    }
                    'a' if starts_with_ci(&chars[i..], "a/p") => {
                        time = true;
                        i += 2;
                    }
                    _ => {}
                }
            }
        }
        i += 1;
    }
    // Remaining `m` tokens are months.
    if !pending_minutes.is_empty() {
        date = true;
    }
    match (date, time, elapsed) {
        (_, _, true) if !date => FormatKind::Duration,
        (true, true, _) => FormatKind::DateTime,
        (true, false, _) => FormatKind::Date,
        (false, true, _) => FormatKind::Time,
        _ if text && !number => FormatKind::Text,
        _ if number => FormatKind::Number,
        _ => FormatKind::General,
    }
}

#[cfg(test)]
mod tests {
    use super::FormatKind::*;
    use super::*;

    #[test]
    fn formats() {
        for (code, want) in [
            ("General", General),
            ("", General),
            ("0", Number),
            ("#,##0.00", Number),
            ("0.00E+00", Number),
            ("0%", Number),
            ("@", Text),
            ("yyyy/m/d", Date),
            ("yyyy-mm-dd", Date),
            ("m/d/yy", Date),
            ("d-mmm-yy", Date),
            ("mmm-yy", Date),
            ("yyyy/m/d h:mm", DateTime),
            ("yyyy\\-mm\\-dd\\ h:mm:ss", DateTime),
            ("h:mm", Time),
            ("h:mm AM/PM", Time),
            ("mm:ss", Time),
            ("[h]:mm:ss", Duration),
            ("[mm]:ss", Duration),
            // Japanese
            ("ggge\"年\"m\"月\"d\"日\"", Date),
            ("[$-411]ggge\"年\"m\"月\"d\"日\"", Date),
            ("[$-1030411]ggge\\年m\\月d\\日", Date),
            ("[$-ja-JP-x-gannen]ggge\"年\"m\"月\"d\"日\";@", Date),
            ("[DBNum1][$-411]yyyy\"年\"m\"月\"d\"日\"", Date),
            ("[$-411]ge.m.d", Date),
            ("yyyy\"年\"m\"月\"", Date),
            ("m\"月\"d\"日\"", Date),
            ("h\"時\"mm\"分\"", Time),
            ("yyyy\"年\"m\"月\"d\"日\" h\"時\"mm\"分\"", DateTime),
            // Chinese / Korean
            ("[$-804]yyyy\"年\"m\"月\"d\"日\"", Date),
            ("[$-404]e/m/d", Date),
            ("yyyy\"년\" m\"월\" d\"일\"", Date),
            // Quoted letters are not tokens.
            ("0\"days\"", Number),
            ("#,##0\"円\"", Number),
            ("[Red]#,##0;[Blue]-#,##0", Number),
        ] {
            assert_eq!(classify(code), want, "{code}");
        }
    }

    #[test]
    fn builtin_ids() {
        assert_eq!(builtin_kind(14), Some(Date));
        assert_eq!(builtin_kind(22), Some(DateTime));
        assert_eq!(builtin_kind(20), Some(Time));
        assert_eq!(builtin_kind(46), Some(Duration));
        assert_eq!(builtin_kind(57), Some(Date));
        assert_eq!(builtin_kind(32), Some(Time));
        assert_eq!(builtin_kind(4), Some(Number));
        assert_eq!(builtin_kind(49), Some(Text));
        assert_eq!(builtin_kind(200), None);
    }
}

#[cfg(test)]
mod zero_width_tests {
    use super::zero_width;

    #[test]
    fn only_all_zero_formats_pad() {
        assert_eq!(zero_width("000000"), Some(6));
        assert_eq!(zero_width("0000;-0000"), Some(4));
        for code in ["0", "0.00", "#,##0", "000-0000", "General", "yyyy"] {
            assert_eq!(zero_width(code), None, "{code}");
        }
    }
}
