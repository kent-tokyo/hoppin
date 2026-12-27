//! Small steps for tests and control flow, as in Apache Hop: rows written
//! in the definition (`data-grid`), stopping a run (`abort`), printing rows
//! (`log`) and a row for an empty input (`detect-empty`).

use hoppin_core::data::{
    DataError, DataType, Field, Item, Location, RecordSource, Row, Schema, Value,
};

use crate::transform::{Outcome, Rows, Transform};

/// `data-grid`: the rows of the definition, `repeat` times. Every column
/// is text (add a `cast` step for other types); an empty value is NULL.
pub struct GridSource {
    schema: Schema,
    rows: Vec<Vec<String>>,
    repeat: u64,
    pass: u64,
    next: usize,
    count: u64,
    name: String,
}

impl GridSource {
    pub fn new(name: &str, columns: &[String], rows: Vec<Vec<String>>, repeat: u64) -> GridSource {
        GridSource {
            schema: Schema::new(
                columns
                    .iter()
                    .map(|c| Field::new(c.clone(), DataType::String))
                    .collect(),
            ),
            rows,
            repeat,
            pass: 0,
            next: 0,
            count: 0,
            name: name.to_string(),
        }
    }
}

impl RecordSource for GridSource {
    fn schema(&self) -> &Schema {
        &self.schema
    }

    fn next_item(&mut self) -> Result<Option<Item>, DataError> {
        if self.rows.is_empty() {
            return Ok(None);
        }
        if self.next == self.rows.len() {
            self.next = 0;
            self.pass += 1;
        }
        if self.pass >= self.repeat {
            return Ok(None);
        }
        let values = self.rows[self.next]
            .iter()
            .map(|v| {
                if v.is_empty() {
                    Value::Null
                } else {
                    Value::Text(v.clone())
                }
            })
            .collect();
        self.next += 1;
        self.count += 1;
        Ok(Some(Item::Row(Row {
            row: self.count,
            values,
        })))
    }

    fn name(&self) -> String {
        self.name.clone()
    }
}

/// `abort`: fails the run when more than `threshold` rows arrive, so that
/// nothing is written.
pub struct Abort {
    step: String,
    threshold: u64,
    message: Option<String>,
    seen: u64,
    schema: Schema,
}

impl Abort {
    pub fn new(step: &str, threshold: u64, message: Option<String>) -> Abort {
        Abort {
            step: step.to_string(),
            threshold,
            message,
            seen: 0,
            schema: Schema::new(Vec::new()),
        }
    }
}

impl Transform for Abort {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.schema = input.clone();
        Ok(input.clone())
    }

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        self.seen += 1;
        if self.seen <= self.threshold {
            return Ok(Outcome::Keep(row));
        }
        let what = match &self.message {
            Some(m) => format!("step `{}` stopped the run: {m}", self.step),
            None => format!(
                "step `{}` stopped the run: {} reached it",
                self.step,
                if self.threshold == 0 {
                    "a row".to_string()
                } else {
                    format!("more than {} rows", self.threshold)
                }
            ),
        };
        Err(DataError::new(
            Location::default().with_row(row.row),
            format!(
                "{what} (first row past the limit: {})",
                show(&self.schema, &row, &[])
            ),
        ))
    }
}

