//! Conservative Snowflake-to-Snowflake pushdown for projections and aggregates.
//! Unsupported shapes or types always use the normal pipeline executor.
use hoppin_core::data::{DataType, Field, Schema};
use hoppin_snowflake::Executor;
use hoppin_snowflake::replace::{quote_ident, quote_name, quote_str};
use serde::Deserialize;
use std::time::Instant;

use crate::RunReport;

#[cfg(test)]
static EXECUTED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
use crate::definition::{Route, StepKind};
use crate::runner::{Plan, RunOptions, RunResult, StepReport};

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
struct Column {
    name: String,
    #[serde(rename = "type")]
    ty: String,
    precision: Option<u8>,
    scale: Option<u8>,
    length: Option<u64>,
    nullable: String,
}
impl Column {
    fn safe_type(&self) -> Option<DataType> {
        match self.ty.as_str() {
            "NUMBER" => Some(DataType::Decimal {
                precision: self.precision?,
                scale: self.scale?,
            }),
            "TEXT" => {
                self.length?;
                Some(DataType::String)
            }
            "BOOLEAN" => Some(DataType::Boolean),
            _ => None,
        }
    }
    fn field(&self, name: String) -> Option<Field> {
        Some(Field {
            name,
            ty: self.safe_type()?,
            nullable: match self.nullable.as_str() {
                "YES" => true,
                "NO" => false,
                _ => return None,
            },
        })
    }
    fn storage_matches(&self, other: &Column) -> bool {
        self.ty == other.ty
            && match self.ty.as_str() {
                "NUMBER" => self.precision == other.precision && self.scale == other.scale,
                "TEXT" => self.length == other.length,
                "BOOLEAN" => true,
                _ => false,
            }
    }
}

struct Shape<'a> {
    source: &'a str,
    target: &'a str,
}

/// The URL of the first step: pushdown runs on one session, so both ends
/// must be the same connection.
fn input_url(plan: &Plan) -> Option<&String> {
    match &plan.steps.first()?.kind {
        StepKind::DbInput { url, .. } => Some(url),
        _ => None,
    }
}

fn shape<'a>(plan: &'a Plan, opts: &RunOptions) -> Option<Shape<'a>> {
    if opts.progress.is_some()
        || opts.cancel.is_some()
        || opts.capture.is_some()
        || opts.reject_file.is_some()
        || !plan.checkpoints.is_empty()
        || !plan.distribute.is_empty()
        || plan.steps.len() < 2
        || plan.inputs.len() != 1
        || plan.outputs.len() != 1
        || plan.links.len() != plan.steps.len() - 1
    {
        return None;
    }
    if !plan.steps.windows(2).all(|pair| {
        plan.links
            .iter()
            .any(|h| h.from == pair[0].name && h.to == pair[1].name && h.when == Route::Rows)
    }) {
        return None;
    }
    let source = match &plan.steps.first()?.kind {
        StepKind::DbInput {
            url,
            table: Some(table),
            query: None,
            incremental: None,
            ..
        } if hoppin_snowflake::is_url(url) => table.as_str(),
        _ => return None,
    };
    let target = match &plan.steps.last()?.kind {
        StepKind::DbOutput {
            url,
            table,
            truncate: false,
            min_rows: 0,
            work_table: None,
            mode: None,
            keys,
            update,
            stage: None,
            stage_url: None,
            replace_by,
        } if Some(url) == input_url(plan)
            && keys.is_empty()
            && update.is_empty()
            && replace_by.is_empty() =>
        {
            table.as_str()
        }
        _ => return None,
    };
    let transforms = &plan.steps[1..plan.steps.len() - 1];
    for (i, step) in transforms.iter().enumerate() {
        match &step.kind {
            StepKind::Select { .. } | StepKind::Rename { .. } => {}
            StepKind::GroupBy { .. } if i + 1 == transforms.len() => {}
            _ => return None,
        }
    }
    Some(Shape { source, target })
}

/// Metadata queries for exact quoted identifiers. Restrict both endpoints to
/// base tables, not views, whose evaluation may have different side effects.
fn metadata_queries(table: &str) -> Option<(String, String)> {
    let parts: Vec<_> = table.split('.').collect();
    if !(1..=3).contains(&parts.len())
        || parts
            .iter()
            .any(|p| p.is_empty() || p.chars().any(char::is_control))
    {
        return None;
    }
    let (db, schema, name) = match parts.as_slice() {
        [t] => (None, None, *t),
        [s, t] => (None, Some(*s), *t),
        [d, s, t] => (Some(*d), Some(*s), *t),
        _ => return None,
    };
    let prefix = db.map_or(String::new(), |d| format!("{}.", quote_ident(d)));
    let schema = schema.map_or("CURRENT_SCHEMA()".to_string(), quote_str);
    let filter = format!(
        "TABLE_SCHEMA = {schema} AND TABLE_NAME = {}",
        quote_str(name)
    );
    let kind = format!("SELECT TABLE_TYPE FROM {prefix}INFORMATION_SCHEMA.TABLES WHERE {filter}");
    let cols = format!(
        "SELECT TO_JSON(OBJECT_CONSTRUCT_KEEP_NULL('name',COLUMN_NAME,'type',DATA_TYPE,'precision',NUMERIC_PRECISION,'scale',NUMERIC_SCALE,'length',CHARACTER_MAXIMUM_LENGTH,'nullable',IS_NULLABLE)) FROM {prefix}INFORMATION_SCHEMA.COLUMNS WHERE {filter} ORDER BY ORDINAL_POSITION"
    );
    Some((kind, cols))
}

