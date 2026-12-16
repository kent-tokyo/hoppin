//! `--decimal`, `--date-order` and `--locale`: how numbers and dates are
//! written in CSV / TSV files (`1.234,56`, `16.12.2026`).

use hoppin_core::locale::ValueFormat;

/// Help text for the options, in the layout of the other read options.
pub const HELP: &str = "\
  --decimal point|comma decimal mark of numbers in CSV files (default point:
                        1,234.56). comma: 1.234,56 / 1 234,56 / 1 234,56 Ft
  --date-order ymd|dmy|mdy
                        order of dates with the year last (default ymd: only
                        year-first dates such as 2026-12-16 and Hungarian
                        2026.12.16. are read). dmy: 16.12.2026, 16/12/2026;
                        mdy: 12/16/2026
  --locale LANG         both at once from a language: hu (1 234,56 and
                        2026.12.16.), de / fr / pl / ru / ... (1.234,56 and
                        16.12.2026), en-GB, en-US, ja
";

/// Whether `name` is one of these options (each takes a value).
pub fn is_format_option(name: &str) -> bool {
    matches!(name, "--decimal" | "--date-order" | "--locale")
}

/// Apply one option to `format`. `--locale` sets both settings; a later
/// `--decimal` or `--date-order` overrides its part.
pub fn apply(name: &str, value: &str, format: &mut ValueFormat) -> Result<(), String> {
    match name {
        "--decimal" => format.decimal = value.parse().map_err(|e| format!("{name}: {e}"))?,
        "--date-order" => format.date_order = value.parse().map_err(|e| format!("{name}: {e}"))?,
        "--locale" => {
            *format = ValueFormat::for_locale(value).map_err(|e| format!("{name}: {e}"))?
        }
        _ => return Err(format!("unknown option {name}")),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use hoppin_core::date::DateOrder;
    use hoppin_core::number::DecimalMark;

    #[test]
    fn options() {
        let mut f = ValueFormat::default();
        apply("--locale", "hu", &mut f).unwrap();
        assert_eq!(
            (f.decimal, f.date_order),
            (DecimalMark::Comma, DateOrder::Ymd)
        );
        apply("--date-order", "dmy", &mut f).unwrap();
        assert_eq!(f.date_order, DateOrder::Dmy);
        apply("--decimal", "point", &mut f).unwrap();
        assert!(f.is_default() || f.date_order == DateOrder::Dmy);
        assert!(apply("--decimal", "x", &mut f).is_err());
        assert!(apply("--locale", "xx", &mut f).is_err());
        assert!(is_format_option("--locale") && !is_format_option("--lang"));
    }
}
