//! Inputs that read several files: `file = "data/売上_*.csv"` reads every
//! matching file in name order, one after the other, as one input.

use std::path::{Path, PathBuf};

use hoppin_core::data::{DataError, DataType, Field, Item, Location, RecordSource, Schema};

/// Whether the file name part of `path` has `*` or `?`.
pub fn is_pattern(path: &Path) -> bool {
    if path
        .parent()
        .and_then(Path::file_name)
        .is_some_and(|name| name == "**")
    {
        return true;
    }
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.contains(['*', '?']))
}

/// The files matching `pattern` (`*` and `?` in the file name; the folder
/// is taken as it is), sorted by name.
pub fn matching(pattern: &Path) -> Result<Vec<PathBuf>, String> {
    matching_impl(pattern, false)
}

/// Return an empty list for a missing match, but never suppress I/O errors.
pub fn matching_optional(pattern: &Path) -> Result<Vec<PathBuf>, String> {
    matching_impl(pattern, true)
}

fn matching_impl(pattern: &Path, allow_empty: bool) -> Result<Vec<PathBuf>, String> {
    let dir = match pattern.parent() {
        Some(d) if !d.as_os_str().is_empty() => d.to_path_buf(),
        _ => PathBuf::from("."),
    };
    let mask = pattern
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    if dir.file_name().is_some_and(|name| name == "**") {
        let root = dir
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        return matching_recursive(root, mask, allow_empty);
    }
    let entries = std::fs::read_dir(&dir)
        .map_err(|e| format!("cannot list the folder {}: {e}", dir.display()))?;
    let mut files = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| format!("cannot read an entry in {}: {e}", dir.display()))?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            return Err(format!(
                "cannot represent a filename in {} as UTF-8",
                dir.display()
            ));
        };
        if !crate::workflow::wildcard(mask, name) {
            continue;
        }
        let kind = entry
            .file_type()
            .map_err(|e| format!("cannot inspect {}: {e}", entry.path().display()))?;
        if kind.is_file() {
            files.push(entry.path());
        } else if kind.is_symlink() {
            // An unreadable or dangling matched link is a fault, not a missing file.
            let metadata = std::fs::metadata(entry.path())
                .map_err(|e| format!("cannot inspect {}: {e}", entry.path().display()))?;
            if metadata.is_file() {
                files.push(entry.path());
            }
        }
    }
    files.sort();
    if files.is_empty() && !allow_empty {
        return Err(format!("no file in {} matches `{mask}`", dir.display()));
    }
    Ok(files)
}

/// Descend real directories only; do not follow symlinks or hide I/O errors.
fn matching_recursive(root: &Path, mask: &str, allow_empty: bool) -> Result<Vec<PathBuf>, String> {
    // Hop reads a directly named file regardless of the folder mask.
    if root.is_file() {
        return Ok(vec![root.to_path_buf()]);
    }
    let mut dirs = vec![root.to_path_buf()];
    let mut files = Vec::new();
    while let Some(dir) = dirs.pop() {
        let entries = std::fs::read_dir(&dir)
            .map_err(|e| format!("cannot list the folder {}: {e}", dir.display()))?;
        for entry in entries {
            let entry =
                entry.map_err(|e| format!("cannot read an entry in {}: {e}", dir.display()))?;
            let kind = entry
                .file_type()
                .map_err(|e| format!("cannot inspect {}: {e}", entry.path().display()))?;
            if kind.is_dir() {
                dirs.push(entry.path());
            } else if kind.is_file()
                && entry
                    .file_name()
                    .to_str()
                    .is_some_and(|n| crate::workflow::wildcard(mask, n))
            {
                files.push(entry.path());
            }
        }
    }
    files.sort();
    if files.is_empty() && !allow_empty {
        return Err(format!(
            "no file in {} or its subfolders matches `{mask}`",
            root.display()
        ));
    }
    Ok(files)
}

/// Several sources read one after the other. Their columns must have the
/// same names in the same order; a column whose type differs between files
/// becomes a decimal (numbers of both kinds) or text. An empty file (no
/// columns at all, such as a 0-byte CSV, JSON or YAML file) adds no rows
/// and is left out instead of failing the column check.
pub struct MultiSource {
    sources: Vec<Box<dyn RecordSource>>,
    current: usize,
    schema: Schema,
    /// Per source: does it need its values converted to `schema`?
    convert: Vec<bool>,
}