async fn columns<E: Executor>(session: &mut E, table: &str) -> Option<Vec<Column>> {
    let (kind, query) = metadata_queries(table)?;
    let kinds = session.query_strings(&kind).await.ok()??;
    if kinds.as_slice() != ["BASE TABLE"] {
        return None;
    }
    let columns: Vec<Column> = session
        .query_strings(&query)
        .await
        .ok()??
        .iter()
        .map(|r| serde_json::from_str(r))
        .collect::<Result<_, _>>()
        .ok()?;
    if columns.is_empty() {
        return None;
    }
    Some(columns)
}

#[derive(Clone, Debug)]
struct Projection {
    source: Column,
    name: String,
}

/// Match local projections exactly, including simultaneous renames.
fn projected_columns(
    steps: &[crate::definition::StepDef],
    source: &[Column],
) -> Option<Vec<Projection>> {
    if source
        .iter()
        .any(|c| c.safe_type().is_none() || c.field(c.name.clone()).is_none())
    {
        return None;
    }
    let mut fields: Vec<Projection> = source
        .iter()
        .cloned()
        .map(|c| Projection {
            name: c.name.clone(),
            source: c,
        })
        .collect();
    for step in steps {
        match &step.kind {
            StepKind::Select {
                columns,
                keep_unspecified,
            } => {
                if *keep_unspecified {
                    return None;
                }
                fields = columns
                    .iter()
                    .map(|name| fields.iter().find(|f| &f.name == name).cloned())
                    .collect::<Option<Vec<_>>>()?;
            }
            StepKind::Rename { columns } => {
                let input = fields.clone();
                for (old, new) in columns {
                    let index = input.iter().position(|f| &f.name == old)?;
                    fields[index].name = new.clone();
                }
            }
            _ => return None,
        }
    }
    Some(fields)
}

fn projection(plan: &Plan, source: &[Column], target: &[Column]) -> Option<Vec<Projection>> {
    let fields = projected_columns(&plan.steps[1..plan.steps.len() - 1], source)?;
    let mut names = std::collections::HashSet::new();
    // The ordinary path inserts into a LIKE temporary table first. Omitting
    // target columns there and again at the final insert can evaluate their
    // defaults twice. Do not elide that observable behavior.
    if fields.len() != target.len()
        || fields.is_empty()
        || fields.iter().any(|f| !names.insert(&f.name))
    {
        return None;
    }
    for field in &fields {
        let dest = target.iter().find(|c| c.name == field.name)?;
        if !field.source.storage_matches(dest) {
            return None;
        }
    }
    Some(fields)
}

/// A group query uses only operations whose local and Snowflake semantics
/// agree for the checked types. More expressive aggregates fall back.
struct GroupPlan {
    fields: Vec<Field>,
    selects: Vec<String>,
    group_by: Vec<String>,
    has_sum: bool,
}

fn group_plan(plan: &Plan, source: &[Column], target: &[Column]) -> Option<GroupPlan> {
    use crate::blocking::{AggFn, Aggregate};
    let group_index = plan.steps.len().checked_sub(2)?;
    let StepKind::GroupBy {
        group,
        aggregates,
        ignore_field,
        ..
    } = &plan.steps.get(group_index)?.kind
    else {
        return None;
    };
    if ignore_field.is_some() {
        return None;
    }
    let input = projected_columns(&plan.steps[1..group_index], source)?;
    let find = |name: &str| input.iter().find(|f| f.name == name);
    let mut fields = Vec::new();
    let mut selects = Vec::new();
    let mut group_by = Vec::new();
    let mut has_sum = false;
    for name in group {
        let item = find(name)?;
        // Text collation and Hoppin's grouping key encoding need further
        // equivalence work, so only numeric and boolean keys are pushed.
        if !matches!(item.source.ty.as_str(), "NUMBER" | "BOOLEAN") {
            return None;
        }
        let dest = target.iter().find(|c| c.name == *name)?;
        if !item.source.storage_matches(dest) {
            return None;
        }
        fields.push(item.source.field(name.clone())?);
        let value = quote_ident(&item.source.name);
        selects.push(format!("{value} AS {}", quote_ident(name)));
        group_by.push(value);
    }
    for (name, definition) in aggregates {
        let agg = Aggregate::parse(definition).ok()?;
        let dest = target.iter().find(|c| c.name == *name)?;
        let (expression, ty) = match agg.func {
            AggFn::CountRows => {
                if dest.ty != "NUMBER" || dest.scale != Some(0) {
                    return None;
                }
                ("COUNT(*)".to_string(), DataType::Integer)
            }
            AggFn::Count => {
                if dest.ty != "NUMBER" || dest.scale != Some(0) {
                    return None;
                }
                let input = find(agg.column.as_ref()?)?;
                (
                    format!("COUNT({})", quote_ident(&input.source.name)),
                    DataType::Integer,
                )
            }
            AggFn::CountDistinct => {
                if dest.ty != "NUMBER" || dest.scale != Some(0) {
                    return None;
                }
                let input = find(agg.column.as_ref()?)?;
                if !matches!(input.source.ty.as_str(), "NUMBER" | "BOOLEAN") {
                    return None;
                }
                (
                    format!("COUNT(DISTINCT {})", quote_ident(&input.source.name)),
                    DataType::Integer,
                )
            }
            AggFn::Sum => {
                let input = find(agg.column.as_ref()?)?;
                let precision = input.source.precision?;
                if input.source.ty != "NUMBER"
                    || precision > 18
                    || dest.ty != "NUMBER"
                    || dest.scale != input.source.scale
                {
                    return None;
                }
                has_sum = true;
                (
                    format!("SUM({})", quote_ident(&input.source.name)),
                    input.source.safe_type()?,
                )
            }
            _ => return None,
        };
        fields.push(Field {
            name: name.clone(),
            ty,
            nullable: true,
        });
        selects.push(format!("{expression} AS {}", quote_ident(name)));
    }
    let mut seen = std::collections::HashSet::new();
    if fields.is_empty()
        || fields.len() != target.len()
        || fields.iter().any(|f| !seen.insert(&f.name))
    {
        return None;
    }
    Some(GroupPlan {
        fields,
        selects,
        group_by,
        has_sum,
    })
}

