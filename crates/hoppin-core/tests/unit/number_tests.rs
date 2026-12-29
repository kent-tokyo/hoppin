use super::*;

#[test]
fn formats() {
    for (input, want) in [
        ("1234", "1234"),
        ("1,234", "1234"),
        ("1,234,567.89", "1234567.89"),
        ("-1,234", "-1234"),
        ("(1,234)", "-1234"),
        ("▲1,234", "-1234"),
        ("△ 500", "-500"),
        ("1234-", "-1234"),
        ("¥1,234", "1234"),
        ("￥1,234", "1234"),
        ("-$12.50", "-12.50"),
        ("+3", "3"),
        ("0", "0"),
        ("-0", "0"),
        ("0.5", "0.5"),
    ] {
        assert_eq!(parse_number(input).as_deref(), Some(want), "{input}");
    }
    for bad in [
        "",
        "abc",
        "1,23",
        "12,3456",
        ",123",
        "007",
        "1.",
        "1.2.3",
        "1e5",
        "１２３",
        "1,234 円",
        "()",
    ] {
        assert_eq!(parse_number(bad), None, "{bad}");
    }
}

#[test]
fn totals() {
    let mut t = DecimalTotal::new();
    assert_eq!(t.total(), None);
    for v in ["1234.00", "-234", "0.09", "-34.55"] {
        t.add(v).unwrap();
    }
    assert_eq!(t.total().as_deref(), Some("965.54"));
    assert_eq!(t.count(), 4);
    let mut t = DecimalTotal::new();
    t.add("-0.5").unwrap();
    assert_eq!(t.total().as_deref(), Some("-0.5"));
    t.add("0.5").unwrap();
    assert_eq!(t.total().as_deref(), Some("0.0"));
    let mut t = DecimalTotal::new();
    t.add("99999999999999999999999999999999999999").unwrap();
    assert!(t.add("99999999999999999999999999999999999999").is_err());
    assert!(DecimalTotal::new().add("1,234").is_err());
    assert!(DecimalTotal::new().add("").is_err());
}

#[test]
fn formatted() {
    assert!(!is_formatted("1234"));
    assert!(!is_formatted("-12.5"));
    assert!(is_formatted("1,234"));
    assert!(is_formatted("▲5"));
    assert!(is_formatted("(5)"));
}

#[test]
fn decimal_comma() {
    let c = |s: &str| parse_number_with(s, DecimalMark::Comma);
    assert_eq!(c("1.234,56").as_deref(), Some("1234.56"));
    assert_eq!(c("1 234,56").as_deref(), Some("1234.56"));
    assert_eq!(c("1\u{A0}234\u{A0}567,8").as_deref(), Some("1234567.8"));
    assert_eq!(c("1\u{202F}234,00").as_deref(), Some("1234.00"));
    assert_eq!(c("1'234,5").as_deref(), Some("1234.5"));
    assert_eq!(c("12,50").as_deref(), Some("12.50"));
    assert_eq!(
        c("0,30000000000000004").as_deref(),
        Some("0.30000000000000004")
    );
    assert_eq!(c("-1.234,56").as_deref(), Some("-1234.56"));
    assert_eq!(c("(1.234,50)").as_deref(), Some("-1234.50"));
    assert_eq!(c("1.234").as_deref(), Some("1234"));
    assert_eq!(c("1234").as_deref(), Some("1234"));
    assert_eq!(c("1 234,56 Ft").as_deref(), Some("1234.56"));
    assert_eq!(c("12 500 Ft").as_deref(), Some("12500"));
    assert_eq!(c("1.234,56 €").as_deref(), Some("1234.56"));
    assert_eq!(c("€ 1.234,56").as_deref(), Some("1234.56"));
    assert_eq!(c("-0,00").as_deref(), Some("0.00"));
    for bad in [
        "1.5",
        "1,234.56",
        "12.34,5",
        "1.234 567,8",
        "1,2,3",
        "2026.12.16",
        "007,5",
        ",5",
        "1,",
        "1 23",
        "Ft",
        "06 1 234 5678",
    ] {
        assert_eq!(c(bad), None, "{bad}");
    }
    // Point (the default) is unchanged: 1,234 is a thousand.
    assert_eq!(
        parse_number_with("1,234", DecimalMark::Point).as_deref(),
        Some("1234")
    );
    assert_eq!(parse_number("1 234,56 Ft"), None);
    assert_eq!("comma".parse::<DecimalMark>(), Ok(DecimalMark::Comma));
    assert_eq!(".".parse::<DecimalMark>(), Ok(DecimalMark::Point));
    assert!("semicolon".parse::<DecimalMark>().is_err());
}

/// Writes numbers of up to 38 digits the ways business files do and reads
/// them back: every digit and the sign must survive, in either decimal mark.
#[test]
fn every_way_of_writing_a_number_keeps_every_digit() {
    use crate::sql::{ColumnType, coerce};
    let mut state = 0x853c_49e6_748f_ea9bu64;
    let mut below = move |n: u64| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state % n
    };
    for _ in 0..200_000 {
        let whole = 1 + below(38) as usize;
        let places = below((39 - whole) as u64) as usize;
        let mut int = ((b'1' + below(9) as u8) as char).to_string();
        for _ in 1..whole {
            int.push((b'0' + below(10) as u8) as char);
        }
        if whole == 1 && below(4) == 0 {
            int = "0".into();
        }
        let fraction: String = (0..places)
            .map(|_| (b'0' + below(10) as u8) as char)
            .collect();
        let zero = int == "0" && fraction.bytes().all(|b| b == b'0');
        let negative = !zero && below(2) == 0;
        let mut plain = String::from(if negative { "-" } else { "" });
        plain.push_str(&int);
        if places > 0 {
            plain.push('.');
            plain.push_str(&fraction);
        }

        let comma = below(2) == 0;
        let mark = if comma {
            DecimalMark::Comma
        } else {
            DecimalMark::Point
        };
        let group = if comma {
            ['.', ' ', '\u{A0}'][below(3) as usize]
        } else {
            ','
        };
        let mut written = String::new();
        let grouped = below(2) == 0;
        for (i, c) in int.chars().enumerate() {
            if grouped && i > 0 && (int.len() - i).is_multiple_of(3) {
                written.push(group);
            }
            written.push(c);
        }
        if places > 0 {
            written.push(if comma { ',' } else { '.' });
            written.push_str(&fraction);
        }
        let written = match (negative, below(4)) {
            (false, 0) => format!("¥{written}"),
            (false, _) => written,
            (true, 0) => format!("({written})"),
            (true, 1) => format!("▲{written}"),
            (true, 2) => format!("{written}-"),
            (true, _) => format!("-{written}"),
        };
        assert_eq!(
            parse_number_with(&written, mark).as_deref(),
            Some(plain.as_str()),
            "{written:?} ({mark})"
        );

        // Into a column: the same number, or an error.
        let ty = ColumnType::Decimal {
            precision: Some(38),
            scale: Some(places as u32),
        };
        let loaded = coerce(ty, &plain).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(loaded.to_string(), plain);
        if fraction.bytes().last().is_some_and(|b| b != b'0') {
            let narrower = ColumnType::Decimal {
                precision: Some(38),
                scale: Some(places as u32 - 1),
            };
            assert!(coerce(narrower, &plain).is_err(), "{plain} was rounded");
        }
    }
}