/// `column=value, ...` for messages and the log.
fn show(schema: &Schema, row: &Row, only: &[usize]) -> String {
    schema
        .fields
        .iter()
        .zip(&row.values)
        .enumerate()
        .filter(|(i, _)| only.is_empty() || only.contains(i))
        .map(|(_, (f, v))| match v {
            Value::Null => format!("{}=NULL", f.name),
            v => format!("{}={v}", f.name),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// `log`: passes rows on and prints them to standard error.
pub struct Log {
    step: String,
    columns: Vec<String>,
    limit: Option<u64>,
    message: Option<String>,
    schema: Schema,
    only: Vec<usize>,
    printed: u64,
}

impl Log {
    pub fn new(
        step: &str,
        columns: Vec<String>,
        limit: Option<u64>,
        message: Option<String>,
    ) -> Log {
        Log {
            step: step.to_string(),
            columns,
            limit,
            message,
            schema: Schema::new(Vec::new()),
            only: Vec::new(),
            printed: 0,
        }
    }
}

impl Transform for Log {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.only = self
            .columns
            .iter()
            .map(|c| {
                input.index_of(c).ok_or_else(|| {
                    DataError::new(
                        Location::default(),
                        crate::suggest::unknown_column(c, input),
                    )
                })
            })
            .collect::<Result<_, _>>()?;
        self.schema = input.clone();
        Ok(input.clone())
    }

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        if self.limit.is_none_or(|l| self.printed < l) {
            if self.printed == 0
                && let Some(m) = &self.message
            {
                eprintln!("{}: {m}", self.step);
            }
            eprintln!("{}: {}", self.step, show(&self.schema, &row, &self.only));
            self.printed += 1;
        }
        Ok(Outcome::Keep(row))
    }
}

/// `set-variables`: passes rows through and keeps the values of the one
/// row it gets as variables (the workflow gives them to the actions after
/// the pipeline).
pub struct SetVariables {
    step: String,
    columns: Vec<(String, String)>,
    defaults: Vec<(String, String)>,
    at: Vec<usize>,
    out: std::sync::Arc<std::sync::Mutex<Vec<(String, String)>>>,
    seen: u64,
}

impl SetVariables {
    pub fn new(
        step: &str,
        columns: Vec<(String, String)>,
        defaults: Vec<(String, String)>,
        out: std::sync::Arc<std::sync::Mutex<Vec<(String, String)>>>,
    ) -> SetVariables {
        SetVariables {
            step: step.to_string(),
            columns,
            defaults,
            at: Vec::new(),
            out,
            seen: 0,
        }
    }
}

impl Transform for SetVariables {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.at = self
            .columns
            .iter()
            .map(|(c, _)| {
                input.index_of(c).ok_or_else(|| {
                    DataError::new(
                        Location::default(),
                        crate::suggest::unknown_column(c, input),
                    )
                })
            })
            .collect::<Result<_, _>>()?;
        Ok(input.clone())
    }

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        self.seen += 1;
        if self.seen > 1 {
            return Err(DataError::new(
                Location::default().with_row(row.row),
                format!(
                    "step `{}` (set-variables) got more than one row; variables take the values of one row (add a filter, group-by or unique step before it)",
                    self.step
                ),
            ));
        }
        let values: Vec<(String, String)> = self
            .columns
            .iter()
            .zip(&self.at)
            .map(|((_, var), &i)| {
                let v = match &row.values[i] {
                    Value::Null => String::new(),
                    v => v.to_string(),
                };
                (var.clone(), v)
            })
            .collect();
        self.keep(values);
        Ok(Outcome::Keep(row))
    }

    fn finish(&mut self) -> Result<Rows<'_>, DataError> {
        if self.seen == 0 {
            let values = self
                .columns
                .iter()
                .map(|(_, var)| (var.clone(), String::new()))
                .collect();
            self.keep(values);
        }
        Ok(Box::new(std::iter::empty()))
    }
}

impl SetVariables {
    /// Keeps the values, an empty one replaced by its default.
    fn keep(&self, values: Vec<(String, String)>) {
        let mut out = self.out.lock().expect("not poisoned");
        for (var, mut v) in values {
            if v.is_empty()
                && let Some((_, d)) = self.defaults.iter().find(|(k, _)| *k == var)
            {
                v = d.clone();
            }
            match out.iter_mut().find(|(n, _)| *n == var) {
                Some(slot) => slot.1 = v,
                None => out.push((var, v)),
            }
        }
    }
}

/// Rows a pipeline hands to the workflow that runs it (`to-result`): the
/// column names and each row's values as text (NULL is empty).
pub type ResultRows = (Vec<String>, Vec<Vec<String>>);

/// `to-result`: passes rows through and keeps them for the workflow, which
/// gives them to the next pipeline's `from-result` step (Apache Hop's Copy
/// rows to result).
pub struct ToResult {
    step: String,
    columns: Vec<String>,
    out: std::sync::Arc<std::sync::Mutex<Option<ResultRows>>>,
}