/// Materialize groups and their input count in one statement, so the
/// reported counters and output use the same source snapshot. The result is
/// held in session-local tables until the ordinary final transaction commits.
async fn run_group<E: Executor>(
    session: &mut E,
    plan: &Plan,
    shape: &Shape<'_>,
    group: GroupPlan,
    started: Instant,
) -> Result<Option<RunResult>, String> {
    let suffix = fastrand::u64(..);
    let stats_name = format!("HOPPIN_GROUP_{suffix:016X}");
    let stage_name = format!("HOPPIN_STAGE_{suffix:016X}");
    if [shape.source, shape.target].iter().any(|t| {
        let name = t.rsplit('.').next();
        name == Some(stats_name.as_str()) || name == Some(stage_name.as_str())
    }) {
        return Ok(None);
    }
    let mut meta = format!("HOPPIN_SOURCE_ROWS_{suffix:016X}");
    while group.fields.iter().any(|f| f.name == meta) {
        meta.push('_');
    }
    let stats = quote_ident(&stats_name);
    let stage = quote_ident(&stage_name);
    let meta = quote_ident(&meta);
    let grouped = if group.group_by.is_empty() {
        String::new()
    } else {
        format!(" GROUP BY {}", group.group_by.join(", "))
    };
    let create = format!(
        "CREATE TEMPORARY TABLE {stats} AS SELECT {}, SUM(COUNT(*)) OVER() AS {meta} FROM {}{grouped}",
        group.selects.join(", "),
        quote_name(shape.source)
    );
    // This table has no externally visible effects. If Snowflake cannot plan
    // the query, the normal engine can still process the original pipeline.
    if session.execute(&create).await.is_err() {
        return Ok(None);
    }
    let counts_sql =
        format!("SELECT TO_JSON(ARRAY_CONSTRUCT(COUNT(*), COALESCE(MAX({meta}), 0))) FROM {stats}");
    let counts = match session.query_strings(&counts_sql).await {
        Ok(Some(values)) if values.len() == 1 => serde_json::from_str::<[u64; 2]>(&values[0]).ok(),
        _ => None,
    };
    let Some([groups, source_rows]) = counts else {
        return Ok(None);
    };
    // Decimal accumulation in the local engine has a 28-digit bound. At
    // most 10^9 inputs of precision <= 18 need at most 27 digits, even for
    // intermediate sums. Larger inputs fall back before the target is touched.
    if source_rows > i64::MAX as u64 || (group.has_sum && source_rows > 1_000_000_000) {
        return Ok(None);
    }
    session
        .execute(&format!(
            "CREATE TEMPORARY TABLE {stage} LIKE {}",
            quote_name(shape.target)
        ))
        .await
        .map_err(|e| e.to_string())?;
    let names = group
        .fields
        .iter()
        .map(|f| quote_ident(&f.name))
        .collect::<Vec<_>>()
        .join(", ");
    let load = format!("INSERT INTO {stage} ({names}) SELECT {names} FROM {stats}");
    let loaded = session
        .query_i64(&load)
        .await
        .map_err(|e| format!("Snowflake group staging failed; target was not changed: {e}"))?;
    if loaded < 0 || loaded as u64 != groups {
        return Err("Snowflake group staging count differed; target was not changed".into());
    }
    session
        .execute("BEGIN TRANSACTION")
        .await
        .map_err(|e| e.to_string())?;
    let insert = format!(
        "INSERT INTO {} ({names}) SELECT {names} FROM {stage}",
        quote_name(shape.target)
    );
    if let Err(e) = session.execute(&insert).await {
        let _ = session.execute("ROLLBACK").await;
        return Err(format!(
            "Snowflake group pushdown failed; changes rolled back: {e}"
        ));
    }
    if let Err(e) = session.execute("COMMIT").await {
        let _ = session.execute("ROLLBACK").await;
        return Err(format!("Snowflake group pushdown commit failed: {e}"));
    }
    let group_index = plan.steps.len() - 2;
    let steps = plan
        .steps
        .iter()
        .enumerate()
        .map(|(i, step)| {
            let (rows_in, rows_out) = if i < group_index {
                (source_rows, source_rows)
            } else if i == group_index {
                (source_rows, groups)
            } else {
                (groups, groups)
            };
            StepReport {
                name: step.name.clone(),
                kind: step.kind.type_name(),
                rows_in,
                rows_out,
                ..StepReport::default()
            }
        })
        .collect();
    #[cfg(test)]
    EXECUTED.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    eprintln!("Snowflake pushdown: aggregation executed in Snowflake");
    Ok(Some(RunResult {
        inputs: plan.inputs.clone(),
        outputs: plan.outputs.clone(),
        report: RunReport {
            read: source_rows,
            written: groups,
            elapsed: started.elapsed(),
            schema: Schema::new(group.fields),
            ..RunReport::default()
        },
        steps,
        checkpoints: Vec::new(),
        variables: Vec::new(),
        rows: None,
    }))
}

