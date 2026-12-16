//! How numbers and dates are written in source files: the decimal mark
//! (`1,234.56` or `1.234,56`) and the order of dates with the year last
//! (`16.12.2026`, `12/16/2026`). Given by the user, never guessed.

use std::fmt;
use std::str::FromStr;

use crate::data::Value;
use crate::date::{Date, DateOrder, Timestamp, parse_date_with, parse_timestamp_with};
use crate::number::{DecimalMark, parse_number_with};
use crate::sql::{ColumnType, coerce};

/// The way numbers and dates are written. The default reads what Hoppin
/// always read: `1,234.56`, `2026-12-16`, `2026/12/16`, `令和8年12月16日`,
/// `2026.12.16.`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct ValueFormat {
    pub decimal: DecimalMark,
    pub date_order: DateOrder,
}

impl ValueFormat {
    /// Whether this is the default format.
    pub fn is_default(&self) -> bool {
        *self == ValueFormat::default()
    }

    /// Plain decimal text (`-1234.5`) for a number written in this format.
    pub fn parse_number(&self, s: &str) -> Option<String> {
        parse_number_with(s, self.decimal)
    }

    pub fn parse_date(&self, s: &str) -> Option<Date> {
        parse_date_with(s, self.date_order)
    }

    pub fn parse_timestamp(&self, s: &str) -> Option<Timestamp> {
        parse_timestamp_with(s, self.date_order)
    }

    /// Convert one source value written in this format for a column of type
    /// `ty`, like [`coerce`] (which reads the default format). Numbers and
    /// dates are first rewritten in the default format, so the same checks
    /// apply: too many decimal places, a too large number or an impossible
    /// date is an error, never a rounded or guessed value.
    pub fn coerce(&self, ty: ColumnType, raw: &str) -> Result<Value, String> {
        if self.is_default() {
            return coerce(ty, raw);
        }
        let plain = match ty {
            ColumnType::Other => return coerce(ty, raw),
            ColumnType::Integer | ColumnType::Decimal { .. } | ColumnType::Float => {
                self.parse_number(raw).ok_or_else(|| {
                    format!(
                        "{raw:?} is not a number written with a decimal {} (the column is {ty})",
                        self.decimal
                    )
                })?
            }
            ColumnType::Date | ColumnType::Timestamp => self
                .parse_date(raw)
                .map(|d| d.to_string())
                .or_else(|| self.parse_timestamp(raw).map(|t| t.to_string()))
                .ok_or_else(|| {
                    format!(
                        "{raw:?} is not a date in {} order (the column is {ty})",
                        self.date_order
                    )
                })?,
        };
        coerce(ty, &plain).map_err(|why| format!("{why}, read from {raw:?}"))
    }

    /// The usual format of a locale, from its language (and region for
    /// English): `hu` → `1 234,56` and `2026.12.16.`; `de`, `fr`, `pl`,
    /// `ru`, ... → `1.234,56` and `16.12.2026`; `en-GB` → `1,234.56` and
    /// `16/12/2026`; `en-US` → `12/16/2026`; `ja`, `zh`, `ko` → the default.
    pub fn for_locale(locale: &str) -> Result<ValueFormat, String> {
        let key = locale.trim().to_ascii_lowercase().replace('_', "-");
        let lang = key.split('-').next().unwrap_or("");
        let (decimal, date_order) = match (lang, key.as_str()) {
            ("ja" | "zh" | "ko", _) => (DecimalMark::Point, DateOrder::Ymd),
            // Hungarian and Lithuanian write the year first.
            ("hu" | "lt", _) => (DecimalMark::Comma, DateOrder::Ymd),
            ("en", "en-us" | "en-ph") => (DecimalMark::Point, DateOrder::Mdy),
            ("en", _) => (DecimalMark::Point, DateOrder::Dmy),
            (
                "de" | "fr" | "es" | "it" | "nl" | "pt" | "ca" | "pl" | "cs" | "sk" | "sl" | "hr"
                | "ro" | "bg" | "ru" | "uk" | "be" | "sr" | "mk" | "bs" | "sq" | "el" | "tr" | "da"
                | "sv" | "nb" | "nn" | "no" | "fi" | "is" | "et" | "lv",
                _,
            ) => (DecimalMark::Comma, DateOrder::Dmy),
            _ => {
                return Err(format!(
                    "unknown locale `{locale}` (use a language such as hu, de, fr, pl, en-GB, \
                     en-US, ja, or give --decimal and --date-order)"
                ));
            }
        };
        Ok(ValueFormat {
            decimal,
            date_order,
        })
    }
}