impl MultiSource {
    pub fn new(sources: Vec<Box<dyn RecordSource>>) -> Result<MultiSource, String> {
        let sources: Vec<Box<dyn RecordSource>> =
            if sources.iter().any(|s| !s.schema().fields.is_empty()) {
                sources
                    .into_iter()
                    .filter(|s| !s.schema().fields.is_empty())
                    .collect()
            } else {
                sources
            };
        let first = sources.first().ok_or("no files")?.schema().clone();
        let mut fields = first.fields.clone();
        for s in &sources[1..] {
            let names: Vec<&str> = s.schema().names().collect();
            let want: Vec<&str> = first.names().collect();
            if names != want {
                return Err(format!(
                    "{} has the columns {} but {} has {}; files read together need the same columns",
                    s.name(),
                    names.join(", "),
                    sources[0].name(),
                    want.join(", ")
                ));
            }
            for (f, g) in fields.iter_mut().zip(&s.schema().fields) {
                f.ty = wider(f.ty, g.ty);
            }
        }
        let schema = Schema::new(fields);
        let convert = sources
            .iter()
            .map(|s| {
                s.schema()
                    .fields
                    .iter()
                    .zip(&schema.fields)
                    .any(|(a, b)| a.ty != b.ty)
            })
            .collect();
        Ok(MultiSource {
            sources,
            current: 0,
            schema,
            convert,
        })
    }
}

/// Opens one file of a [`MultiSource`].
pub type Opener = Box<dyn Fn() -> Result<Box<dyn RecordSource>, String>>;

/// A file that is open only while its rows are read, so that memory and
/// threads do not grow with the number of files. It is opened once to learn
/// its columns and again when its turn comes.
pub struct LazySource {
    open: Opener,
    schema: Schema,
    name: String,
    inner: Option<Box<dyn RecordSource>>,
    done: bool,
}

impl LazySource {
    pub fn new(open: Opener) -> Result<LazySource, String> {
        let first = open()?;
        Ok(LazySource {
            schema: first.schema().clone(),
            name: first.name(),
            open,
            inner: None,
            done: false,
        })
    }
}

impl RecordSource for LazySource {
    fn schema(&self) -> &Schema {
        &self.schema
    }

    fn name(&self) -> String {
        self.name.clone()
    }

    fn next_item(&mut self) -> Result<Option<Item>, DataError> {
        if self.done {
            return Ok(None);
        }
        let inner = match &mut self.inner {
            Some(inner) => inner,
            none => {
                let file = || Location::file(self.name.as_str());
                let opened = (self.open)().map_err(|e| DataError::new(file(), e))?;
                if opened.schema() != &self.schema {
                    return Err(DataError::new(file(), "the file changed during the run"));
                }
                none.insert(opened)
            }
        };
        let item = inner.next_item()?;
        if item.is_none() {
            self.inner = None;
            self.done = true;
        }
        Ok(item)
    }
}

/// A type that holds values of both.
fn wider(a: DataType, b: DataType) -> DataType {
    use DataType::*;
    match (a, b) {
        _ if a == b => a,
        (Integer | Decimal { .. }, Integer | Decimal { .. }) => match (a, b) {
            (
                Decimal {
                    precision: p,
                    scale: s,
                },
                Decimal {
                    precision: q,
                    scale: t,
                },
            ) => Decimal {
                precision: p.max(q),
                scale: s.max(t),
            },
            (d @ Decimal { .. }, _) | (_, d @ Decimal { .. }) => d,
            _ => Integer,
        },
        (Date, Timestamp) | (Timestamp, Date) => Timestamp,
        _ => String,
    }
}

impl RecordSource for MultiSource {
    fn schema(&self) -> &Schema {
        &self.schema
    }