/// Attempt the fast path only before any data is changed. Once INSERT begins,
/// errors are returned and never retried through the normal pipeline.
pub(crate) fn try_run(plan: &Plan, opts: &RunOptions) -> Result<Option<RunResult>, String> {
    // Source and staging normally use separate sessions. Session-dependent
    // masking or row-access policies can therefore change the result if they
    // are combined. Enable only where the operator has verified that neither
    // table has such policies; this is not an automatic safety inference.
    if std::env::var("HOPPIN_SNOWFLAKE_PUSHDOWN").as_deref() != Ok("1") {
        return Ok(None);
    }
    let Some(shape) = shape(plan, opts) else {
        return Ok(None);
    };
    let is_group = matches!(
        plan.steps[plan.steps.len() - 2].kind,
        StepKind::GroupBy { .. }
    );
    // Aggregation also reads the intermediate table for exact counters. An
    // additional opt-in asserts that policies do not filter or mask those
    // intermediate rows; otherwise the existing executor is used.
    if is_group && std::env::var("HOPPIN_SNOWFLAKE_AGGREGATE_PUSHDOWN").as_deref() != Ok("1") {
        return Ok(None);
    }
    let started = Instant::now();
    let Some(url) = input_url(plan) else {
        return Ok(None);
    };
    let Ok(config) = hoppin_snowflake::SnowflakeConfig::from_url(url) else {
        return Ok(None);
    };
    let rt = crate::db_step::runtime()?;
    rt.block_on(async {
        let Ok(mut session) = hoppin_snowflake::connect(&config).await else {
            return Ok(None);
        };
        let Some(source) = columns(&mut session, shape.source).await else {
            return Ok(None);
        };
        let Some(target) = columns(&mut session, shape.target).await else {
            return Ok(None);
        };
        if is_group {
            let Some(group) = group_plan(plan, &source, &target) else {
                return Ok(None);
            };
            return run_group(&mut session, plan, &shape, group, started).await;
        }
        let Some(fields) = projection(plan, &source, &target) else {
            return Ok(None);
        };
        let names = fields
            .iter()
            .map(|f| quote_ident(&f.name))
            .collect::<Vec<_>>()
            .join(", ");
        let values = fields
            .iter()
            .map(|f| quote_ident(&f.source.name))
            .collect::<Vec<_>>()
            .join(", ");
        // Preserve the ordinary output path's temporary table and its
        // policies/defaults. Only the transfer from source to staging is
        // pushed down; the final insert still reads the same kind of table.
        let temp_name = format!("HOPPIN_STAGE_{:016X}", fastrand::u64(..));
        if [shape.source, shape.target]
            .iter()
            .any(|t| t.rsplit('.').next() == Some(temp_name.as_str()))
        {
            return Ok(None);
        }
        let temp = quote_ident(&temp_name);
        session
            .execute(&format!(
                "CREATE TEMPORARY TABLE {temp} LIKE {}",
                quote_name(shape.target)
            ))
            .await
            .map_err(|e| e.to_string())?;
        let load = format!(
            "INSERT INTO {temp} ({names}) SELECT {values} FROM {}",
            quote_name(shape.source)
        );
        let count = session.query_i64(&load).await.map_err(|e| {
            format!("Snowflake pushdown staging failed; target was not changed: {e}")
        })?;
        if count < 0 {
            return Err(
                "Snowflake returned a negative staging count; target was not changed".into(),
            );
        }
        session
            .execute("BEGIN TRANSACTION")
            .await
            .map_err(|e| e.to_string())?;
        let insert = format!(
            "INSERT INTO {} ({names}) SELECT {names} FROM {temp}",
            quote_name(shape.target)
        );
        if let Err(e) = session.execute(&insert).await {
            let _ = session.execute("ROLLBACK").await;
            return Err(format!(
                "Snowflake pushdown failed; changes rolled back: {e}"
            ));
        }
        if let Err(e) = session.execute("COMMIT").await {
            let _ = session.execute("ROLLBACK").await;
            return Err(format!("Snowflake pushdown commit failed: {e}"));
        }
        let count = count as u64;
        let schema = Schema::new(
            fields
                .iter()
                .map(|f| f.source.field(f.name.clone()).expect("checked above"))
                .collect(),
        );
        let steps = plan
            .steps
            .iter()
            .map(|s| StepReport {
                name: s.name.clone(),
                kind: s.kind.type_name(),
                rows_in: count,
                rows_out: count,
                ..StepReport::default()
            })
            .collect();
        #[cfg(test)]
        EXECUTED.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        eprintln!("Snowflake pushdown: projection executed in Snowflake");
        Ok(Some(RunResult {
            inputs: plan.inputs.clone(),
            outputs: plan.outputs.clone(),
            report: RunReport {
                read: count,
                written: count,
                elapsed: started.elapsed(),
                schema,
                ..RunReport::default()
            },
            steps,
            checkpoints: Vec::new(),
            variables: Vec::new(),
            rows: None,
        }))
    })
}

