//! Looking rows up in a second input, with explicit ambiguity policies.
use super::*;
use foldhash::fast::RandomState;

struct Entry {
    rows: Vec<Row>,
    count: usize,
    terms: Vec<Option<String>>,
}

/// A bounded reference index; early main rows spill to disk. The legacy
/// first/last path retains one reference row per key and an exact count.
pub struct Lookup {
    keys: Vec<(String, String)>,
    values: Vec<(String, String)>,
    defaults: Vec<(String, String)>,
    lookup_schema: Option<Schema>,
    mi: Vec<usize>,
    li: Vec<usize>,
    vi: Vec<usize>,
    fallback: Vec<Value>,
    table: HashMap<String, Entry, RandomState>,
    blocks: HashMap<String, HashMap<String, Entry, RandomState>, RandomState>,
    bmi: Vec<usize>,
    bli: Vec<usize>,
    reference_ordinal: i64,
    /// The table of a lookup without any option: only the values to add,
    /// and no limit but the memory there is.
    plain: HashMap<String, Vec<Value>, RandomState>,
    complete: bool,
    first: bool,
    options: LookupOptions,
    held: Vec<Row>,
    size: usize,
    index_size: usize,
    budget: usize,
    dir: PathBuf,
    runs: Vec<Run>,
    at: Option<usize>,
    start: Option<usize>,
    end: Option<usize>,
    priority: Option<usize>,
    version: Option<usize>,
}
fn lookup_key(values: &[&Value]) -> String {
    serde_json::to_string(&values.iter().map(|v| key_text(&[v])).collect::<Vec<_>>()).unwrap()
}
fn error(message: impl Into<String>) -> DataError {
    DataError::new(Location::default(), message)
}
fn json(v: &Value) -> serde_json::Value {
    match v {
        Value::Null => serde_json::Value::Null,
        Value::Bool(x) => (*x).into(),
        Value::Int(x) => (*x).into(),
        Value::Decimal(x) => x.parse().unwrap_or_else(|_| x.clone().into()),
        Value::Float(x) => serde_json::Number::from_f64(*x)
            .map(Into::into)
            .unwrap_or(serde_json::Value::Null),
        _ => v.to_string().into(),
    }
}
fn instant(v: &Value) -> Result<Value, DataError> {
    if v.is_null() {
        return Ok(Value::Null);
    }
    cast(v, DataType::Timestamp).map_err(|e| error(format!("temporal lookup: {e}")))
}
impl Lookup {
    pub fn new(
        keys: Vec<(String, String)>,
        values: Vec<(String, String)>,
        defaults: Vec<(String, String)>,
        memory: Option<usize>,
    ) -> Self {
        Self {
            keys,
            values,
            defaults,
            lookup_schema: None,
            mi: vec![],
            li: vec![],
            vi: vec![],
            fallback: vec![],
            table: HashMap::default(),
            blocks: HashMap::default(),
            bmi: vec![],
            bli: vec![],
            reference_ordinal: 0,
            plain: HashMap::default(),
            complete: false,
            first: false,
            options: LookupOptions::default(),
            held: vec![],
            size: 0,
            index_size: 0,
            budget: memory.unwrap_or_else(step_memory),
            dir: std::env::temp_dir(),
            runs: vec![],
            at: None,
            start: None,
            end: None,
            priority: None,
            version: None,
        }
    }
    pub fn keep_first(&mut self, first: bool) {
        self.first = first;
    }
    pub fn options(&mut self, options: LookupOptions) {
        self.options = options;
    }
    /// Whether no option was given, so that a row takes one row's values.
    fn is_plain(&self) -> bool {
        self.options == LookupOptions::default()
    }
    fn add_plain(&self, mut row: Row) -> Row {
        let key: Vec<&Value> = self.mi.iter().map(|&i| &row.values[i]).collect();
        let values = self.plain.get(&key_text(&key)).unwrap_or(&self.fallback);
        row.values.extend(values.iter().cloned());
        row
    }
    fn mode(&self) -> MatchMode {
        self.options.mode.unwrap_or(if self.first {
            MatchMode::First
        } else {
            MatchMode::Last
        })
    }
    fn count_column(&self) -> Option<&str> {
        self.options
            .match_count
            .as_deref()
            .or_else(|| (self.mode() == MatchMode::Count).then_some("match_count"))
    }
    fn compact(&self) -> bool {
        self.at.is_none()
            && matches!(
                self.mode(),
                MatchMode::First
                    | MatchMode::Last
                    | MatchMode::Count
                    | MatchMode::Error
                    | MatchMode::UniqueOnly
            )
    }
    fn matches<'a>(&'a self, row: &Row) -> Result<(Vec<&'a Row>, usize, f64), DataError> {
        let key: Vec<_> = self.mi.iter().map(|&i| &row.values[i]).collect();
        // Preserve Hop stream lookup equality by default; callers can disable NULL matches.
        if self.options.nulls_equal == Some(false)
            && (key.iter().any(|v| v.is_null())
                || self.bmi.iter().any(|&i| row.values[i].is_null()))
        {
            return Ok((vec![], 0, 0.0));
        }
        let mut candidates = vec![];
        let mut count = 0;
        let mut best = 0.0;
        if let Some(threshold) = self.options.fuzzy_threshold {
            let mut remaining = crate::fuzzy::WORK;
            let block = lookup_key(&self.bmi.iter().map(|&i| &row.values[i]).collect::<Vec<_>>());
            if block.len() > 65536 {
                return Err(error("lookup blocking key exceeds 64 KiB"));
            }
            let terms = crate::fuzzy::terms(
                self.mi.iter().map(|&i| {
                    if row.values[i].is_null() {
                        None
                    } else {
                        Some(row.values[i].to_string())
                    }
                }),
                self.options.fuzzy_normalize,
            )
            .map_err(error)?;
            if let Some(entries) = self.blocks.get(&block) {
                if let Some(exact) = entries.get(&serde_json::to_string(&terms).unwrap()) {
                    candidates.extend(exact.rows.iter());
                    count = exact.count;
                    best = 1.0;
                } else if threshold < 1.0 {
                    let query = crate::fuzzy::Query::new(&terms, threshold);
                    for entry in entries.values() {
                        let Some(score) =
                            query.score(&entry.terms, &mut remaining).map_err(error)?
                        else {
                            continue;
                        };
                        if score >= threshold {
                            if score > best {
                                candidates.clear();
                                count = 0;
                                best = score;
                            }
                            if score == best {
                                candidates.extend(entry.rows.iter());
                                count += entry.count;
                            }
                        }
                    }
                }
            }
            // First/last and priority ties follow actual eligible reference order,
            // including streams whose row numbers restart in each source file.
            candidates
                .sort_by(|a, b| cmp_values(a.values.last().unwrap(), b.values.last().unwrap()));
        } else if let Some(entry) = self.table.get(&lookup_key(&key)) {
            candidates.extend(entry.rows.iter());
            count = entry.count;
            best = 1.0;
        }
        if let Some(at) = self.at {
            let at = instant(&row.values[at])?;
            if at.is_null() {
                return Ok((vec![], 0, 0.0));
            }
            candidates.retain(|r| {
                let start = &r.values[self.lookup_schema.as_ref().unwrap().len()];
                cmp_values(start, &at) != Ordering::Greater
                    && (self.end.is_none()
                        || r.values[self.lookup_schema.as_ref().unwrap().len() + 1].is_null()
                        || cmp_values(
                            &at,
                            &r.values[self.lookup_schema.as_ref().unwrap().len() + 1],
                        ) == Ordering::Less)
            });
            if self.end.is_none() {
                // As-of join: the latest effective start at or before the event.
                if let Some(latest) = candidates
                    .iter()
                    .map(|r| &r.values[self.lookup_schema.as_ref().unwrap().len()])
                    .max_by(|a, b| cmp_values(a, b))
                {
                    candidates.retain(|r| {
                        cmp_values(
                            &r.values[self.lookup_schema.as_ref().unwrap().len()],
                            latest,
                        ) == Ordering::Equal
                    });
                }
            }
            count = candidates.len();
        }
        Ok((candidates, count, best))
    }
    fn rows(&self, row: Row) -> Result<Vec<Row>, DataError> {
        let (mut found, count, score) = self.matches(&row)?;
        let mode = self.mode();
        if count > 1 && mode == MatchMode::Error {
            return Err(error(format!("lookup row {}: {count} matches", row.row)));
        }
        let ambiguous = count > 1 && mode == MatchMode::UniqueOnly;
        if count == 0 || ambiguous {
            match self.options.unmatched {
                Unmatched::Error => {
                    return Err(error(format!(
                        "lookup row {}: {}",
                        row.row,
                        if ambiguous {
                            "ambiguous match"
                        } else {
                            "no match"
                        }
                    )));
                }
                Unmatched::Skip => return Ok(vec![]),
                Unmatched::Default => {}
            }
        }
        if let Some(p) = self.priority.filter(|_| mode == MatchMode::Priority) {
            found.sort_by(|a, b| {
                let c = cmp_values(&a.values[p], &b.values[p]);
                if self.options.priority_desc {
                    c.reverse()
                } else {
                    c
                }
            });
        }
        let selected: Vec<Option<&Row>> = if ambiguous || found.is_empty() {
            vec![None]
        } else {
            match mode {
                MatchMode::All => found.iter().copied().map(Some).collect(),
                MatchMode::Last => vec![found.last().copied()],
                _ => vec![found.first().copied()],
            }
        };
        // Outcome::Many owns its batch: reject explosive fan-out before cloning
        // a large main row for every reference match.
        let projected = if mode == MatchMode::Collect {
            found
                .iter()
                .map(|r| {
                    self.vi
                        .iter()
                        .map(|&i| crate::spill::value_size(&r.values[i]).saturating_mul(6))
                        .sum::<usize>()
                })
                .sum::<usize>()
        } else {
            selected
                .iter()
                .map(|r| {
                    r.map_or(0, |r| {
                        self.vi
                            .iter()
                            .map(|&i| crate::spill::value_size(&r.values[i]))
                            .sum::<usize>()
                    })
                })
                .sum::<usize>()
        };
        let metadata = if self.options.matched_key.is_some() {
            selected
                .iter()
                .flatten()
                .map(|r| {
                    self.li
                        .iter()
                        .map(|&i| crate::spill::value_size(&r.values[i]).saturating_mul(6))
                        .fold(64usize, usize::saturating_add)
                })
                .fold(0usize, usize::saturating_add)
        } else {
            0
        };
        let estimated = row_size(&row)
            .saturating_mul(selected.len())
            .saturating_add(projected)
            .saturating_add(metadata)
            .saturating_add(selected.len().saturating_mul(128));
        if estimated > DEFAULT_MEMORY {
            return Err(error(
                "lookup expansion exceeds 256 MiB; use a join or partition the input",
            ));
        }
        let mut result = Vec::with_capacity(selected.len());
        for selected in selected {
            let mut out = row.clone();
            if mode != MatchMode::Count {
                if mode == MatchMode::Collect {
                    for &i in &self.vi {
                        out.values.push(Value::Text(
                            serde_json::to_string(
                                &found.iter().map(|r| json(&r.values[i])).collect::<Vec<_>>(),
                            )
                            .unwrap(),
                        ));
                    }
                } else {
                    out.values.extend(
                        selected
                            .map(|r| self.vi.iter().map(|&i| r.values[i].clone()).collect())
                            .unwrap_or_else(|| self.fallback.clone()),
                    );
                }
            }
            if self.options.match_status.is_some() {
                out.values.push(Value::Text(
                    if count == 0 {
                        "unmatched"
                    } else if count > 1 {
                        "multiple"
                    } else {
                        "matched"
                    }
                    .into(),
                ));
            }
            if self.count_column().is_some() {
                out.values.push(Value::Int(count as i64));
            }
            if self.options.matched_key.is_some() {
                out.values.push(
                    selected
                        .map(|r| {
                            Value::Text(
                                serde_json::to_string(
                                    &self
                                        .li
                                        .iter()
                                        .map(|&i| json(&r.values[i]))
                                        .collect::<Vec<_>>(),
                                )
                                .unwrap(),
                            )
                        })
                        .unwrap_or(Value::Null),
                );
            }
            if self.options.match_score.is_some() {
                out.values.push(if count == 0 {
                    Value::Null
                } else {
                    Value::Float(score)
                });
            }
            result.push(out);
        }
        Ok(result)
    }
}
impl Transform for Lookup {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.options.validate().map_err(error)?;
        let look = self
            .lookup_schema
            .clone()
            .ok_or_else(|| error("a lookup needs a second input"))?;
        let (main, other): (Vec<String>, Vec<String>) = self.keys.iter().cloned().unzip();
        self.mi = index(&main, input, "main input")?;
        self.li = index(&other, &look, "lookup input")?;
        same_types(input, &self.mi, &look, &self.li, ("main", "lookup"))?;
        if self.options.fuzzy_threshold.is_some()
            && self.mi.iter().zip(&self.li).any(|(&i, &j)| {
                input.fields[i].ty != DataType::String || look.fields[j].ty != DataType::String
            })
        {
            return Err(error("fuzzy lookup keys must be strings"));
        }
        let (main_block, reference_block): (Vec<_>, Vec<_>) =
            self.options.block_by.iter().cloned().unzip();
        self.bmi = index(&main_block, input, "main blocking input")?;
        self.bli = index(&reference_block, &look, "reference blocking input")?;
        same_types(
            input,
            &self.bmi,
            &look,
            &self.bli,
            ("main block", "reference block"),
        )?;
        let idx = |s: &Option<String>, schema: &Schema| -> Result<Option<usize>, DataError> {
            s.as_ref()
                .map(|s| {
                    schema
                        .index_of(s)
                        .ok_or_else(|| missing(s, schema, "lookup policy"))
                })
                .transpose()
        };
        self.at = idx(&self.options.as_of, input)?;
        self.start = idx(&self.options.valid_from, &look)?;
        self.end = idx(&self.options.valid_to, &look)?;
        self.priority = idx(&self.options.priority, &look)?;
        self.version = idx(&self.options.version_column, &look)?;
        let (from, to): (Vec<String>, Vec<String>) = self.values.iter().cloned().unzip();
        self.vi = index(&from, &look, "lookup input")?;
        let mut fields = input.fields.clone();
        self.fallback.clear();
        let mut push = |name: &str, ty, from: Option<&str>| -> Result<(), DataError> {
            if name.is_empty() || fields.iter().any(|f| f.name == name) {
                return Err(error(match (name, from) {
                    ("", _) => "a lookup output column needs a name".to_string(),
                    (_, Some(from)) => format!(
                        "the main input already has a column `{name}`; give the looked-up column another name, for example values = {{ \"{from}\" = \"{name}_2\" }}"
                    ),
                    (_, None) => format!(
                        "there is already a column `{name}`; give the lookup's column another name"
                    ),
                }));
            }
            fields.push(Field::new(name, ty));
            Ok(())
        };
        for (&i, name) in self.vi.iter().zip(&to) {
            let ty = look.fields[i].ty;
            self.fallback
                .push(match self.defaults.iter().find(|(c, _)| c == name) {
                    Some((_, text)) => cast(&Value::Text(text.clone()), ty)
                        .map_err(|e| error(format!("column `{name}` is {ty}: the default {e}")))?,
                    None => Value::Null,
                });
            if self.mode() != MatchMode::Count {
                push(
                    name,
                    if self.mode() == MatchMode::Collect {
                        DataType::String
                    } else {
                        ty
                    },
                    Some(&look.fields[i].name),
                )?;
            }
        }
        for (c, _) in &self.defaults {
            if !to.contains(c) {
                let known = Schema::new(
                    to.iter()
                        .map(|n| Field::new(n.clone(), DataType::String))
                        .collect(),
                );
                return Err(missing(c, &known, "defaults"));
            }
        }
        if let Some(c) = &self.options.match_status {
            push(c, DataType::String, None)?;
        }
        if let Some(c) = self.count_column() {
            push(c, DataType::Integer, None)?;
        }
        if let Some(c) = &self.options.matched_key {
            push(c, DataType::String, None)?;
        }
        if let Some(c) = &self.options.match_score {
            push(c, DataType::Float, None)?;
        }
        Ok(Schema::new(fields))
    }
    fn second_input(&mut self, schema: &Schema) -> Result<(), DataError> {
        self.lookup_schema = Some(schema.clone());
        Ok(())
    }
    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        if self.complete {
            if self.is_plain() {
                return Ok(Outcome::Keep(self.add_plain(row)));
            }
            return Ok(match self.rows(row)? {
                v if v.is_empty() => Outcome::Skip,
                mut v if v.len() == 1 => Outcome::Keep(v.remove(0)),
                v => Outcome::Many(v),
            });
        }
        self.size += row_size(&row);
        self.held.push(row);
        if self.size > self.budget {
            self.runs
                .push(Run::write(&self.dir, "lookup", self.held.drain(..))?);
            self.size = 0;
        }
        Ok(Outcome::Hold)
    }
    fn apply_second(&mut self, mut row: Row) -> Result<(), DataError> {
        if self.is_plain() {
            let key: Vec<&Value> = self.li.iter().map(|&i| &row.values[i]).collect();
            let key = key_text(&key);
            if !self.first || !self.plain.contains_key(&key) {
                let values = self.vi.iter().map(|&i| row.values[i].clone()).collect();
                self.plain.insert(key, values);
            }
            return Ok(());
        }
        if self.version.is_some_and(|i| {
            self.options.reference_version.as_deref() != Some(row.values[i].to_string().as_str())
        }) {
            return Ok(());
        }
        if self.options.nulls_equal == Some(false)
            && (self.li.iter().any(|&i| row.values[i].is_null())
                || self.bli.iter().any(|&i| row.values[i].is_null()))
        {
            return Ok(());
        }
        if let Some(i) = self.start {
            let start = instant(&row.values[i])?;
            if start.is_null() {
                return Err(error("temporal lookup valid-from must not be NULL"));
            }
            let end = self
                .end
                .map(|j| instant(&row.values[j]))
                .transpose()?
                .unwrap_or(Value::Null);
            if !end.is_null() && cmp_values(&start, &end) != Ordering::Less {
                return Err(error("temporal lookup needs valid-from < valid-to"));
            }
            row.values.push(start);
            row.values.push(end);
        }
        let fuzzy = self.options.fuzzy_threshold.is_some();
        let terms = if fuzzy {
            crate::fuzzy::terms(
                self.li.iter().map(|&i| {
                    if row.values[i].is_null() {
                        None
                    } else {
                        Some(row.values[i].to_string())
                    }
                }),
                self.options.fuzzy_normalize,
            )
            .map_err(error)?
        } else {
            vec![]
        };
        let key = if fuzzy {
            serde_json::to_string(&terms).unwrap()
        } else {
            lookup_key(&self.li.iter().map(|&i| &row.values[i]).collect::<Vec<_>>())
        };
        let block = lookup_key(&self.bli.iter().map(|&i| &row.values[i]).collect::<Vec<_>>());
        if block.len() > 65536 {
            return Err(error("lookup blocking key exceeds 64 KiB"));
        }
        if fuzzy {
            self.reference_ordinal = self
                .reference_ordinal
                .checked_add(1)
                .ok_or_else(|| error("reference row ordinal overflow"))?;
            row.values.push(Value::Int(self.reference_ordinal));
        }
        let compact = self.compact();
        let mode = self.mode();
        let bytes = row_size(&row);
        let mut delta = bytes
            + key.len()
            + 128
            + terms.len() * std::mem::size_of::<Option<String>>()
            + terms.iter().flatten().map(String::len).sum::<usize>();
        let table = if fuzzy {
            if !self.blocks.contains_key(&block) {
                delta = delta.saturating_add(block.len() + 96);
            }
            self.blocks.entry(block).or_default()
        } else {
            &mut self.table
        };
        if let Some(entry) = table.get_mut(&key) {
            entry.count = entry
                .count
                .checked_add(1)
                .ok_or_else(|| error("lookup match count overflow"))?;
            if compact {
                if mode == MatchMode::Last {
                    self.index_size = self.index_size.saturating_sub(row_size(&entry.rows[0]));
                    delta = bytes;
                    entry.rows[0] = row;
                } else {
                    delta = 0;
                }
            } else {
                entry.rows.push(row);
                delta = bytes;
            }
        } else {
            if fuzzy
                && self.options.fuzzy_threshold.is_some_and(|v| v < 1.0)
                && table.len() >= crate::fuzzy::MAX_KEYS
            {
                return Err(error(
                    "fuzzy lookup block exceeds 10000 reference keys; use narrower block-by groups",
                ));
            }
            table.insert(
                key,
                Entry {
                    rows: vec![row],
                    count: 1,
                    terms,
                },
            );
        }
        self.index_size = self.index_size.saturating_add(delta);
        if self.index_size
            > self
                .options
                .reference_memory
                .as_deref()
                .map(crate::spill::parse_memory)
                .transpose()
                .map_err(error)?
                .unwrap_or_else(step_memory)
        {
            return Err(error(
                "lookup reference index exceeds memory; raise reference-memory or use a join / partition the reference input",
            ));
        }
        Ok(())
    }
    fn second_done(&mut self) -> Result<Rows<'_>, DataError> {
        if !self.options.allow_overlaps && self.start.is_some() && self.end.is_some() {
            let start = self.lookup_schema.as_ref().unwrap().len();
            let end = start + 1;
            for entry in self.table.values() {
                let mut ordered = entry.rows.iter().collect::<Vec<_>>();
                ordered.sort_by(|a, b| cmp_values(&a.values[start], &b.values[start]));
                for pair in ordered.windows(2) {
                    if pair[0].values[end].is_null()
                        || cmp_values(&pair[1].values[start], &pair[0].values[end])
                            == Ordering::Less
                    {
                        return Err(error(
                            "temporal lookup contains overlapping validity intervals; correct the reference or set allow-overlaps = true",
                        ));
                    }
                }
            }
        }
        self.complete = true;
        let held = std::mem::take(&mut self.held);
        let runs = std::mem::take(&mut self.runs);
        let this = &*self;
        if this.is_plain() {
            return Ok(replay(runs, held, move |r| this.add_plain(r)));
        }
        Ok(Box::new(replay(runs, held, |r| r).flat_map(
            move |r| match r.and_then(|r| this.rows(r)) {
                Ok(rows) => rows.into_iter().map(Ok).collect::<Vec<_>>(),
                Err(e) => vec![Err(e)],
            },
        )))
    }
    fn finish(&mut self) -> Result<Rows<'_>, DataError> {
        if self.complete {
            Ok(Box::new(std::iter::empty()))
        } else {
            self.second_done()
        }
    }
}