impl ToResult {
    pub fn new(step: &str, out: std::sync::Arc<std::sync::Mutex<Option<ResultRows>>>) -> ToResult {
        ToResult {
            step: step.to_string(),
            columns: Vec::new(),
            out,
        }
    }
}

impl Transform for ToResult {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.columns = input.fields.iter().map(|f| f.name.clone()).collect();
        let mut out = self.out.lock().expect("not poisoned");
        match &*out {
            None => *out = Some((self.columns.clone(), Vec::new())),
            Some((cols, _)) if *cols != self.columns => {
                return Err(DataError::new(
                    Location::default(),
                    format!(
                        "step `{}` (to-result) gets columns {} but another to-result step gets {}; the rows handed on need the same columns",
                        self.step,
                        self.columns.join(", "),
                        cols.join(", ")
                    ),
                ));
            }
            Some(_) => {}
        }
        Ok(input.clone())
    }

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        let values = row
            .values
            .iter()
            .map(|v| match v {
                Value::Null => String::new(),
                v => v.to_string(),
            })
            .collect();
        if let Some((_, rows)) = &mut *self.out.lock().expect("not poisoned") {
            rows.push(values);
        }
        Ok(Outcome::Keep(row))
    }
}

/// `detect-empty`: one row of NULLs when no row arrived; nothing otherwise.
#[derive(Default)]
pub struct DetectEmpty {
    width: usize,
    seen: bool,
}

impl Transform for DetectEmpty {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.width = input.fields.len();
        let mut out = input.clone();
        for f in &mut out.fields {
            f.nullable = true;
        }
        Ok(out)
    }

    fn apply(&mut self, _row: Row) -> Result<Outcome, DataError> {
        self.seen = true;
        Ok(Outcome::Skip)
    }

    fn finish(&mut self) -> Result<Rows<'_>, DataError> {
        if self.seen {
            return Ok(Box::new(std::iter::empty()));
        }
        let row = Row {
            row: 1,
            values: vec![Value::Null; self.width],
        };
        Ok(Box::new(std::iter::once(Ok(row))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_repeats_and_nulls() {
        let mut g = GridSource::new(
            "g",
            &["a".into(), "b".into()],
            vec![vec!["1".into(), "".into()], vec!["2".into(), "東京".into()]],
            2,
        );
        let mut got = Vec::new();
        while let Some(Item::Row(r)) = g.next_item().unwrap() {
            got.push(r.values);
        }
        assert_eq!(got.len(), 4);
        assert_eq!(got[0][1], Value::Null);
        assert_eq!(got[3][1], Value::Text("東京".into()));
        let mut none = GridSource::new("g", &["a".into()], vec![vec!["1".into()]], 0);
        assert!(none.next_item().unwrap().is_none());
    }

    #[test]
    fn abort_and_detect_empty() {
        let schema = Schema::new(vec![Field::new("id", DataType::String)]);
        let row = |n: u64| Row {
            row: n,
            values: vec![Value::Text(n.to_string())],
        };
        let mut a = Abort::new("止める", 1, None);
        a.output_schema(&schema).unwrap();
        assert!(matches!(a.apply(row(1)).unwrap(), Outcome::Keep(_)));
        let e = a.apply(row(2)).unwrap_err().to_string();
        assert!(
            e.contains("step `止める` stopped the run: more than 1 rows reached it")
                && e.contains("id=2"),
            "{e}"
        );

        let mut d = DetectEmpty::default();
        d.output_schema(&schema).unwrap();
        assert_eq!(d.finish().unwrap().count(), 1);
        let mut d = DetectEmpty::default();
        d.output_schema(&schema).unwrap();
        assert!(matches!(d.apply(row(1)).unwrap(), Outcome::Skip));
        assert_eq!(d.finish().unwrap().count(), 0);
    }
}

/// Which entries `file-list` lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListTypes {
    Files,
    Folders,
    All,
}