#[cfg(test)]
#[path = "../tests/unit/snowflake_pushdown.rs"]
mod scripted_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::definition::{PipelineDef, parse};
    use crate::runner::Endpoint;

    fn make_plan(def: &PipelineDef) -> Plan {
        let steps = def
            .order()
            .unwrap()
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        Plan {
            base_dir: Default::default(),
            steps,
            links: def.links(),
            distribute: vec![],
            inputs: vec![(def.steps[0].name.clone(), Endpoint::Inline)],
            outputs: vec![(def.steps.last().unwrap().name.clone(), Endpoint::Inline)],
            schemas: vec![],
            checkpoints: vec![],
        }
    }
    fn pipeline(source: &str, target: &str) -> PipelineDef {
        parse(&format!(
            r#"
format = 1
[[steps]]
name = "read"
type = "db-input"
url = "snowflake://"
table = "{source}"
[[steps]]
name = "select"
type = "select"
columns = ["TXT", "ID"]
[[steps]]
name = "rename"
type = "rename"
[steps.columns]
TXT = "NAME"
[[steps]]
name = "write"
type = "db-output"
url = "snowflake://"
table = "{target}"
"#
        ))
        .unwrap()
    }
    fn column(
        name: &str,
        ty: &str,
        precision: Option<u8>,
        scale: Option<u8>,
        length: Option<u64>,
    ) -> Column {
        Column {
            name: name.into(),
            ty: ty.into(),
            precision,
            scale,
            length,
            nullable: "YES".into(),
        }
    }
    fn source_columns() -> Vec<Column> {
        vec![
            column("ID", "NUMBER", Some(38), Some(0), None),
            column("TXT", "TEXT", None, None, Some(200)),
            column("FLAG", "BOOLEAN", None, None, None),
        ]
    }
    fn target_columns() -> Vec<Column> {
        vec![
            column("NAME", "TEXT", None, None, Some(200)),
            column("ID", "NUMBER", Some(38), Some(0), None),
        ]
    }

    #[test]
    fn selects_renames_and_rejects_unsafe_shapes() {
        let plan = make_plan(&pipeline("SOURCE", "TARGET"));
        assert!(shape(&plan, &RunOptions::default()).is_some());
        let fields = projection(&plan, &source_columns(), &target_columns()).unwrap();
        assert_eq!(
            fields
                .iter()
                .map(|f| (&*f.source.name, &*f.name))
                .collect::<Vec<_>>(),
            [("TXT", "NAME"), ("ID", "ID")]
        );
        let mut different = target_columns();
        different[0].length = Some(199);
        assert!(projection(&plan, &source_columns(), &different).is_none());
        let mut extra = target_columns();
        extra.push(column("DEFAULTED", "TEXT", None, None, Some(5)));
        assert!(projection(&plan, &source_columns(), &extra).is_none());
        let mut unsupported = source_columns();
        unsupported.push(column("V", "VARIANT", None, None, None));
        assert!(projection(&plan, &unsupported, &target_columns()).is_none());
        let mut branching = plan.clone();
        branching.links[0].when = Route::False;
        assert!(shape(&branching, &RunOptions::default()).is_none());
        let opts = RunOptions {
            cancel: Some(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(
                false,
            ))),
            ..RunOptions::default()
        };
        assert!(shape(&plan, &opts).is_none());
        let (kind, cols) = metadata_queries("D.S.a'b").unwrap();
        assert!(kind.contains("TABLE_NAME = 'a''b'"));
        assert!(cols.contains("\"D\".INFORMATION_SCHEMA.COLUMNS"));
        assert!(metadata_queries("D..T").is_none());
    }

    #[test]
    fn live_pushdown_matches_normal_execution_and_rolls_back() {
        if std::env::var("HOPPIN_TEST_SNOWFLAKE").as_deref() != Ok("1")
            || std::env::var("HOPPIN_SNOWFLAKE_PUSHDOWN").as_deref() != Ok("1")
        {
            return;
        }
        let config = hoppin_snowflake::SnowflakeConfig::from_env().unwrap();
        let prefix = format!("HOPPIN_PUSH_TEST_{:016X}", fastrand::u64(..));
        let source = format!("{prefix}_SRC");
        let fast = format!("{prefix}_FAST");
        let slow = format!("{prefix}_SLOW");
        let failure = format!("{prefix}_FAIL");
        struct Cleanup {
            config: hoppin_snowflake::SnowflakeConfig,
            tables: Vec<String>,
        }
        impl Drop for Cleanup {
            fn drop(&mut self) {
                if let Ok(rt) = crate::db_step::runtime() {
                    rt.block_on(async {
                        if let Ok(mut s) = hoppin_snowflake::connect(&self.config).await {
                            for table in &self.tables {
                                let _ = s
                                    .execute(&format!("DROP TABLE IF EXISTS {}", quote_name(table)))
                                    .await;
                            }
                        }
                    });
                }
            }
        }
        let _cleanup = Cleanup {
            config: config.clone(),
            tables: vec![source.clone(), fast.clone(), slow.clone(), failure.clone()],
        };
        let rt = crate::db_step::runtime().unwrap();
        let mut session = rt.block_on(hoppin_snowflake::connect(&config)).unwrap();
        for sql in [
            format!(
                "CREATE TABLE {source} (ID NUMBER(38,0) NOT NULL, TXT VARCHAR(200), FLAG BOOLEAN)"
            ),
            format!("CREATE TABLE {fast} (NAME VARCHAR(200), ID NUMBER(38,0))"),
            format!("CREATE TABLE {slow} (NAME VARCHAR(200), ID NUMBER(38,0))"),
            format!("CREATE TABLE {failure} (NAME VARCHAR(200) NOT NULL, ID NUMBER(38,0))"),
            format!(
                "INSERT INTO {source} VALUES (1,'日本語',TRUE),(2,'',FALSE),(3,NULL,NULL),(12345678901234567890123456789012345678,'中文',TRUE)"
            ),
            format!("INSERT INTO {failure} VALUES ('unchanged',99)"),
        ] {
            rt.block_on(session.execute(&sql)).unwrap();
        }
        let fast_def = pipeline(&source, &fast);
        let p = make_plan(&fast_def);
        let result = try_run(&p, &RunOptions::default())
            .unwrap()
            .expect("eligible pipeline must use pushdown");
        assert_eq!(
            (
                result.report.read,
                result.report.written,
                result.report.rejected
            ),
            (4, 4, 0)
        );
        assert_eq!(
            result
                .steps
                .iter()
                .map(|s| (s.rows_in, s.rows_out))
                .collect::<Vec<_>>(),
            vec![(4, 4); 4]
        );
        let slow_opts = RunOptions {
            cancel: Some(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(
                false,
            ))),
            ..RunOptions::default()
        };
        let baseline = crate::runner::run(&pipeline(&source, &slow), &slow_opts).unwrap();
        assert_eq!(result.report.schema, baseline.report.schema);
        assert_eq!(result.steps, baseline.steps);
        assert_eq!((baseline.report.read, baseline.report.written), (4, 4));
        let equal = format!(
            "SELECT COUNT(*) FROM ((SELECT NAME, ID FROM {fast} MINUS SELECT NAME, ID FROM {slow}) UNION ALL (SELECT NAME, ID FROM {slow} MINUS SELECT NAME, ID FROM {fast}))"
        );
        assert_eq!(rt.block_on(session.query_i64(&equal)).unwrap(), 0);
        rt.block_on(session.execute(&format!("DELETE FROM {fast}")))
            .unwrap();
        let before = EXECUTED.load(std::sync::atomic::Ordering::SeqCst);
        let integrated = crate::runner::run(&fast_def, &RunOptions::default()).unwrap();
        assert_eq!(
            EXECUTED.load(std::sync::atomic::Ordering::SeqCst),
            before + 1
        );
        assert_eq!(integrated.report.schema, baseline.report.schema);
        assert_eq!((integrated.report.read, integrated.report.written), (4, 4));
        assert_eq!(rt.block_on(session.query_i64(&equal)).unwrap(), 0);
        let err = try_run(
            &make_plan(&pipeline(&source, &failure)),
            &RunOptions::default(),
        )
        .unwrap_err();
        assert!(err.contains("target was not changed"), "{err}");
        assert_eq!(
            rt.block_on(session.query_i64(&format!(
                "SELECT COUNT(*) FROM {failure} WHERE NAME='unchanged' AND ID=99"
            )))
            .unwrap(),
            1
        );
        rt.block_on(session.execute(&format!("DELETE FROM {source}")))
            .unwrap();
        let empty = try_run(&p, &RunOptions::default())
            .unwrap()
            .expect("empty source is eligible");
        assert_eq!((empty.report.read, empty.report.written), (0, 0));
        rt.block_on(session.execute(&format!("ALTER TABLE {source} ADD COLUMN EXTRA DATE")))
            .unwrap();
        assert!(try_run(&p, &RunOptions::default()).unwrap().is_none());
    }
}

