//! `hoppin doctor`: what this build of Hoppin can do on this machine.
//! Paste its output into bug reports.

use std::fmt::Write as _;

use hoppin_encoding::TextEncoding;

pub fn report() -> String {
    let mut s = String::new();
    let mut kv = |k: &str, v: String| {
        let _ = writeln!(s, "{k:<14} {v}");
    };
    kv("hoppin", hoppin_core::VERSION.to_string());
    kv(
        "OS",
        format!(
            "{} {} ({})",
            std::env::consts::OS,
            std::env::consts::ARCH,
            std::env::consts::FAMILY
        ),
    );
    kv(
        "Encodings",
        TextEncoding::ALL
            .iter()
            .map(|e| e.name())
            .collect::<Vec<_>>()
            .join(", "),
    );
    kv(
        "Default",
        "auto-detect on read, UTF-8 on write (never the OS locale)".into(),
    );
    kv(
        "Readers",
        "csv / tsv / txt (plain or .gz); xlsx / xlsm / xlsb / xls / ods \
         (password-protected too); databases"
            .into(),
    );
    kv("Writers", "csv / tsv; xlsx; databases".into());
    kv(
        "Connectors",
        "snowflake: period replace (`hoppin replace --execute`; dry run with `replace-plan`); \
         postgres / mysql / mariadb / sqlite: `hoppin db load` (period replace, append), \
         `hoppin db check`, `hoppin db export`"
            .into(),
    );
    kv(
        "Load checks",
        "row counts; --sum-columns totals: source files = stage = target, exact decimals; \
         values converted to the column types (1,234 / ▲234 / 令和8年11月4日), \
         a value that does not fit stops the load"
            .into(),
    );
    kv("Web UI", "`hoppin serve` (http://127.0.0.1:4580)".into());
    kv(
        "Time zone",
        match ["HOPPIN_TZ", "HOPPIN_TZ_OFFSET"]
            .into_iter()
            .find_map(|k| std::env::var(k).ok().map(|v| (k, v)))
        {
            Some((k, v)) => match crate::tz::parse_zone(&v) {
                Ok(_) => format!("{k}={v}"),
                Err(e) => format!("{k}={v} — {e}"),
            },
            None => "this computer's (set HOPPIN_TZ, e.g. Asia/Tokyo, to override)".into(),
        },
    );
    s
}

#[cfg(test)]
mod tests {
    #[test]
    fn mentions_version_and_encodings() {
        let r = super::report();
        assert!(r.contains(hoppin_core::VERSION));
        assert!(r.contains("cp932"));
        assert!(r.contains("gb18030"));
        assert!(r.contains("xlsx"));
        assert!(r.contains("sqlite"));
    }
}
