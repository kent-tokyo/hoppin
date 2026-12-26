//! MongoDB: the `mongodb-input`, `mongodb-output` and `mongodb-delete`
//! steps (Apache Hop's MongoDB Input, Output and Delete).
//!
//! The driver is only compiled with the `mongodb` feature; a build without
//! it still reads and writes definitions, and a run says what is missing.

/// Where a step connects.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MongoTarget {
    /// `mongodb://host:27017` or `mongodb+srv://cluster`.
    pub url: String,
    /// Empty for no login.
    pub user: String,
    pub password: String,
    /// The database that knows the user; `admin` when empty.
    pub auth_database: String,
    pub database: String,
    pub collection: String,
}

/// Settings of a `mongodb-input` step.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MongoInputOptions {
    pub target: MongoTarget,
    /// A filter, or with `pipeline` a list of aggregation stages (JSON).
    pub query: String,
    pub pipeline: bool,
    /// The fields to fetch (JSON), such as `{"_id": 0}`.
    pub projection: String,
    /// Column and path in the document, such as `items[0].name`.
    pub columns: Vec<(String, String)>,
    /// A column holding the whole document as JSON; empty for none.
    pub document: String,
}

/// When a changed field applies.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum When {
    #[default]
    Always,
    /// Only when the row makes a new document.
    Insert,
    /// Only when a document matches already.
    Update,
}

impl When {
    pub const ALL: [(&'static str, When); 3] = [
        ("always", When::Always),
        ("insert", When::Insert),
        ("update", When::Update),
    ];

    pub fn parse(name: &str) -> Option<When> {
        Self::ALL.iter().find(|(n, _)| *n == name).map(|(_, w)| *w)
    }

    pub fn name(self) -> &'static str {
        Self::ALL
            .iter()
            .find(|(_, w)| *w == self)
            .map_or("always", |(n, _)| n)
    }
}

/// One column of an `mongodb-output` step.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MongoField {
    pub column: String,
    /// The path in the document; empty with `json` puts the column's
    /// document in whole.
    pub path: String,
    /// Part of the filter an update finds its document by.
    pub matching: bool,
    /// `$set`, `$inc`, `$push` or another update operator; empty replaces
    /// the whole document.
    pub operator: String,
    pub when: When,
    /// The column's text is JSON.
    pub json: bool,
    /// An empty value is written as null instead of left out.
    pub null: bool,
}

/// Settings of a `mongodb-output` step.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MongoOutputOptions {
    pub target: MongoTarget,
    /// Remove every document before the first row.
    pub truncate: bool,
    /// Change matching documents instead of inserting.
    pub update: bool,
    pub upsert: bool,
    /// Change every match, not only the first.
    pub multi: bool,
    /// Documents inserted at a time.
    pub batch_size: usize,
    pub fields: Vec<MongoField>,
}

/// One condition of a `mongodb-delete` step.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MongoCondition {
    pub path: String,
    /// `=`, `<>`, `<`, `<=`, `>`, `>=`, `between`, `is null`, `is not null`.
    pub operator: String,
    pub column: String,
    /// The upper end of `between`.
    pub column2: String,
    /// The column's text is JSON.
    pub json: bool,
}

pub const COMPARATORS: &[&str] = &[
    "=",
    "<>",
    "<",
    "<=",
    ">",
    ">=",
    "between",
    "is null",
    "is not null",
];

/// Settings of a `mongodb-delete` step.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MongoDeleteOptions {
    pub target: MongoTarget,
    /// Each row removes the documents meeting all of these.
    pub conditions: Vec<MongoCondition>,
    /// Or: one filter (JSON), run for each row.
    pub query: String,
}

#[cfg(feature = "mongodb")]
mod client;
#[cfg(feature = "mongodb")]
pub use client::{MongoDelete, MongoOutput, read};

#[cfg(not(feature = "mongodb"))]
const MISSING: &str =
    "this build of Hoppin has no MongoDB support (install with `--features mongodb`)";

/// The documents of a `mongodb-input` query, one row of text per document.
#[cfg(not(feature = "mongodb"))]
pub fn read(_o: &MongoInputOptions) -> Result<Vec<Vec<String>>, String> {
    Err(MISSING.into())
}

#[cfg(not(feature = "mongodb"))]
macro_rules! absent {
    ($name:ident, $options:ty) => {
        pub struct $name;

        impl $name {
            pub fn new(_step: &str, _o: $options) -> $name {
                $name
            }
        }

        impl crate::transform::Transform for $name {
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
    };
}

#[cfg(not(feature = "mongodb"))]
absent!(MongoOutput, MongoOutputOptions);
#[cfg(not(feature = "mongodb"))]
absent!(MongoDelete, MongoDeleteOptions);