#[cfg(test)]
mod group_tests {
    use super::*;
    use crate::definition::{PipelineDef, parse};
    use crate::runner::Endpoint;

    fn pipeline(source: &str, target: &str, group: bool) -> PipelineDef {
        let keys = if group { "group = [\"K\"]\n" } else { "" };
        parse(&format!(
            r#"
format = 1
[[steps]]
name = "read"
type = "db-input"
url = "snowflake://"
table = "{source}"
[[steps]]
name = "aggregate"
type = "group-by"
{keys}
[steps.aggregates]
ROW_COUNT = "count()"
NONNULL = "count(TXT)"
DISTINCT_AMT = "count_distinct(AMT)"
TOTAL = "sum(AMT)"
[[steps]]
name = "write"
type = "db-output"
url = "snowflake://"
table = "{target}"
"#
        ))
        .unwrap()
    }
    fn plan(def: &PipelineDef) -> Plan {
        Plan {
            base_dir: Default::default(),
            steps: def.order().unwrap().into_iter().cloned().collect(),
            links: def.links(),
            distribute: vec![],
            inputs: vec![("read".into(), Endpoint::Inline)],
            outputs: vec![("write".into(), Endpoint::Inline)],
            schemas: vec![],
            checkpoints: vec![],
        }
    }
    fn col(
        name: &str,
        ty: &str,
        precision: Option<u8>,
        scale: Option<u8>,
        length: Option<u64>,
    ) -> Column {
        Column {
            name: name.into(),
            ty: ty.into(),
            precision,
            scale,
            length,
            nullable: "YES".into(),
        }
    }
    fn source() -> Vec<Column> {
        vec![
            col("K", "NUMBER", Some(10), Some(0), None),
            col("AMT", "NUMBER", Some(18), Some(2), None),
            col("TXT", "TEXT", None, None, Some(200)),
        ]
    }
    fn target() -> Vec<Column> {
        vec![
            col("K", "NUMBER", Some(10), Some(0), None),
            col("ROW_COUNT", "NUMBER", Some(38), Some(0), None),
            col("NONNULL", "NUMBER", Some(38), Some(0), None),
            col("DISTINCT_AMT", "NUMBER", Some(38), Some(0), None),
            col("TOTAL", "NUMBER", Some(38), Some(2), None),
        ]
    }