    fn next_item(&mut self) -> Result<Option<Item>, DataError> {
        while self.current < self.sources.len() {
            match self.sources[self.current].next_item()? {
                Some(Item::Row(mut row)) if self.convert[self.current] => {
                    for (v, f) in row.values.iter_mut().zip(&self.schema.fields) {
                        if !v.is_null() && v.data_type() != Some(f.ty) {
                            *v = match crate::expr::conform(v, f.ty) {
                                Some(c) => c,
                                None if f.ty == DataType::String => {
                                    hoppin_core::data::Value::Text(v.to_string())
                                }
                                None => {
                                    return Err(DataError::new(
                                        Location::file(self.sources[self.current].name()),
                                        format!(
                                            "`{v}` in column `{}` does not fit {:?}",
                                            f.name, f.ty
                                        ),
                                    ));
                                }
                            };
                        }
                    }
                    return Ok(Some(Item::Row(row)));
                }
                Some(item) => return Ok(Some(item)),
                None => self.current += 1,
            }
        }
        Ok(None)
    }

    fn name(&self) -> String {
        self.sources
            .get(self.current.min(self.sources.len().saturating_sub(1)))
            .map(|s| s.name())
            .unwrap_or_default()
    }
}

/// Names a source's columns by position: only the named columns are kept,
/// and ones past the source's last are empty.
pub struct NamedSource {
    inner: Box<dyn RecordSource>,
    schema: Schema,
}

impl NamedSource {
    pub fn new(inner: Box<dyn RecordSource>, names: &[String]) -> Result<Self, String> {
        let have = &inner.schema().fields;
        let mut fields: Vec<Field> = Vec::with_capacity(names.len());
        for (i, name) in names.iter().enumerate() {
            if fields.iter().any(|f| &f.name == name) {
                return Err(format!("`columns` names `{name}` twice"));
            }
            fields.push(match have.get(i) {
                Some(f) => Field {
                    name: name.clone(),
                    ..f.clone()
                },
                None => Field::new(name.clone(), DataType::String),
            });
        }
        Ok(NamedSource {
            inner,
            schema: Schema::new(fields),
        })
    }
}

impl RecordSource for NamedSource {
    fn schema(&self) -> &Schema {
        &self.schema
    }

    fn next_item(&mut self) -> Result<Option<Item>, DataError> {
        let mut item = self.inner.next_item()?;
        if let Some(Item::Row(row)) = &mut item {
            row.values
                .resize(self.schema.fields.len(), hoppin_core::data::Value::Null);
        }
        Ok(item)
    }

    fn name(&self) -> String {
        self.inner.name()
    }
}

/// Stops at the first value that holds a text the reader cannot treat as the
/// file's writer meant it.
pub struct RefusingSource {
    inner: Box<dyn RecordSource>,
    text: String,
}

impl RefusingSource {
    pub fn new(inner: Box<dyn RecordSource>, text: &str) -> Self {
        RefusingSource {
            inner,
            text: text.to_string(),
        }
    }
}

impl RecordSource for RefusingSource {
    fn schema(&self) -> &Schema {
        self.inner.schema()
    }

    fn next_item(&mut self) -> Result<Option<Item>, DataError> {
        let item = self.inner.next_item()?;
        if let Some(Item::Row(row)) = &item
            && row
                .values
                .iter()
                .any(|v| matches!(v, hoppin_core::data::Value::Text(s) if s.contains(&self.text)))
        {
            return Err(DataError::new(
                hoppin_core::data::Location {
                    row: Some(row.row),
                    ..Default::default()
                },
                format!(
                    "a value holds `{}`, which Hop reads as an escape character; Hoppin does not",
                    self.text
                ),
            ));
        }
        Ok(item)
    }

    fn name(&self) -> String {
        self.inner.name()
    }
}

/// Adds a first column with the full path of the file the rows are from.
pub struct FileNameSource {
    inner: Box<dyn RecordSource>,
    schema: Schema,
    file: String,
}

