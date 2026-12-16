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
    kv("Readers", "csv / tsv (plain or .gz)".into());
    kv("Writers", "csv / tsv".into());
    kv(
        "Connectors",
        "snowflake: period replace (`hoppin replace --execute`; dry run with `replace-plan`); \
         postgres / mysql / mariadb: `hoppin db check`, `hoppin db export`"
            .into(),
    );
    kv(
        "Time zone",
        match std::env::var("HOPPIN_TZ_OFFSET") {
            Ok(v) => format!("HOPPIN_TZ_OFFSET={v}"),
            Err(_) => "this computer's (set HOPPIN_TZ_OFFSET to override)".into(),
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
    }
}