    #[test]
    fn planner_limits_group_and_aggregate_semantics() {
        let p = plan(&pipeline("SRC", "DST", true));
        assert!(shape(&p, &RunOptions::default()).is_some());
        let g = group_plan(&p, &source(), &target()).unwrap();
        assert!(g.has_sum);
        assert_eq!(g.group_by, ["\"K\""]);
        assert!(g.selects.iter().any(|s| s == "SUM(\"AMT\") AS \"TOTAL\""));
        let mut ignored = p.clone();
        if let StepKind::GroupBy { ignore_field, .. } = &mut ignored.steps[1].kind {
            *ignore_field = Some("SKIP".into());
        } else {
            panic!("expected group-by");
        }
        assert!(group_plan(&ignored, &source(), &target()).is_none());
        let mut text_key = source();
        text_key[0] = col("K", "TEXT", None, None, Some(10));
        assert!(group_plan(&p, &text_key, &target()).is_none());
        let mut wide_sum = source();
        wide_sum[1].precision = Some(19);
        assert!(group_plan(&p, &wide_sum, &target()).is_none());
        let mut wrong_scale = target();
        wrong_scale.last_mut().unwrap().scale = Some(3);
        assert!(group_plan(&p, &source(), &wrong_scale).is_none());
        let mut extra = target();
        extra.push(col("EXTRA", "BOOLEAN", None, None, None));
        assert!(group_plan(&p, &source(), &extra).is_none());
        let mut unsupported = p.clone();
        if let StepKind::GroupBy { aggregates, .. } = &mut unsupported.steps[1].kind {
            aggregates[0].1 = "avg(AMT)".into();
        } else {
            panic!("expected group-by");
        }
        assert!(group_plan(&unsupported, &source(), &target()).is_none());
    }

