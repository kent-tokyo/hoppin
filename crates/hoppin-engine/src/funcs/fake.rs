//! Made-up values for `fake(kind)`, the counterpart of Hop's Fake transform.

const FIRST_NAMES: &[&str] = &[
    "Alice", "Brian", "Carmen", "David", "Elena", "Frank", "Grace", "Hiro", "Ingrid", "Jamal",
    "Keiko", "Liam", "Maria", "Noah", "Olga", "Priya", "Quentin", "Rosa", "Samuel", "Tomas",
];
const LAST_NAMES: &[&str] = &[
    "Anderson", "Brown", "Chen", "Dubois", "Eriksen", "Fischer", "Garcia", "Haddad", "Ivanov",
    "Johnson", "Kowalski", "Lopez", "Martin", "Nakamura", "Okafor", "Patel", "Rossi", "Silva",
    "Tanaka", "Weber",
];
const TITLES: &[&str] = &[
    "The Long Harbor",
    "A Quiet Orchard",
    "Winter Letters",
    "The Glass Road",
    "Northern Lights",
    "The Last Ferry",
    "Paper Gardens",
    "Stone and River",
    "An Early Train",
    "The Blue Lantern",
];
const GENRES: &[&str] = &[
    "Fiction",
    "Mystery",
    "Fantasy",
    "Biography",
    "History",
    "Science fiction",
    "Poetry",
    "Travel",
];
const PUBLISHERS: &[&str] = &[
    "Harbor Press",
    "Northfield Books",
    "Lantern House",
    "Riverside Publishing",
    "Oak and Co",
];
const INDUSTRIES: &[&str] = &[
    "Agriculture",
    "Banking",
    "Construction",
    "Education",
    "Healthcare",
    "Logistics",
    "Retail",
    "Software",
];
const COMPANY_ENDINGS: &[&str] = &["Inc", "LLC", "Group", "and Sons", "Ltd"];

fn pick(list: &[&'static str]) -> &'static str {
    list[fastrand::usize(..list.len())]
}

fn full_name() -> String {
    format!("{} {}", pick(FIRST_NAMES), pick(LAST_NAMES))
}

fn digits(n: usize) -> String {
    (0..n)
        .map(|_| char::from(b'0' + fastrand::u8(0..10)))
        .collect()
}

/// One made-up value of `kind`.
pub(super) fn value(kind: &str) -> Result<String, String> {
    // `number:18:65`: from the first up to, not including, the second.
    if let Some((low, high)) = kind
        .strip_prefix("number:")
        .and_then(|range| range.split_once(':'))
        && let (Ok(low), Ok(high)) = (low.parse::<i64>(), high.parse::<i64>())
        && low < high
    {
        return Ok(fastrand::i64(low..high).to_string());
    }
    Ok(match kind {
        "first_name" => pick(FIRST_NAMES).into(),
        "last_name" => pick(LAST_NAMES).into(),
        "full_name" => full_name(),
        "username" => format!(
            "{}.{}",
            pick(FIRST_NAMES).to_lowercase(),
            pick(LAST_NAMES).to_lowercase()
        ),
        "author" => full_name(),
        "title" => pick(TITLES).into(),
        "genre" => pick(GENRES).into(),
        "publisher" => pick(PUBLISHERS).into(),
        "company" => format!("{} {}", pick(LAST_NAMES), pick(COMPANY_ENDINGS)),
        "industry" => pick(INDUSTRIES).into(),
        // 555-01xx numbers are reserved for examples.
        "phone_number" => format!("({}) 555-01{}", fastrand::u32(200..1000), digits(2)),
        "digit" => digits(1),
        "number" => fastrand::u32(0..100_000_000).to_string(),
        "md5" => (0..32)
            .map(|_| char::from_digit(fastrand::u32(0..16), 16).unwrap_or('0'))
            .collect(),
        other => return Err(format!("fake(): unknown kind `{other}`")),
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_kind_gives_text() {
        for kind in [
            "first_name",
            "last_name",
            "full_name",
            "username",
            "author",
            "title",
            "genre",
            "publisher",
            "company",
            "industry",
            "phone_number",
            "digit",
            "number",
            "md5",
        ] {
            assert!(!super::value(kind).unwrap().is_empty(), "{kind}");
        }
        assert!(super::value("planet").is_err());
        assert_eq!(super::value("number:7:8").unwrap(), "7");
        assert!(super::value("number:8:8").is_err());
    }
}
