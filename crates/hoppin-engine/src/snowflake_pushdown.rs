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
            sum_columns,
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
            && sum_columns.is_empty()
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
        references: Vec::new(),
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
            references: Vec::new(),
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
#[path = "../tests/unit/snowflake_pushdown_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "../tests/unit/snowflake_pushdown_group_tests.rs"]
mod group_tests;
