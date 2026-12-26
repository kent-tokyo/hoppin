//! LDAP directories: the `ldap-input` and `ldap-output` steps (Apache
//! Hop's LDAP Input and LDAP Output).
//!
//! The client library is only compiled with the `ldap` feature; a build
//! without it still reads and writes definitions, and a run says what is
//! missing.

/// Settings of an `ldap-input` step.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LdapInputOptions {
    /// `ldap://host:389` or `ldaps://host:636`.
    pub url: String,
    /// The login's DN; empty for an anonymous search.
    pub user: String,
    pub password: String,
    pub base: String,
    pub filter: String,
    /// `subtree`, `one` or `object`.
    pub scope: String,
    /// Column and attribute, in column order. `dn` is the entry's name.
    pub attributes: Vec<(String, String)>,
    /// Columns given as hexadecimal text of the attribute's bytes.
    pub hex: Vec<String>,
    /// Between the values of an attribute that has several.
    pub separator: String,
    /// Entries asked for at a time; 0 asks for all at once.
    pub page_size: usize,
    /// The most entries to read; 0 reads all.
    pub limit: usize,
    /// Seconds the server may spend; 0 is no limit.
    pub time_limit: usize,
}

/// What an `ldap-output` step does with each row.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum LdapOperation {
    /// A new entry.
    #[default]
    Insert,
    /// A new entry, or the `update` attributes replaced in the one there.
    Upsert,
    /// Attributes replaced.
    Update,
    /// Values added to attributes.
    Add,
    /// The entry removed.
    Delete,
    /// Values removed; an empty value removes the attribute.
    RemoveAttribute,
    Rename,
}

impl LdapOperation {
    pub const ALL: [(&'static str, LdapOperation); 7] = [
        ("insert", LdapOperation::Insert),
        ("upsert", LdapOperation::Upsert),
        ("update", LdapOperation::Update),
        ("add", LdapOperation::Add),
        ("delete", LdapOperation::Delete),
        ("remove-attribute", LdapOperation::RemoveAttribute),
        ("rename", LdapOperation::Rename),
    ];

    pub fn parse(name: &str) -> Option<LdapOperation> {
        Self::ALL.iter().find(|(n, _)| *n == name).map(|(_, o)| *o)
    }

    pub fn name(self) -> &'static str {
        Self::ALL
            .iter()
            .find(|(_, o)| *o == self)
            .map_or("insert", |(n, _)| n)
    }
}

/// Settings of an `ldap-output` step.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LdapOutputOptions {
    pub url: String,
    pub user: String,
    pub password: String,
    pub operation: LdapOperation,
    /// The column with the entry's DN (the old one for a rename).
    pub dn: String,
    /// The column with the new DN of a rename.
    pub new_dn: String,
    /// Column and attribute.
    pub attributes: Vec<(String, String)>,
    /// Columns an `upsert` writes to an entry that exists.
    pub update: Vec<String>,
    pub separator: String,
    /// A rename drops the old name from the entry's attributes.
    pub delete_old_rdn: bool,
    /// `update`, `add`, `delete` and `remove-attribute` stop on a DN that
    /// does not exist, instead of passing over it.
    pub fail_if_missing: bool,
}

/// The values of an attribute from a column's text, as Hop splits them.
#[cfg(any(feature = "ldap", test))]
fn values(text: &str, separator: &str) -> Vec<String> {
    let text = text.trim();
    if text.is_empty() {
        return Vec::new();
    }
    if separator.is_empty() {
        return vec![text.to_string()];
    }
    let mut out: Vec<String> = text.split(separator).map(str::to_string).collect();
    out.retain(|v| !v.is_empty());
    out
}

#[cfg(feature = "ldap")]
mod client;
#[cfg(feature = "ldap")]
pub use client::{LdapOutput, read};

#[cfg(not(feature = "ldap"))]
const MISSING: &str = "this build of Hoppin has no LDAP support (install with `--features ldap`)";

/// The entries of an `ldap-input` search, one row of text per entry.
#[cfg(not(feature = "ldap"))]
pub fn read(_o: &LdapInputOptions) -> Result<Vec<Vec<String>>, String> {
    Err(MISSING.into())
}

#[cfg(not(feature = "ldap"))]
pub struct LdapOutput;

#[cfg(not(feature = "ldap"))]
impl LdapOutput {
    pub fn new(_step: &str, _o: LdapOutputOptions) -> LdapOutput {
        LdapOutput
    }
}

#[cfg(not(feature = "ldap"))]
impl crate::transform::Transform for LdapOutput {
    fn output_schema(
        &mut self,
        _input: &hoppin_core::data::Schema,
    ) -> Result<hoppin_core::data::Schema, hoppin_core::data::DataError> {
        Err(hoppin_core::data::DataError::new(
            hoppin_core::data::Location::default(),
            MISSING.to_string(),
        ))
    }

    fn apply(
        &mut self,
        row: hoppin_core::data::Row,
    ) -> Result<crate::transform::Outcome, hoppin_core::data::DataError> {
        Ok(crate::transform::Outcome::Keep(row))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_split_and_trimmed() {
        assert_eq!(values(" a;b ", ";"), ["a", "b"]);
        assert!(values("  ", ";").is_empty());
        assert_eq!(values("a;b", ""), ["a;b"]);
        assert_eq!(
            LdapOperation::parse("remove-attribute").map(LdapOperation::name),
            Some("remove-attribute")
        );
    }

    #[test]
    fn definitions_read_back_as_written() {
        let text = r#"format = 1
name = "d"

[[steps]]
name = "in"
type = "ldap-input"
url = "ldap://h:389"
user = "cn=a"
password = "${LDAP_PASSWORD}"
base = "o=x"
attributes = { "id" = "dn", "sid" = "objectSid" }
hex = ["sid"]
page-size = 10

[[steps]]
name = "out"
type = "ldap-output"
url = "ldap://h:389"
operation = "upsert"
dn = "id"
attributes = { "sid" = "description" }
update = ["sid"]
"#;
        let def = crate::definition::parse(text).unwrap();
        assert!(def.steps[1].kind.writes());
        let again = crate::definition::parse(&def.to_toml()).unwrap();
        assert_eq!(def.steps, again.steps);
    }
}
