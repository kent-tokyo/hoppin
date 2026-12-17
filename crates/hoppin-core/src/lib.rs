//! Shared data model for Hoppin.

pub mod data;
pub mod date;
pub mod fingerprint;
pub mod locale;
pub mod notify;
pub mod number;
pub mod output;
pub mod paths;
pub mod period;
pub mod rowfilter;
pub mod sql;
pub mod unpivot;

pub use period::{Granularity, MonthSet, Period, PeriodSpec};

/// Hoppin version, taken from the workspace manifest.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Languages supported by Hoppin's UI and messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Locale {
    Ja,
    En,
    ZhHans,
    ZhHant,
    Ko,
}

impl Locale {
    /// All supported locales.
    pub const ALL: [Locale; 5] = [
        Locale::Ja,
        Locale::En,
        Locale::ZhHans,
        Locale::ZhHant,
        Locale::Ko,
    ];

    /// BCP 47 language tag.
    pub fn tag(self) -> &'static str {
        match self {
            Locale::Ja => "ja",
            Locale::En => "en",
            Locale::ZhHans => "zh-Hans",
            Locale::ZhHant => "zh-Hant",
            Locale::Ko => "ko",
        }
    }

    /// Parse a BCP 47 language tag (case-insensitive).
    pub fn from_tag(tag: &str) -> Option<Locale> {
        Locale::ALL
            .into_iter()
            .find(|l| l.tag().eq_ignore_ascii_case(tag))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locale_tags_round_trip() {
        for l in Locale::ALL {
            assert_eq!(Locale::from_tag(l.tag()), Some(l));
        }
        assert_eq!(Locale::from_tag("ZH-hant"), Some(Locale::ZhHant));
        assert_eq!(Locale::from_tag("KO"), Some(Locale::Ko));
        assert_eq!(Locale::from_tag("fr"), None);
    }

    #[test]
    fn version_is_set() {
        assert!(!VERSION.is_empty());
    }
}
