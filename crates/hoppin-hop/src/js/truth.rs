//! Where a script uses a column itself as true or false. In Hop a column is a
//! Java object, so `0` and empty text are true; in Hoppin's `javascript` step
//! they are false.
use std::collections::BTreeSet;

#[derive(Debug, PartialEq)]
enum T<'a> {
    Name(&'a str),
    Punct(&'a str),
    /// A number, a text or a regular expression.
    Value,
}

fn tokens(code: &str) -> Vec<T<'_>> {
    const PUNCT: &[&str] = &[
        "===", "!==", "==", "!=", "<=", ">=", "&&", "||", "??", "?.", "=>", "++", "--", "+=", "-=",
        "*=", "/=",
    ];
    let mut out: Vec<T> = Vec::new();
    let mut rest = code;
    while let Some(c) = rest.chars().next() {
        let skip = if c.is_whitespace() {
            c.len_utf8()
        } else if rest.starts_with("//") {
            rest.find('\n').unwrap_or(rest.len())
        } else if let Some(body) = rest.strip_prefix("/*") {
            body.find("*/").map_or(rest.len(), |i| i + 4)
        } else if c == '"'
            || c == '\''
            || c == '`'
            // A slash where a value is expected starts a regular expression.
            || (c == '/' && matches!(out.last(), None | Some(T::Punct(_)))
                && !matches!(out.last(), Some(T::Punct(")" | "]"))))
        {
            let mut escaped = false;
            let end = rest
                .char_indices()
                .skip(1)
                .find(|&(_, x)| {
                    let end = !escaped && x == c;
                    escaped = !escaped && x == '\\';
                    end
                })
                .map_or(rest.len(), |(i, _)| i + 1);
            out.push(T::Value);
            end
        } else if c.is_alphanumeric() || c == '_' || c == '$' {
            let end = rest
                .find(|x: char| !(x.is_alphanumeric() || x == '_' || x == '$'))
                .unwrap_or(rest.len());
            out.push(if c.is_ascii_digit() {
                T::Value
            } else {
                T::Name(&rest[..end])
            });
            end
        } else {
            let end = PUNCT
                .iter()
                .find(|p| rest.starts_with(**p))
                .map_or(c.len_utf8(), |p| p.len());
            out.push(T::Punct(&rest[..end]));
            end
        };
        rest = &rest[skip..];
    }
    out
}

const WORDS: &[&str] = &[
    "true",
    "false",
    "null",
    "undefined",
    "NaN",
    "Infinity",
    "this",
    "new",
    "typeof",
    "return",
];

/// The columns a script tests as they are. With `derived_only`, only the
/// variables that take a column through a condition or a plain assignment:
/// the translation into expressions follows Hop for the columns themselves.
pub(crate) fn truth_tested(script: &str, derived_only: bool) -> Vec<String> {
    let t = tokens(script);
    let at = |i: usize| t.get(i);
    let punct = |i: usize, p: &[&str]| matches!(at(i), Some(T::Punct(x)) if p.contains(x));
    // Names the script itself gives a value.
    let mut own = BTreeSet::new();
    for (i, token) in t.iter().enumerate() {
        let T::Name(n) = token else { continue };
        let declared = i > 0
            && matches!(
                at(i - 1),
                Some(T::Name("var" | "let" | "const" | "function"))
            );
        if declared || punct(i + 1, &["="]) {
            own.insert(*n);
        }
    }
    let column = |i: usize| match at(i) {
        Some(T::Name(n))
            if !own.contains(n)
                && !WORDS.contains(n)
                && !(i > 0 && punct(i - 1, &[".", "?."]))
                && !punct(i + 1, &["(", ".", "[", "?."]) =>
        {
            Some(*n)
        }
        _ => None,
    };
    // `v = column;` and `v = test ? column : other`.
    let mut derived = BTreeSet::new();
    for i in 0..t.len() {
        let (Some(T::Name(n)), true) = (at(i), punct(i + 1, &["="])) else {
            continue;
        };
        let end = (i + 2..t.len())
            .find(|&j| punct(j, &[";", "{", "}"]))
            .unwrap_or(t.len());
        let taken = (i + 2..end).any(|j| {
            column(j).is_some()
                && punct(j - 1, &["=", "?", ":"])
                && (j + 1 == end || punct(j + 1, &[":"]))
        });
        if taken {
            derived.insert(*n);
        }
    }
    let mut found = BTreeSet::new();
    for i in 0..t.len() {
        let name = match at(i) {
            Some(T::Name(n)) if derived.contains(n) && !punct(i + 1, &["(", ".", "[", "="]) => *n,
            _ => match column(i) {
                Some(n) if !derived_only => n,
                _ => continue,
            },
        };
        let before = |p: &[&str]| i > 0 && punct(i - 1, p);
        let starts = i == 0
            || before(&["(", "&&", "||", "!", "=", ";", "{", "}", ",", "?", ":"])
            || matches!(at(i.wrapping_sub(1)), Some(T::Name("return")));
        let condition =
            before(&["("]) && i > 1 && matches!(at(i - 2), Some(T::Name("if" | "while")));
        let negated = before(&["!"]);
        let tested = negated && !punct(i + 1, &["==", "!=", "===", "!=="])
            || starts && punct(i + 1, &["&&", "||", "?"])
            || punct(i + 1, &[")"]) && (condition || before(&["&&", "||"]))
            || before(&["&&", "||"]) && punct(i + 1, &[";"]);
        if tested {
            found.insert(name.to_string());
        }
    }
    found.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::truth_tested;

    #[test]
    fn columns_used_as_true_or_false() {
        let found = |s| truth_tested(s, false);
        assert_eq!(found("if (a) { r = 1; }"), ["a"]);
        assert_eq!(found("var r = !a ? 'x' : b || 'none';"), ["a", "b"]);
        assert_eq!(found("var r = c && d;"), ["c", "d"]);
        assert_eq!(found("var k = i == null ? 0 : i; if (k) {}"), ["k"]);
        // Compared, called or the script's own values are not.
        assert!(found("if (a == 1 && b > 0) {} // if (c)").is_empty());
        assert!(found("var s = 'if (a)'; if (f(x)) {} if (a.length) {}").is_empty());
        assert!(found("var ok = true; if (ok) {} var r = x === null ? '' : x;").is_empty());
        assert!(truth_tested("if (a) {}", true).is_empty());
    }
}