impl ListTypes {
    pub fn parse(s: &str) -> Result<ListTypes, String> {
        match s {
            "files" => Ok(ListTypes::Files),
            "folders" => Ok(ListTypes::Folders),
            "all" => Ok(ListTypes::All),
            _ => Err(format!(
                "`types = \"{s}\"` is not known; use \"files\" (the default), \"folders\" or \"all\""
            )),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            ListTypes::Files => "files",
            ListTypes::Folders => "folders",
            ListTypes::All => "all",
        }
    }
}

/// `file-list`: one row per file (or folder) in `folder` whose name
/// matches `pattern`, sorted by path, with Apache Hop's column names.
pub struct FileListSource {
    schema: Schema,
    rows: std::vec::IntoIter<Vec<Value>>,
    count: u64,
    name: String,
    /// Add each file's text as a `content` column (read row by row).
    content: bool,
}

/// The columns of a `file-list` step.
pub fn file_list_schema() -> Schema {
    let text = |n: &str| Field::new(n, DataType::String);
    Schema::new(vec![
        text("filename"),
        text("short_filename"),
        text("path"),
        text("type"),
        Field::new("size", DataType::Integer),
        Field::new("lastmodifiedtime", DataType::Timestamp),
        text("extension"),
    ])
}

impl FileListSource {
    /// Files in `folder` whose name matches `pattern` (`*`, `?`), or
    /// `regex` (the whole name) when given.
    pub fn open(
        folder: &std::path::Path,
        pattern: &str,
        regex: Option<&regex::Regex>,
        subfolders: bool,
        types: ListTypes,
        fail_if_none: bool,
    ) -> Result<FileListSource, String> {
        Self::open_excluding(
            folder,
            pattern,
            regex,
            None,
            subfolders,
            types,
            fail_if_none,
        )
    }

    /// Like `open`, but omit entries whose names match the supplied exclusion.
    pub fn open_excluding(
        folder: &std::path::Path,
        pattern: &str,
        regex: Option<&regex::Regex>,
        exclude: Option<&regex::Regex>,
        subfolders: bool,
        types: ListTypes,
        fail_if_none: bool,
    ) -> Result<FileListSource, String> {
        let mut found = Vec::new();
        if folder.is_file() {
            // A file named instead of a folder lists itself, as Hop does.
            let parent = folder
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(std::path::Path::new("."));
            walk(parent, pattern, regex, exclude, false, types, &mut found)?;
            found.retain(|p| p.file_name() == folder.file_name());
        } else if folder.is_dir() {
            walk(
                folder, pattern, regex, exclude, subfolders, types, &mut found,
            )?;
        } else {
            return Err(format!("folder {} does not exist", folder.display()));
        }
        found.sort();
        if found.is_empty() && fail_if_none {
            return Err(format!(
                "no {} in {} match `{pattern}`",
                if types == ListTypes::Folders {
                    "folders"
                } else {
                    "files"
                },
                folder.display()
            ));
        }
        let rows: Vec<Vec<Value>> = found
            .into_iter()
            .map(|p| {
                let meta = std::fs::metadata(&p).ok();
                let is_dir = meta.as_ref().is_some_and(|m| m.is_dir());
                let text = |s: Option<&std::ffi::OsStr>| {
                    s.map_or(Value::Null, |s| {
                        Value::Text(s.to_string_lossy().into_owned())
                    })
                };
                let modified = meta
                    .as_ref()
                    .and_then(|m| m.modified().ok())
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map_or(Value::Null, |d| timestamp(d.as_secs() as i64));
                vec![
                    Value::Text(p.display().to_string()),
                    text(p.file_name()),
                    text(p.parent().map(|q| q.as_os_str())),
                    Value::Text(if is_dir { "folder" } else { "file" }.into()),
                    meta.as_ref()
                        .filter(|_| !is_dir)
                        .map_or(Value::Null, |m| Value::Int(m.len() as i64)),
                    modified,
                    if is_dir {
                        Value::Null
                    } else {
                        text(p.extension())
                    },
                ]
            })
            .collect();
        Ok(FileListSource {
            schema: file_list_schema(),
            rows: rows.into_iter(),
            count: 0,
            name: folder.display().to_string(),
            content: false,
        })
    }

