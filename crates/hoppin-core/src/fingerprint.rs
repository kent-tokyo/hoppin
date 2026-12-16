//! Load fingerprints: one hash for everything that decides what a load
//! writes, so "nothing changed since the last load" can be checked safely.
//!
//! Used by `--skip-unchanged`: a run is skipped only when the newest
//! successful load into the same table has the same fingerprint. Anything
//! that could change the target's contents is part of it — the months loaded
//! and the months only deleted, the columns, the period column, the file
//! contents and the settings used to read them.

use sha2::{Digest, Sha256};

/// Everything that decides the result of a period load.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LoadFingerprint {
    /// Target table as given (`DB.SCHEMA.TABLE`).
    pub table: String,
    /// Load strategy, e.g. `period-replace`.
    pub strategy: String,
    /// Period column with its kind, e.g. `month-text:対象月`.
    pub period_column: String,
    /// Columns loaded, in order.
    pub columns: Vec<String>,
    /// Columns whose totals are reconciled.
    pub sum_columns: Vec<String>,
    /// Months loaded from files (`YYYYMM`).
    pub loaded: Vec<String>,
    /// Months deleted (loaded months plus months deleted without new data).
    pub deleted: Vec<String>,
    /// Source files with their content hashes, in load order.
    pub files: Vec<(String, String)>,
    /// Settings used to read the files (encoding, header, NULL rules, …).
    pub read_options: String,
}

impl LoadFingerprint {
    /// `sha256:<hex>` of a canonical encoding of every field.
    pub fn digest(&self) -> String {
        // JSON arrays keep field order and escape every string, so two
        // different inputs can't encode to the same text.
        let canonical = serde_json::json!([
            "hoppin-load-fingerprint-v1",
            self.table,
            self.strategy,
            self.period_column,
            self.columns,
            self.sum_columns,
            self.loaded,
            self.deleted,
            self.files,
            self.read_options,
        ])
        .to_string();
        sha256_hex(canonical.as_bytes())
    }
}

/// `sha256:<hex>` of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex(Sha256::digest(bytes).as_slice())
}

/// Incremental SHA-256 that ends as `sha256:<hex>` (for hashing a file while
/// it is read).
#[derive(Default, Clone)]
pub struct Sha256Hasher(Sha256);

impl Sha256Hasher {
    pub fn new() -> Sha256Hasher {
        Sha256Hasher::default()
    }
    pub fn update(&mut self, bytes: &[u8]) {
        self.0.update(bytes);
    }
    pub fn finish(self) -> String {
        hex(self.0.finalize().as_slice())
    }
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(7 + bytes.len() * 2);
    out.push_str("sha256:");
    for b in bytes {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> LoadFingerprint {
        LoadFingerprint {
            table: "DB.S.売上".into(),
            strategy: "period-replace".into(),
            period_column: "month-text:対象月".into(),
            columns: vec!["対象月".into(), "金額".into()],
            sum_columns: vec!["金額".into()],
            loaded: vec!["202611".into()],
            deleted: vec!["202611".into()],
            files: vec![("売上_202611.csv".into(), "sha256:ab".into())],
            read_options: "header=yes".into(),
        }
    }

    #[test]
    fn every_field_changes_the_digest() {
        let d = base().digest();
        assert!(d.starts_with("sha256:") && d.len() == 7 + 64);
        assert_eq!(base().digest(), d);
        type Change = Box<dyn Fn(&mut LoadFingerprint)>;
        let variants: Vec<Change> = vec![
            Box::new(|f| f.table.push('2')),
            Box::new(|f| f.strategy = "append".into()),
            Box::new(|f| f.period_column = "date:対象月".into()),
            Box::new(|f| f.columns.reverse()),
            Box::new(|f| f.sum_columns.clear()),
            Box::new(|f| f.loaded.push("202610".into())),
            // Same files, but October is now deleted too (--on-missing delete).
            Box::new(|f| f.deleted.insert(0, "202610".into())),
            Box::new(|f| f.files[0].1 = "sha256:cd".into()),
            Box::new(|f| f.files[0].0 = "other/売上_202611.csv".into()),
            Box::new(|f| f.read_options = "header=no".into()),
        ];
        for (i, change) in variants.iter().enumerate() {
            let mut f = base();
            change(&mut f);
            assert_ne!(f.digest(), d, "variant {i}");
        }
    }

    #[test]
    fn incremental_matches_one_shot() {
        let mut h = Sha256Hasher::new();
        h.update("年月,金額\n".as_bytes());
        h.update(b"202611,100\n");
        assert_eq!(h.finish(), sha256_hex("年月,金額\n202611,100\n".as_bytes()));
    }
}