    #[test]
    fn live_grouping_matches_local_results_and_counts() {
        if std::env::var("HOPPIN_TEST_SNOWFLAKE").as_deref() != Ok("1")
            || std::env::var("HOPPIN_SNOWFLAKE_PUSHDOWN").as_deref() != Ok("1")
            || std::env::var("HOPPIN_SNOWFLAKE_AGGREGATE_PUSHDOWN").as_deref() != Ok("1")
        {
            return;
        }
        let config = hoppin_snowflake::SnowflakeConfig::from_env().unwrap();
        let prefix = format!("HOPPIN_GROUP_TEST_{:016X}", fastrand::u64(..));
        let source = format!("{prefix}_SRC");
        let fast = format!("{prefix}_FAST");
        let slow = format!("{prefix}_SLOW");
        let fast_empty = format!("{prefix}_EF");
        let slow_empty = format!("{prefix}_ES");
        let failed = format!("{prefix}_FAIL");
        struct Cleanup {
            config: hoppin_snowflake::SnowflakeConfig,
            tables: Vec<String>,
        }
        impl Drop for Cleanup {
            fn drop(&mut self) {
                if let Ok(rt) = crate::db_step::runtime() {
                    rt.block_on(async {
                        if let Ok(mut s) = hoppin_snowflake::connect(&self.config).await {
                            for table in &self.tables {
                                let _ = s
                                    .execute(&format!("DROP TABLE IF EXISTS {}", quote_name(table)))
                                    .await;
                            }
                        }
                    });
                }
            }
        }
        let _cleanup = Cleanup {
            config: config.clone(),
            tables: vec![
                source.clone(),
                fast.clone(),
                slow.clone(),
                fast_empty.clone(),
                slow_empty.clone(),
                failed.clone(),
            ],
        };
        let rt = crate::db_step::runtime().unwrap();
        let mut session = rt.block_on(hoppin_snowflake::connect(&config)).unwrap();
        let grouped = "K NUMBER(10,0), ROW_COUNT NUMBER(38,0), NONNULL NUMBER(38,0), DISTINCT_AMT NUMBER(38,0), TOTAL NUMBER(38,2)";
        let ungrouped = "ROW_COUNT NUMBER(38,0), NONNULL NUMBER(38,0), DISTINCT_AMT NUMBER(38,0), TOTAL NUMBER(38,2)";
        for sql in [
            format!("CREATE TABLE {source} (K NUMBER(10,0), AMT NUMBER(18,2), TXT VARCHAR(200))"),
            format!("CREATE TABLE {fast} ({grouped})"),
            format!("CREATE TABLE {slow} ({grouped})"),
            format!("CREATE TABLE {fast_empty} ({ungrouped})"),
            format!("CREATE TABLE {slow_empty} ({ungrouped})"),
            format!(
                "CREATE TABLE {failed} (K NUMBER(10,0), ROW_COUNT NUMBER(38,0), NONNULL NUMBER(38,0), DISTINCT_AMT NUMBER(38,0), TOTAL NUMBER(38,2) NOT NULL)"
            ),
            format!(
                "INSERT INTO {source} VALUES (1,12.30,'日本語'),(1,-2.20,''),(1,12.30,NULL),(2,NULL,NULL),(2,NULL,''),(NULL,7.10,'中文'),(NULL,7.10,'한글')"
            ),
            format!("INSERT INTO {failed} VALUES (99,99,99,99,99.00)"),
        ] {
            rt.block_on(session.execute(&sql)).unwrap();
        }
        let fast_def = pipeline(&source, &fast, true);
        let fast_result = try_run(&plan(&fast_def), &RunOptions::default())
            .unwrap()
            .expect("group should be pushed down");
        let local_opts = RunOptions {
            cancel: Some(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(
                false,
            ))),
            ..RunOptions::default()
        };
        let local = crate::runner::run(&pipeline(&source, &slow, true), &local_opts).unwrap();
        assert_eq!(fast_result.report.schema, local.report.schema);
        assert_eq!(fast_result.steps, local.steps);
        assert_eq!(
            (fast_result.report.read, fast_result.report.written),
            (7, 3)
        );
        let equal = format!(
            "SELECT COUNT(*) FROM ((SELECT * FROM {fast} MINUS SELECT * FROM {slow}) UNION ALL (SELECT * FROM {slow} MINUS SELECT * FROM {fast}))"
        );
        assert_eq!(rt.block_on(session.query_i64(&equal)).unwrap(), 0);
        let error = try_run(
            &plan(&pipeline(&source, &failed, true)),
            &RunOptions::default(),
        )
        .unwrap_err();
        assert!(error.contains("target was not changed"), "{error}");
        assert_eq!(
            rt.block_on(session.query_i64(&format!(
                "SELECT COUNT(*) FROM {failed} WHERE K=99 AND TOTAL=99"
            )))
            .unwrap(),
            1
        );
        rt.block_on(session.execute(&format!("DELETE FROM {source}")))
            .unwrap();
        rt.block_on(session.execute(&format!("DELETE FROM {fast}")))
            .unwrap();
        let empty_groups = try_run(
            &plan(&pipeline(&source, &fast, true)),
            &RunOptions::default(),
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            (empty_groups.report.read, empty_groups.report.written),
            (0, 0)
        );
        let empty = try_run(
            &plan(&pipeline(&source, &fast_empty, false)),
            &RunOptions::default(),
        )
        .unwrap()
        .unwrap();
        let local_empty =
            crate::runner::run(&pipeline(&source, &slow_empty, false), &local_opts).unwrap();
        assert_eq!((empty.report.read, empty.report.written), (0, 1));
        assert_eq!(empty.report.schema, local_empty.report.schema);
        assert_eq!(empty.steps, local_empty.steps);
        let equal_empty = format!(
            "SELECT COUNT(*) FROM ((SELECT * FROM {fast_empty} MINUS SELECT * FROM {slow_empty}) UNION ALL (SELECT * FROM {slow_empty} MINUS SELECT * FROM {fast_empty}))"
        );
        assert_eq!(rt.block_on(session.query_i64(&equal_empty)).unwrap(), 0);
    }
}