    /// Every column of Apache Hop's Get File Names, in its order: also
    /// `exists`, `ishidden` (a leading dot), `isreadable`, `iswriteable`,
    /// `uri` and `rooturi`. Call before [`Self::with_content`].
    pub fn with_hop_columns(mut self) -> FileListSource {
        let flag = |n: &str| Field::new(n, DataType::Boolean);
        let base = std::mem::take(&mut self.schema.fields);
        let [name, short, path, kind, size, modified, extension]: [Field; 7] =
            base.try_into().expect("the columns of a file list");
        self.schema.fields = vec![
            name,
            short,
            path,
            kind,
            flag("exists"),
            flag("ishidden"),
            flag("isreadable"),
            flag("iswriteable"),
            modified,
            size,
            extension,
            Field::new("uri", DataType::String),
            Field::new("rooturi", DataType::String),
        ];
        let rows: Vec<Vec<Value>> = std::mem::take(&mut self.rows)
            .map(|row| {
                let [name, short, path, kind, size, modified, _]: [Value; 7] =
                    row.try_into().expect("the values of a file list");
                let file = std::path::PathBuf::from(match &name {
                    Value::Text(p) => p.as_str(),
                    _ => "",
                });
                let meta = std::fs::metadata(&file).ok();
                // Opening for appending changes nothing; a folder or a pipe
                // cannot be tried this way.
                let writable = meta.as_ref().is_some_and(|m| {
                    if m.is_file() {
                        std::fs::OpenOptions::new().append(true).open(&file).is_ok()
                    } else {
                        !m.permissions().readonly()
                    }
                });
                let readable = meta.as_ref().is_some_and(|m| {
                    (m.is_file() && std::fs::File::open(&file).is_ok())
                        || (m.is_dir() && std::fs::read_dir(&file).is_ok())
                });
                let hidden = file
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with('.'));
                let extension = file.extension().map_or(Value::Null, |x| {
                    Value::Text(x.to_string_lossy().into_owned())
                });
                let absolute = std::path::absolute(&file).unwrap_or_else(|_| file.clone());
                let slashed = absolute.display().to_string().replace('\\', "/");
                let uri = format!("file:///{}", slashed.trim_start_matches('/'));
                vec![
                    name,
                    short,
                    path,
                    kind,
                    Value::Bool(meta.is_some()),
                    Value::Bool(hidden),
                    Value::Bool(readable),
                    Value::Bool(writable),
                    modified,
                    size,
                    extension,
                    Value::Text(uri),
                    Value::Text("file:///".into()),
                ]
            })
            .collect();
        self.rows = rows.into_iter();
        self
    }

    /// Adds a `content` column: the text of each file (UTF-8; a byte order
    /// mark is dropped), NULL for a folder.
    pub fn with_content(mut self) -> FileListSource {
        self.content = true;
        self.schema
            .fields
            .push(Field::new("content", DataType::String));
        self
    }
}

/// A UTC timestamp from seconds since 1970.
fn timestamp(secs: i64) -> Value {
    let (y, m, d) = hoppin_core::period::date_of_days(secs.div_euclid(86_400));
    let rest = secs.rem_euclid(86_400);
    match hoppin_core::date::Date::new(y, m, d) {
        Some(date) => Value::Timestamp(hoppin_core::date::Timestamp {
            date,
            hour: (rest / 3600) as u8,
            minute: (rest % 3600 / 60) as u8,
            second: (rest % 60) as u8,
            nanos: 0,
        }),
        None => Value::Null,
    }
}