impl FileNameSource {
    pub fn new(
        inner: Box<dyn RecordSource>,
        column: &str,
        path: &std::path::Path,
    ) -> Result<Self, String> {
        let mut fields = inner.schema().fields.clone();
        // An empty file has no columns and no rows; leave it that way.
        if !fields.is_empty() {
            if fields.iter().any(|f| f.name == column) {
                return Err(format!("the file name column `{column}` already exists"));
            }
            fields.insert(0, Field::new(column, DataType::String));
        }
        // `a/./b` and `a/c/../b` are written `a/b`, links are not followed.
        let mut file = std::path::PathBuf::new();
        let path = std::path::absolute(path).map_err(|e| e.to_string())?;
        for part in path.components() {
            match part {
                std::path::Component::CurDir => {}
                std::path::Component::ParentDir => {
                    file.pop();
                }
                other => file.push(other),
            }
        }
        Ok(FileNameSource {
            inner,
            schema: Schema::new(fields),
            file: file.display().to_string(),
        })
    }
}

impl RecordSource for FileNameSource {
    fn schema(&self) -> &Schema {
        &self.schema
    }

    fn next_item(&mut self) -> Result<Option<Item>, DataError> {
        let mut item = self.inner.next_item()?;
        if let Some(Item::Row(row)) = &mut item {
            row.values
                .insert(0, hoppin_core::data::Value::Text(self.file.clone()));
        }
        Ok(item)
    }

    fn name(&self) -> String {
        self.inner.name()
    }
}

/// Adds a first column that numbers one file's rows from 1.
pub struct NumberedSource {
    inner: Box<dyn RecordSource>,
    schema: Schema,
    row: i64,
}

impl NumberedSource {
    pub fn new(inner: Box<dyn RecordSource>, column: &str) -> Result<Self, String> {
        let mut fields = inner.schema().fields.clone();
        // An empty file has no columns and no rows; leave it that way.
        if fields.is_empty() {
            return Ok(NumberedSource {
                inner,
                schema: Schema::new(fields),
                row: 0,
            });
        }
        if fields.iter().any(|f| f.name == column) {
            return Err(format!("the row number column `{column}` already exists"));
        }
        fields.insert(0, Field::new(column, DataType::Integer));
        Ok(NumberedSource {
            inner,
            schema: Schema::new(fields),
            row: 0,
        })
    }
}

impl RecordSource for NumberedSource {
    fn schema(&self) -> &Schema {
        &self.schema
    }

    fn next_item(&mut self) -> Result<Option<Item>, DataError> {
        let mut item = self.inner.next_item()?;
        if let Some(Item::Row(row)) = &mut item {
            self.row += 1;
            row.values
                .insert(0, hoppin_core::data::Value::Int(self.row));
        }
        Ok(item)
    }

    fn name(&self) -> String {
        self.inner.name()
    }
}

#[cfg(test)]
#[path = "../tests/unit/multi_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "../tests/unit/multi_recursive_tests.rs"]
mod recursive_tests;

/// Enforces a minimum number of successfully parsed rows for one input file.
pub struct MinimumRowsSource {
    inner: Box<dyn RecordSource>,
    minimum: u64,
    expected: Option<u64>,
    rows: u64,
}

impl MinimumRowsSource {
    pub fn new(inner: Box<dyn RecordSource>, minimum: u64) -> Self {
        Self {
            inner,
            minimum,
            expected: None,
            rows: 0,
        }
    }

    pub fn exact(inner: Box<dyn RecordSource>, minimum: u64, expected: u64) -> Self {
        Self {
            inner,
            minimum,
            expected: Some(expected),
            rows: 0,
        }
    }
}

impl RecordSource for MinimumRowsSource {
    fn schema(&self) -> &Schema {
        self.inner.schema()
    }
    fn name(&self) -> String {
        self.inner.name()
    }
    fn next_item(&mut self) -> Result<Option<Item>, DataError> {
        match self.inner.next_item()? {
            Some(item @ Item::Row(_)) => {
                self.rows += 1;
                Ok(Some(item))
            }
            Some(item) => Ok(Some(item)),
            None if self.expected.is_some_and(|expected| self.rows != expected) => {
                Err(DataError::new(
                    Location::file(self.inner.name()),
                    format!(
                        "input has {} parsed rows; exactly {} expected",
                        self.rows,
                        self.expected.unwrap_or_default()
                    ),
                ))
            }
            None if self.rows < self.minimum => Err(DataError::new(
                Location::file(self.inner.name()),
                format!(
                    "input has {} parsed rows; at least {} required",
                    self.rows, self.minimum
                ),
            )),
            None => Ok(None),
        }
    }
}
