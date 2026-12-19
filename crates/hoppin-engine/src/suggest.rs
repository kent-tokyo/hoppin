//! "Did you mean ...?" hints for names typed by hand.

use hoppin_core::data::Schema;

/// Edit distance between two names, by characters (CJK counts one each);
/// swapping two neighbouring characters counts as one edit.
pub fn distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let (n, m) = (a.len(), b.len());
    let mut d = vec![vec![0usize; m + 1]; n + 1];
    for (i, row) in d.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, v) in d[0].iter_mut().enumerate() {
        *v = j;
    }
    for i in 1..=n {
        for j in 1..=m {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut v = (d[i - 1][j] + 1)
                .min(d[i][j - 1] + 1)
                .min(d[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                v = v.min(d[i - 2][j - 2] + 1);
            }
            d[i][j] = v;
        }
    }
    d[n][m]
}

/// The closest of `candidates` to `name`, if it is close enough to be a typo
/// (or differs only in case or full-width / half-width spaces).
pub fn closest<'a>(name: &str, candidates: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let limit = (name.chars().count() / 3).max(1);
    candidates
        .into_iter()
        .map(|c| {
            let d = if c.eq_ignore_ascii_case(name)
                || c.replace('\u{3000}', " ") == name.replace('\u{3000}', " ")
            {
                0
            } else {
                distance(&name.to_lowercase(), &c.to_lowercase())
            };
            (d, c)
        })
        .filter(|(d, _)| *d <= limit)
        .min_by_key(|(d, _)| *d)
        .map(|(_, c)| c)
}

/// "no column `x`" with the closest column name and the list of columns.
pub fn unknown_column(name: &str, schema: &Schema) -> String {
    let names: Vec<&str> = schema.names().collect();
    match closest(name, names.iter().copied()) {
        Some(c) => format!(
            "no column `{name}` (did you mean `{c}`? columns: {})",
            names.join(", ")
        ),
        None => format!("no column `{name}` (columns: {})", names.join(", ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hints() {
        assert_eq!(closest("colums", ["columns", "file"]), Some("columns"));
        assert_eq!(closest("sales_no", ["SALES_NO"]), Some("SALES_NO"));
        assert_eq!(closest("金頟", ["金額", "区分"]), Some("金額"));
        assert_eq!(closest("xyz", ["columns"]), None);
    }
}