impl fmt::Display for ValueFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "decimal {}, dates {}", self.decimal, self.date_order)
    }
}

impl FromStr for ValueFormat {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        ValueFormat::for_locale(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locales() {
        let hu = ValueFormat::for_locale("hu-HU").unwrap();
        assert_eq!(hu.parse_number("1 234,56").as_deref(), Some("1234.56"));
        assert_eq!(
            hu.parse_date("2026.12.16.").unwrap().to_string(),
            "2026-12-16"
        );
        assert_eq!(hu.parse_date("16.12.2026"), None);
        let de = ValueFormat::for_locale("de").unwrap();
        assert_eq!(de.parse_number("1.234,56").as_deref(), Some("1234.56"));
        assert_eq!(
            de.parse_date("16.12.2026").unwrap().to_string(),
            "2026-12-16"
        );
        let us = ValueFormat::for_locale("en_US").unwrap();
        assert_eq!(us.parse_number("1,234.56").as_deref(), Some("1234.56"));
        assert_eq!(
            us.parse_date("12/16/2026").unwrap().to_string(),
            "2026-12-16"
        );
        let gb = ValueFormat::for_locale("en-GB").unwrap();
        assert_eq!(
            gb.parse_date("16/12/2026").unwrap().to_string(),
            "2026-12-16"
        );
        assert!(ValueFormat::for_locale("ja").unwrap().is_default());
        assert!(ValueFormat::for_locale("xx").is_err());
        assert_eq!(hu.to_string(), "decimal comma, dates ymd");
    }

    #[test]
    fn coerce_in_format() {
        let hu = ValueFormat::for_locale("hu").unwrap();
        let dec = ColumnType::Decimal {
            precision: Some(12),
            scale: Some(2),
        };
        assert_eq!(
            hu.coerce(dec, "1 234,56").unwrap(),
            Value::Decimal("1234.56".into())
        );
        assert_eq!(
            hu.coerce(dec, "1.234").unwrap(),
            Value::Decimal("1234".into())
        );
        assert_eq!(
            hu.coerce(ColumnType::Integer, "12 500 Ft").unwrap(),
            Value::Int(12500)
        );
        // Never rounded: more decimals than the column keeps is an error.
        let err = hu.coerce(dec, "1,234").unwrap_err();
        assert!(err.contains("\"1,234\""), "{err}");
        // A decimal point is not a decimal mark in this format.
        assert!(hu.coerce(dec, "1234.56").is_err());
        assert!(hu.coerce(ColumnType::Integer, "1,5").is_err());
        assert_eq!(
            hu.coerce(ColumnType::Date, "2026. 12. 16.").unwrap(),
            Value::Date(Date::new(2026, 12, 16).unwrap())
        );
        let de = ValueFormat::for_locale("de").unwrap();
        assert_eq!(
            de.coerce(ColumnType::Date, "16.12.2026").unwrap(),
            Value::Date(Date::new(2026, 12, 16).unwrap())
        );
        assert!(matches!(
            de.coerce(ColumnType::Timestamp, "16.12.2026 14:30")
                .unwrap(),
            Value::Timestamp(_)
        ));
        assert!(de.coerce(ColumnType::Date, "12/16/2026").is_err());
        assert_eq!(
            de.coerce(ColumnType::Other, "1.234,56").unwrap(),
            Value::Text("1.234,56".into())
        );
        // The default format is coerce itself.
        let d = ValueFormat::default();
        assert_eq!(
            d.coerce(dec, "1,234.5").unwrap(),
            coerce(dec, "1,234.5").unwrap()
        );
    }
}