fn walk(
    dir: &std::path::Path,
    pattern: &str,
    regex: Option<&regex::Regex>,
    exclude: Option<&regex::Regex>,
    subfolders: bool,
    types: ListTypes,
    out: &mut Vec<std::path::PathBuf>,
) -> Result<(), String> {
    let entries = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for e in entries {
        let e = e.map_err(|e| format!("{}: {e}", dir.display()))?;
        let path = e.path();
        let is_dir = path.is_dir();
        let name = e.file_name().to_string_lossy().into_owned();
        let wanted = match types {
            ListTypes::Files => !is_dir,
            ListTypes::Folders => is_dir,
            ListTypes::All => true,
        };
        let matches = match regex {
            Some(re) => re
                .find(&name)
                .is_some_and(|m| m.start() == 0 && m.end() == name.len()),
            None => crate::workflow::wildcard(pattern, &name),
        };
        if wanted && matches && !exclude.is_some_and(|re| re.is_match(&name)) {
            out.push(path.clone());
        }
        if is_dir && subfolders {
            walk(&path, pattern, regex, exclude, subfolders, types, out)?;
        }
    }
    Ok(())
}

impl RecordSource for FileListSource {
    fn schema(&self) -> &Schema {
        &self.schema
    }

    fn next_item(&mut self) -> Result<Option<Item>, DataError> {
        let Some(mut values) = self.rows.next() else {
            return Ok(None);
        };
        self.count += 1;
        if self.content {
            let text = match &values[0] {
                Value::Text(p) if values[3] == Value::Text("file".into()) => {
                    let bytes = std::fs::read(p).map_err(|e| {
                        DataError::new(
                            hoppin_core::data::Location::default(),
                            format!("cannot read {p}: {e}"),
                        )
                    })?;
                    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
                    match std::str::from_utf8(bytes) {
                        Ok(s) => Value::Text(s.to_string()),
                        Err(_) => {
                            return Err(DataError::new(
                                hoppin_core::data::Location::default(),
                                format!("{p} is not UTF-8 text; `content` reads text files only"),
                            ));
                        }
                    }
                }
                _ => Value::Null,
            };
            values.push(text);
        }
        Ok(Some(Item::Row(Row {
            row: self.count,
            values,
        })))
    }

    fn name(&self) -> String {
        self.name.clone()
    }
}

/// Rows from a Java `.properties` file: `key` and `value`, in file order.
pub struct PropertiesSource {
    schema: Schema,
    rows: std::vec::IntoIter<Vec<Value>>,
    count: u64,
    name: String,
}

impl PropertiesSource {
    pub fn open(file: &std::path::Path, required: bool) -> Result<PropertiesSource, String> {
        let text = match std::fs::read(file) {
            Ok(b) => {
                let b = b.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&b).to_vec();
                String::from_utf8(b).unwrap_or_else(|e| {
                    // Java's own default for .properties files.
                    e.into_bytes().iter().map(|&c| c as char).collect()
                })
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && !required => String::new(),
            Err(e) => return Err(format!("cannot read {}: {e}", file.display())),
        };
        let rows: Vec<Vec<Value>> = parse_properties(&text)
            .into_iter()
            .map(|(k, v)| vec![Value::Text(k), Value::Text(v)])
            .collect();
        Ok(PropertiesSource {
            schema: Schema::new(vec![
                Field::new("key", DataType::String),
                Field::new("value", DataType::String),
            ]),
            rows: rows.into_iter(),
            count: 0,
            name: file.display().to_string(),
        })
    }
}

/// Entries of a `.properties` file, as Java reads them: `#` and `!`
/// comments, `=`, `:` or blanks between key and value, `\` at the end of a
/// line continues it, and `\t`, `\n`, `\uXXXX` escapes. A key given twice
/// keeps its last value, in the place of its first.
pub fn parse_properties(text: &str) -> Vec<(String, String)> {
    // Logical lines.
    let mut lines = Vec::new();
    let mut cur = String::new();
    let mut joining = false;
    for raw in text.lines() {
        let line = if joining {
            raw.trim_start()
        } else {
            let l = raw.trim_start();
            if l.is_empty() || l.starts_with('#') || l.starts_with('!') {
                continue;
            }
            l
        };
        // An odd number of trailing backslashes continues the line.
        let tail = line.chars().rev().take_while(|c| *c == '\\').count();
        if tail % 2 == 1 {
            cur.push_str(&line[..line.len() - 1]);
            joining = true;
        } else {
            cur.push_str(line);
            lines.push(std::mem::take(&mut cur));
            joining = false;
        }
    }
    if joining {
        lines.push(cur);
    }
    fn unescape(s: &str) -> String {
        let mut out = String::new();
        let mut it = s.chars();
        while let Some(c) = it.next() {
            if c != '\\' {
                out.push(c);
                continue;
            }
            match it.next() {
                Some('t') => out.push('\t'),
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('f') => out.push('\u{c}'),
                Some('u') => {
                    let hex: String = it.by_ref().take(4).collect();
                    match u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                        Some(ch) => out.push(ch),
                        None => {
                            out.push('u');
                            out.push_str(&hex);
                        }
                    }
                }
                Some(other) => out.push(other),
                None => {}
            }
        }
        out
    }
    let mut out: Vec<(String, String)> = Vec::new();
    for line in lines {
        // The key ends at the first unescaped `=`, `:` or blank.
        let chars: Vec<(usize, char)> = line.char_indices().collect();
        let mut end = line.len();
        let mut i = 0;
        while i < chars.len() {
            let (pos, c) = chars[i];
            if c == '\\' {
                i += 2;
                continue;
            }
            if c == '=' || c == ':' || c.is_whitespace() {
                end = pos;
                break;
            }
            i += 1;
        }
        let key = unescape(&line[..end]);
        let mut rest = line[end..].trim_start();
        if let Some(r) = rest.strip_prefix(['=', ':']) {
            rest = r.trim_start();
        }
        let value = unescape(rest);
        match out.iter_mut().find(|(k, _)| *k == key) {
            Some(e) => e.1 = value,
            None => out.push((key, value)),
        }
    }
    out
}

impl RecordSource for PropertiesSource {
    fn schema(&self) -> &Schema {
        &self.schema
    }

    fn next_item(&mut self) -> Result<Option<Item>, DataError> {
        Ok(self.rows.next().map(|values| {
            self.count += 1;
            Item::Row(Row {
                row: self.count,
                values,
            })
        }))
    }

    fn name(&self) -> String {
        self.name.clone()
    }
}

#[cfg(test)]
mod properties_tests {
    #[test]
    fn java_properties() {
        let p = super::parse_properties(
            "# comment\n! also\na=1\nb : two words\nc   3\nlong = x\\\n    y\nk\\=e=v\\u00e9\na=last\nempty\n",
        );
        let p: Vec<(&str, &str)> = p.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        assert_eq!(
            p,
            [
                ("a", "last"),
                ("b", "two words"),
                ("c", "3"),
                ("long", "xy"),
                ("k=e", "v\u{e9}"),
                ("empty", ""),
            ]
        );
    }
}

#[cfg(test)]
mod file_list_tests {
    use super::*;

    #[test]
    fn lists_matching_files() {
        let dir = std::env::temp_dir().join(format!("hoppin-fl-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        for f in [
            "売上_202611.csv",
            "売上_202612.csv",
            "memo.txt",
            "sub/売上_202610.csv",
        ] {
            std::fs::write(dir.join(f), "x").unwrap();
        }
        let names = |pattern: &str, sub: bool, types: ListTypes| {
            let mut s = FileListSource::open(&dir, pattern, None, sub, types, false).unwrap();
            let mut v = Vec::new();
            while let Some(Item::Row(r)) = s.next_item().unwrap() {
                v.push(r.values[1].to_string());
            }
            v
        };
        assert_eq!(
            names("売上_*.csv", false, ListTypes::Files),
            ["売上_202611.csv", "売上_202612.csv"]
        );
        assert_eq!(names("売上_*.csv", true, ListTypes::Files).len(), 3);
        assert_eq!(names("*", false, ListTypes::Folders), ["sub"]);
        let e = FileListSource::open(&dir, "*.xlsx", None, false, ListTypes::Files, true)
            .err()
            .unwrap();
        assert!(e.contains("match `*.xlsx`"), "{e}");
        let exclude_all = regex::Regex::new(r"\A(?:.*)\z").unwrap();
        let e = FileListSource::open_excluding(
            &dir,
            "*",
            None,
            Some(&exclude_all),
            true,
            ListTypes::Files,
            true,
        )
        .err()
        .unwrap();
        assert!(e.contains("no files"), "{e}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
