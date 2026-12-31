//! Database steps.

use super::*;

pub(super) fn step(
    s: &Step,
    notes: &mut Vec<String>,
    db: &mut DbCtx,
) -> Result<Vec<StepDef>, String> {
    match s.type_id.as_str() {
        "TableInput" => table_input_step(s, notes, db),
        "DBJoin" => db_join_step(s, notes, db),
        "Sequence" => db_sequence_step(s, notes, db),
        "ExecSql" | "ExecSQL" => exec_sql_step(s, notes, db),
        "ExecSqlRow" => exec_sql_row_step(s, notes, db),
        "PgVectorUpsert" => pgvector_upsert_step(s, notes, db),
        "CrateDBBulkLoader" => cratedb_loader_step(s, notes, db),
        "DBLookup" => db_lookup_step(s, notes, db),
        "CombinationLookup" => combination_lookup_step(s, notes, db),
        "DimensionLookup" => dimension_lookup_step(s, notes, db),
        "TableOutput" => table_output_step(s, notes, db),
        "PGBulkLoader" | "MySqlBulkLoader" | "MsSqlServerBulkLoader" => {
            pg_bulk_loader_step(s, notes, db)
        }
        "SnowflakeBulkLoader" => snowflake_bulk_loader_step(s, notes, db),
        "InsertUpdate" | "Update" | "Delete" | "SynchronizeAfterMerge" => {
            insert_update_step(s, notes, db)
        }
        other => unreachable!("`{other}` is imported elsewhere"),
    }
}

fn table_input_step(
    s: &Step,
    notes: &mut Vec<String>,
    db: &mut DbCtx,
) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let one = |kind: StepKind| {
        Ok(vec![StepDef {
            name: s.name.clone(),
            kind,
            note: None,
        }])
    };
    let mut note = |text: String| notes.push(format!("{}: {text}", s.name));
    let conn = s
        .connection
        .as_deref()
        .ok_or("no database connection is set")?;
    let sql = e.text_of("sql").unwrap_or("").trim().to_string();
    if sql.is_empty() {
        return Err("the SQL is empty".into());
    }
    if e.text_of("lookup").is_some_and(|l| !l.trim().is_empty()) {
        if yes(e, "execute_each_row") != Some(true) {
            note(
                "the query runs once per incoming row (Hop reads one row for the `?` values)"
                    .into(),
            );
        }
        if yes(e, "variables_active") == Some(false) && sql.contains("${") {
            note("Hop did not replace variables in this query, Hoppin does".into());
        }
        let url = db.url(conn, notes)?;
        return one(StepKind::DbQuery(Box::new(
            hoppin_engine::db_query::DbQueryOptions {
                url,
                query: sql,
                params: vec!["*".into()],
                drop_input: true,
                ..Default::default()
            },
        )));
    }
    if let Some(l) = e.text_of("limit").filter(|l| !matches!(*l, "" | "0")) {
        note(format!(
            "the row limit ({l}) is not carried over; add LIMIT to the query"
        ));
    }
    if yes(e, "variables_active") == Some(false) && sql.contains("${") {
        note("Hop did not replace variables in this query, Hoppin does".into());
    }
    let url = db.url(conn, notes)?;
    one(StepKind::DbInput {
        url,
        query: Some(sql),
        table: None,
        incremental: None,
        incremental_key: Vec::new(),
        lookback: None,
        nulls_every_run: false,
    })
}

fn db_join_step(s: &Step, notes: &mut Vec<String>, db: &mut DbCtx) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let one = |kind: StepKind| {
        Ok(vec![StepDef {
            name: s.name.clone(),
            kind,
            note: None,
        }])
    };
    let mut note = |text: String| notes.push(format!("{}: {text}", s.name));
    let conn = s
        .connection
        .as_deref()
        .ok_or("no database connection is set")?;
    if e.text_of("sql_from_file")
        .is_some_and(|f| !f.trim().is_empty())
    {
        return Err("SQL read from a file is not supported yet; paste the query".into());
    }
    let sql = e.text_of("sql").unwrap_or("").trim().to_string();
    if sql.is_empty() {
        return Err("the SQL is empty".into());
    }
    let params = e
        .child("parameter")
        .map(|p| {
            p.children_named("field")
                .filter_map(|f| f.text_of("name").map(|n| n.trim().to_string()))
                .filter(|n| !n.is_empty())
                .collect()
        })
        .unwrap_or_default();
    if let Some(l) = e
        .text_of("rowlimit")
        .filter(|l| !matches!(l.trim(), "" | "0"))
    {
        note(format!(
            "the row limit ({l}) is not carried over; add LIMIT to the query"
        ));
    }
    if yes(e, "replace_vars") == Some(false) && sql.contains("${") {
        note("Hop did not replace variables in this query, Hoppin does".into());
    }
    let url = db.url(conn, notes)?;
    one(StepKind::DbQuery(Box::new(
        hoppin_engine::db_query::DbQueryOptions {
            url,
            query: sql,
            params,
            outer: yes(e, "outer_join") == Some(true),
            ..Default::default()
        },
    )))
}

fn exec_sql_step(
    s: &Step,
    notes: &mut Vec<String>,
    db: &mut DbCtx,
) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let one = |kind: StepKind| {
        Ok(vec![StepDef {
            name: s.name.clone(),
            kind,
            note: None,
        }])
    };
    let mut note = |text: String| notes.push(format!("{}: {text}", s.name));
    let each = yes(e, "execute_each_row") == Some(true);
    let conn = s
        .connection
        .as_deref()
        .ok_or("no database connection is set")?;
    let sql = match e
        .text_of("sql_from_file")
        .map(str::trim)
        .filter(|f| !f.is_empty())
    {
        Some(f) => {
            let path = db
                .project
                .resolve_path(f, db.folder)
                .ok_or_else(|| format!("the SQL file {f} uses a variable without a value"))?;
            let text = std::fs::read_to_string(&path)
                .map_err(|err| format!("cannot read the SQL file {}: {err}", path.display()))?;
            note(format!(
                "the SQL was copied from {f}; edit `query` when the file changes"
            ));
            text
        }
        None => e.raw_text_of("sql").unwrap_or("").to_string(),
    };
    if sql.trim().is_empty() {
        return Err("the SQL is empty".into());
    }
    let truncate = regex::Regex::new(
                r#"(?i)^\s*TRUNCATE\s+(?:TABLE\s+)?((?:"(?:[^"]|"")+"|[a-z_][\w$]*)(?:\.(?:"(?:[^"]|"")+"|[a-z_][\w$]*))*)\s*;?\s*$"#,
            ).expect("static TRUNCATE recognizer");
    if let Some(target) = truncate.captures(&sql).and_then(|captures| captures.get(1)) {
        note(format!(
            "standalone TRUNCATE clears every row of {}",
            target.as_str()
        ));
    }
    let params: Vec<String> = e
        .child("arguments")
        .map(|p| {
            p.children_named("argument")
                .filter_map(|f| f.text_of("name").map(|n| n.trim().to_string()))
                .filter(|n| !n.is_empty())
                .collect()
        })
        .unwrap_or_default();
    if yes(e, "set_params") != Some(true) && !params.is_empty() {
        return Err(
            "arguments written into the SQL as text (not as `?` values) are not supported yet"
                .into(),
        );
    }
    let count = |k: &str| {
        e.text_of(k)
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_string)
    };
    let url = db.url(conn, notes)?;
    let snowflake = db
        .urls
        .iter()
        .any(|(key, value)| value == "snowflake://" && url == format!("${{{key}}}"));
    let single_statement = yes(e, "single_statement") == Some(true);
    if single_statement && !snowflake && sql.contains("$$") {
        return Err("dollar-quoted ExecSQL needs a resolved Snowflake connection".into());
    }
    if snowflake
        && (!params.is_empty() && single_statement
            || ["insert_field", "update_field", "delete_field", "read_field"]
                .iter()
                .any(|key| count(key).is_some()))
    {
        return Err("Snowflake ExecSQL cannot import bound arguments in single-statement mode or row-count columns".into());
    }
    let mut o = hoppin_engine::db_query::DbQueryOptions {
        url,
        query: sql,
        params,
        execute: true,
        single_statement: snowflake && single_statement,
        literal_sql: yes(e, "replace_variables")
            .or_else(|| yes(e, "variable_substitution"))
            .is_some_and(|replace| !replace),
        inserted: count("insert_field"),
        updated: count("update_field"),
        deleted: count("delete_field"),
        read: count("read_field"),
        ..Default::default()
    };
    if each {
        return one(StepKind::DbQuery(Box::new(o)));
    }
    // Once, before any row: Hop sends one row with the counts.
    if !o.params.is_empty() {
        return Err("arguments need “execute for each row”".into());
    }
    o.drop_input = true;
    if db.fed.contains(&s.name) {
        if !db.once_triggers.contains(&s.name) {
            return Err(
                "one-time ExecSQL needs a single un-fed RowGenerator with no fields and limit = 1"
                    .into(),
            );
        }
        return one(StepKind::DbQuery(Box::new(o)));
    }
    Ok(vec![
        StepDef {
            name: named(&s.name, "start"),
            kind: StepKind::DataGrid {
                columns: vec!["start".into()],
                rows: vec![vec!["1".into()]],
                repeat: 1,
            },
            note: None,
        },
        StepDef {
            name: s.name.clone(),
            kind: StepKind::DbQuery(Box::new(o)),
            note: None,
        },
    ])
}

fn exec_sql_row_step(
    s: &Step,
    notes: &mut Vec<String>,
    db: &mut DbCtx,
) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let one = |kind: StepKind| {
        Ok(vec![StepDef {
            name: s.name.clone(),
            kind,
            note: None,
        }])
    };
    let mut note = |text: String| notes.push(format!("{}: {text}", s.name));
    let conn = s
        .connection
        .as_deref()
        .ok_or("no database connection is set")?;
    let column = e
        .text_of("sql_field")
        .map(str::trim)
        .filter(|f| !f.is_empty())
        .ok_or("no field with the SQL is set")?;
    if yes(e, "sqlFromfile") == Some(true) {
        return Err("the field holds SQL file names; not supported yet".into());
    }
    let count = |k: &str| {
        e.text_of(k)
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_string)
    };
    if e.text_of("commit")
        .is_some_and(|c| !matches!(c.trim(), "" | "0" | "1"))
    {
        note("the commit size is not used: each row's SQL is committed on its own".into());
    }
    let url = db.url(conn, notes)?;
    one(StepKind::DbQuery(Box::new(
        hoppin_engine::db_query::DbQueryOptions {
            url,
            query_column: Some(column.to_string()),
            execute: true,
            inserted: count("insert_field"),
            updated: count("update_field"),
            deleted: count("delete_field"),
            read: count("read_field"),
            ..Default::default()
        },
    )))
}

fn db_lookup_step(
    s: &Step,
    notes: &mut Vec<String>,
    db: &mut DbCtx,
) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let mut note = |text: String| notes.push(format!("{}: {text}", s.name));
    let conn = s
        .connection
        .as_deref()
        .ok_or("no database connection is set")?;
    let l = e.child("lookup").ok_or("no lookup settings")?;
    let t = |k: &str| l.text_of(k).map(str::trim).filter(|x| !x.is_empty());
    let drop_missing = yes(l, "eat_row_on_failure") == Some(true);
    let mut keys = Vec::new();
    // Conditions on the table alone filter it as it is read.
    let mut filters = Vec::new();
    // A comparison other than `=` is asked of the database for each row.
    let mut ranged = false;
    let mut conditions = Vec::new();
    for k in l.children_named("key") {
        let kt = |n: &str| k.text_of(n).map(str::trim).filter(|x| !x.is_empty());
        let cond = kt("condition").unwrap_or("=");
        if matches!(cond, "IS NULL" | "IS NOT NULL") {
            let field = kt("field").ok_or("a key without a table column")?;
            if !field.chars().all(|c| c.is_alphanumeric() || c == '_') {
                return Err(format!(
                    "lookup condition `{cond}` on column `{field}` is not supported yet"
                ));
            }
            filters.push(format!("{field} {cond}"));
            continue;
        }
        if matches!(cond, "<>" | "<" | "<=" | ">" | ">=") {
            ranged = true;
        } else if cond != "=" {
            return Err(format!(
                "lookup condition `{cond}` is not supported yet (only =, <>, <, <=, >, >=, IS NULL and IS NOT NULL)"
            ));
        }
        conditions.push((
            cond.to_string(),
            kt("name").unwrap_or_default().to_string(),
            kt("field").unwrap_or_default().to_string(),
        ));
        let main = kt("name").ok_or("a key without a field")?;
        let field = kt("field").ok_or("a key without a table column")?;
        keys.push((main.to_string(), field.to_string()));
    }
    let mut values = Vec::new();
    let mut defaults = Vec::new();
    for v in l.children_named("value") {
        let vt = |n: &str| v.text_of(n).map(str::trim).filter(|x| !x.is_empty());
        let name = vt("name").ok_or("a return value without a column")?;
        let to = vt("rename").unwrap_or(name);
        values.push((name.to_string(), to.to_string()));
        if let Some(d) = vt("default") {
            defaults.push((to.to_string(), d.to_string()));
        }
    }
    if keys.is_empty() || values.is_empty() {
        return Err("a database lookup needs at least one key and one return value".into());
    }
    let table = t("table").ok_or("no table")?;
    let table = match t("schema") {
        Some(schema) => format!("{schema}.{table}"),
        None => table.to_string(),
    };
    if yes(l, "fail_on_multiple") == Some(true) {
        note(
            "“fail on multiple results” is not carried over: the first row of a key is used".into(),
        );
    }
    note(
        "the table is read once at the start, not queried per row (cache settings are not needed)"
            .into(),
    );
    let filtered = if filters.is_empty() {
        String::new()
    } else {
        format!(" WHERE {}", filters.join(" AND "))
    };
    let order = t("orderby").map(|o| format!(" ORDER BY {o}"));
    let query = (!filters.is_empty() || order.is_some()).then(|| {
        format!(
            "SELECT * FROM {table}{filtered}{}",
            order.unwrap_or_default()
        )
    });
    let url = db.url(conn, notes)?;
    if ranged {
        let order = t("orderby");
        return ranged_lookup(
            s,
            url,
            &table,
            &conditions,
            &filters,
            order,
            &values,
            &defaults,
            drop_missing,
        );
    }
    // “Do not pass the row if the lookup fails”: the key column is
    // looked up too and rows without it are dropped.
    let mut found = "_hoppin_lookup_found".to_string();
    let mut added = false;
    if drop_missing {
        let k = keys.first().ok_or("no lookup keys")?.1.clone();
        match values.iter().find(|(c, _)| *c == k) {
            Some((_, to)) => found = to.clone(),
            None => {
                values.push((k, found.clone()));
                added = true;
            }
        }
    }
    let mut out = vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::DbLookup {
            url,
            table: query.is_none().then_some(table),
            query,
            keys,
            values,
            defaults,
            memory: None,
        },
        note: None,
    }];
    if drop_missing {
        out.push(StepDef {
            name: named(&s.name, "found"),
            kind: StepKind::Filter {
                condition: format!("{} is not null", column(&found)),
            },
            note: None,
        });
    }
    if added {
        out.push(StepDef {
            name: named(&s.name, "found column"),
            kind: StepKind::Remove {
                columns: vec![found],
            },
            note: None,
        });
    }
    Ok(out)
}

fn combination_lookup_step(
    s: &Step,
    notes: &mut Vec<String>,
    db: &mut DbCtx,
) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let conn = s
        .connection
        .as_deref()
        .ok_or("no database connection is set")?;
    let t = |k: &str| e.text_of(k).map(str::trim).filter(|x| !x.is_empty());
    let f = e.child("fields").ok_or("no fields")?;
    let ft = |el: &crate::xml::Element, n: &str| {
        el.text_of(n)
            .map(str::trim)
            .filter(|x| !x.is_empty())
            .map(str::to_string)
    };
    let mut keys = Vec::new();
    for k in f.children_named("key") {
        let stream = ft(k, "name").ok_or("a key without a stream field")?;
        let column = ft(k, "lookup").unwrap_or_else(|| stream.clone());
        keys.push((stream, column));
    }
    if keys.is_empty() {
        return Err("no key fields".into());
    }
    if yes(e, "crc") == Some(true) {
        return Err("a hash code column is not supported yet".into());
    }
    if t("last_update_field").is_some() {
        return Err("a last-update column is not supported yet".into());
    }
    let r = f.child("return").ok_or("no technical key")?;
    let key = ft(r, "name").ok_or("no technical key field")?;
    let method = ft(r, "creation_method").unwrap_or_else(|| "tablemax".into());
    let new_key = match method.to_ascii_lowercase().as_str() {
                _ if yes(r, "use_autoinc") == Some(true) => None,
                "tablemax" => Some(hoppin_engine::dimension::NewKey::TableMax),
                "uuid" => Some(hoppin_engine::dimension::NewKey::Uuid),
                _ => None,
            }
            .ok_or_else(|| {
                format!(
                    "technical key creation `{method}` is not supported yet (only table maximum + 1 or uuid)"
                )
            })?;
    let table = t("table").ok_or("no table")?;
    let table = match t("schema") {
        Some(schema) => format!("{schema}.{table}"),
        None => table.to_string(),
    };
    let replaced: Vec<String> = keys.iter().map(|(s, _)| s.clone()).collect();
    let url = db.url(conn, notes)?;
    let mut out = vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::Dimension(Box::new(hoppin_engine::dimension::DimensionSpec {
            url,
            table,
            keys,
            fields: Vec::new(),
            update: Vec::new(),
            update_all: Vec::new(),
            key,
            new_key,
            output: None,
            version: None,
            valid_from: String::new(),
            valid_to: String::new(),
            date: None,
            start: hoppin_engine::dimension::START.into(),
            end: hoppin_engine::dimension::END.into(),
            trim: true,
        })),
        note: None,
    }];
    // "Remove lookup fields".
    if yes(e, "replace") == Some(true) {
        out.push(StepDef {
            name: named(&s.name, "fields removed"),
            kind: StepKind::Remove { columns: replaced },
            note: None,
        });
    }
    Ok(out)
}

fn dimension_lookup_step(
    s: &Step,
    notes: &mut Vec<String>,
    db: &mut DbCtx,
) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let one = |kind: StepKind| {
        Ok(vec![StepDef {
            name: s.name.clone(),
            kind,
            note: None,
        }])
    };
    let mut note = |text: String| notes.push(format!("{}: {text}", s.name));
    let conn = s
        .connection
        .as_deref()
        .ok_or("no database connection is set")?;
    let t = |k: &str| e.text_of(k).map(str::trim).filter(|x| !x.is_empty());
    if yes(e, "update") != Some(true) {
        return dimension_lookup(s, db, conn, notes);
    }
    if yes(e, "use_start_date_alternative") == Some(true) {
        return Err("an alternative start date is not supported yet".into());
    }
    let f = e.child("fields").ok_or("no fields")?;
    let ft = |el: &crate::xml::Element, n: &str| {
        el.text_of(n)
            .map(str::trim)
            .filter(|x| !x.is_empty())
            .map(str::to_string)
    };
    let mut keys = Vec::new();
    for k in f.children_named("key") {
        let stream = ft(k, "name").ok_or("a key without a stream field")?;
        let column = ft(k, "lookup").unwrap_or_else(|| stream.clone());
        keys.push((stream, column));
    }
    if keys.is_empty() {
        return Err("no key fields".into());
    }
    let (mut fields, mut update, mut update_all) = (Vec::new(), Vec::new(), Vec::new());
    for fl in f.children_named("field") {
        let column = ft(fl, "lookup")
            .or_else(|| ft(fl, "name"))
            .ok_or("a field without a name")?;
        let stream = ft(fl, "name").unwrap_or_else(|| column.clone());
        let kind = ft(fl, "update").unwrap_or_else(|| "Insert".into());
        match kind.to_ascii_lowercase().replace(' ', "").as_str() {
            "insert" | "y" => fields.push((stream, column)),
            "update" | "n" => update.push((stream, column)),
            "punchthrough" => update_all.push((stream, column)),
            _ => {
                return Err(format!(
                    "field `{column}`: update type `{kind}` is not supported yet"
                ));
            }
        }
    }
    let d = f.child("date");
    let r = f.child("return").ok_or("no technical key")?;
    let key = ft(r, "name").ok_or("no technical key field")?;
    let method = ft(r, "creation_method").unwrap_or_else(|| "tablemax".into());
    let unsupported = || {
        format!(
            "technical key creation `{method}` is not supported yet (only table maximum + 1, uuid or a field)"
        )
    };
    if yes(r, "use_autoinc") == Some(true) {
        return Err(unsupported());
    }
    let new_key = match method.to_ascii_lowercase().as_str() {
        "tablemax" => hoppin_engine::dimension::NewKey::TableMax,
        "uuid" => hoppin_engine::dimension::NewKey::Uuid,
        "field" => hoppin_engine::dimension::NewKey::Column(
            t("tkSourceField")
                .ok_or("no field for the technical key")?
                .to_string(),
        ),
        _ => return Err(unsupported()),
    };
    let year = |k: &str| t(k).and_then(|y| y.parse::<u32>().ok());
    let table = t("table").ok_or("no table")?;
    let table = match t("schema") {
        Some(schema) => format!("{schema}.{table}"),
        None => table.to_string(),
    };
    if t("commit").is_some() {
        note("the changes are written in one transaction at the end of the run (the commit size is not used)".into());
    }
    let url = db.url(conn, notes)?;
    one(StepKind::Dimension(Box::new(
        hoppin_engine::dimension::DimensionSpec {
            url,
            table,
            keys,
            fields,
            update,
            update_all,
            output: ft(r, "rename").filter(|n| *n != key),
            key,
            new_key,
            version: ft(r, "version"),
            valid_from: d
                .and_then(|d| ft(d, "from"))
                .unwrap_or_else(|| "date_from".into()),
            valid_to: d
                .and_then(|d| ft(d, "to"))
                .unwrap_or_else(|| "date_to".into()),
            date: d.and_then(|d| ft(d, "name")),
            start: year("min_year").map_or_else(
                || hoppin_engine::dimension::START.into(),
                |y| format!("{y:04}-01-01 00:00:00"),
            ),
            end: year("max_year").map_or_else(
                || hoppin_engine::dimension::END.into(),
                |y| format!("{y:04}-12-31 23:59:59"),
            ),
            trim: true,
        },
    )))
}

fn table_output_step(
    s: &Step,
    notes: &mut Vec<String>,
    db: &mut DbCtx,
) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let mut note = |text: String| notes.push(format!("{}: {text}", s.name));
    let conn = s
        .connection
        .as_deref()
        .ok_or("no database connection is set")?;
    if yes(e, "tablename_in_field") == Some(true) {
        return Err("the table name comes from a field; write one table per pipeline".into());
    }
    if yes(e, "partitioning_enabled") == Some(true) {
        return Err("partitioning over several tables is not supported".into());
    }
    let table = e.text_of("table").unwrap_or("").trim();
    if table.is_empty() {
        return Err("no target table is set".into());
    }
    let table = match e.text_of("schema").map(str::trim).filter(|x| !x.is_empty()) {
        Some(schema) => format!("{schema}.{table}"),
        None => table.to_string(),
    };
    if yes(e, "ignore_errors") == Some(true) {
        note("Hop ignored insert errors; Hoppin loads all rows or none".into());
    }
    if yes(e, "return_keys") == Some(true) {
        note("returning generated keys is not carried over".into());
    }
    let mut out = Vec::new();
    if yes(e, "specify_fields") == Some(true) {
        let mut keep = Vec::new();
        let mut rename = Vec::new();
        for f in e
            .child("fields")
            .map(|f| f.children_named("field"))
            .into_iter()
            .flatten()
        {
            let column = f.text_of("column_name").unwrap_or("").to_string();
            let stream = f.text_of("stream_name").unwrap_or(&column).to_string();
            if column.is_empty() {
                continue;
            }
            if stream != column {
                rename.push((stream.clone(), column));
            }
            keep.push(stream);
        }
        out.extend(named_columns(&s.name, keep, rename));
    }
    out.push(StepDef {
        name: s.name.clone(),
        kind: StepKind::DbOutput {
            sum_columns: Vec::new(),
            stage: None,
            stage_url: None,
            url: db.url(conn, notes)?,
            table,
            min_rows: 0,
            work_table: None,
            replace_by: Vec::new(),
            truncate: yes(e, "truncate") == Some(true),
            mode: None,
            keys: Vec::new(),
            update: Vec::new(),
        },
        note: None,
    });
    Ok(out)
}

fn pg_bulk_loader_step(
    s: &Step,
    notes: &mut Vec<String>,
    db: &mut DbCtx,
) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let mut note = |text: String| notes.push(format!("{}: {text}", s.name));
    let conn = s
        .connection
        .as_deref()
        .ok_or("no database connection is set")?;
    let table = e.text_of("table").unwrap_or("").trim();
    if table.is_empty() {
        return Err("no target table is set".into());
    }
    let table = match e.text_of("schema").map(str::trim).filter(|x| !x.is_empty()) {
        Some(schema) => format!("{schema}.{table}"),
        None => table.to_string(),
    };
    let (truncate, mode) = if s.type_id == "MsSqlServerBulkLoader" {
        (yes(e, "truncate") == Some(true), None)
    } else if s.type_id == "PGBulkLoader" {
        match e.text_of("load_action").map(str::trim).unwrap_or("INSERT") {
            "" | "INSERT" => (false, None),
            "TRUNCATE" => (true, None),
            other => return Err(format!("load action {other:?} is not supported")),
        }
    } else if yes(e, "replace") == Some(true) {
        // LOAD DATA … REPLACE: a row whose key exists replaces it.
        note(
            "REPLACE became mode = \"upsert\" on the table's primary key: \
                      existing rows are updated in place instead of deleted and inserted again; \
                      two rows with the same key in the file stop the load (MySQL kept the last)"
                .into(),
        );
        (false, Some(MergeMode::Upsert))
    } else if yes(e, "ignore") == Some(true) {
        // LOAD DATA … IGNORE: a row whose key exists is skipped.
        note(
            "IGNORE became mode = \"insert-new\" on the table's primary key; \
                      Hop also kept the first of two rows with the same key in the file, \
                      Hoppin stops on such rows instead (add a unique step to keep one)"
                .into(),
        );
        (false, Some(MergeMode::InsertNew))
    } else {
        (false, None)
    };
    note(
        "bulk loads use db-output: COPY on PostgreSQL, batched inserts on MySQL \
                  and SQL Server, in one transaction"
            .into(),
    );
    let mut keep = Vec::new();
    let mut rename = Vec::new();
    let mssql = s.type_id == "MsSqlServerBulkLoader";
    let mappings: Vec<&Element> = if mssql {
        if yes(e, "specify_fields") == Some(true) {
            e.child("fields")
                .map(|f| f.children_named("field").collect())
                .unwrap_or_default()
        } else {
            Vec::new()
        }
    } else {
        e.children_named("mapping").collect()
    };
    let (table_key, stream_key) = if mssql {
        ("table_field", "stream_field")
    } else {
        ("field_name", "stream_name")
    };
    for m in mappings {
        let column = m.text_of(table_key).unwrap_or("").trim().to_string();
        let stream = m
            .text_of(stream_key)
            .map(str::trim)
            .filter(|x| !x.is_empty())
            .unwrap_or(&column)
            .to_string();
        if column.is_empty() {
            continue;
        }
        if stream != column {
            rename.push((stream.clone(), column));
        }
        keep.push(stream);
    }
    let mut out = named_columns(&s.name, keep, rename);
    out.push(StepDef {
        name: s.name.clone(),
        kind: StepKind::DbOutput {
            sum_columns: Vec::new(),
            stage: None,
            stage_url: None,
            url: db.url(conn, notes)?,
            table,
            min_rows: 0,
            work_table: None,
            replace_by: Vec::new(),
            truncate,
            mode,
            keys: Vec::new(),
            update: Vec::new(),
        },
        note: None,
    });
    Ok(out)
}

fn snowflake_bulk_loader_step(
    s: &Step,
    notes: &mut Vec<String>,
    db: &mut DbCtx,
) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let conn = s
        .connection
        .as_deref()
        .ok_or("no database connection is set")?;
    let text = |name: &str| e.text_of(name).unwrap_or("").trim().to_string();
    let table = text("target_table");
    if table.is_empty() {
        return Err("no target table is set".into());
    }
    let schema = text("target_schema");
    let table = if schema.is_empty() {
        table
    } else {
        format!("{schema}.{table}")
    };
    let data_type = text("data_type");
    if !matches!(data_type.as_str(), "" | "csv") {
        return Err(format!("loading {data_type} data is not supported"));
    }
    let on_error = text("on_error");
    if !matches!(on_error.as_str(), "" | "abort") {
        return Err(format!(
            "on_error {on_error:?} is not supported: db-output stops on the first bad row"
        ));
    }
    if yes(e, "trim_whitespace") == Some(true) {
        return Err("trim_whitespace is not supported; add a step that trims".into());
    }
    if !text("null_if").is_empty() {
        return Err("null_if is not supported; add a step that sets NULL".into());
    }
    let url = db.url(conn, notes)?;
    let snowflake = db
        .urls
        .iter()
        .any(|(key, value)| value == "snowflake://" && url == format!("${{{key}}}"));
    if !snowflake && !url.starts_with("snowflake://") {
        return Err("the connection is not a Snowflake connection".into());
    }
    notes.push(format!(
        "{}: the Snowflake Bulk Loader became db-output: rows go into a temporary table and \
                  from there into the target in one transaction; for large files set `stage` and \
                  `stage-url`",
        s.name
    ));
    let mut keep = Vec::new();
    let mut rename = Vec::new();
    if yes(e, "specify_fields") == Some(true) {
        for m in e
            .child("fields")
            .map(|f| f.children_named("field").collect::<Vec<_>>())
            .unwrap_or_default()
        {
            let column = m.text_of("table_field").unwrap_or("").trim().to_string();
            if column.is_empty() {
                continue;
            }
            let stream = m
                .text_of("stream_field")
                .map(str::trim)
                .filter(|x| !x.is_empty())
                .unwrap_or(&column)
                .to_string();
            if stream != column {
                rename.push((stream.clone(), column));
            }
            keep.push(stream);
        }
    } else {
        notes.push(format!(
            "{}: Hop fills the table's columns in order; db-output matches them by name, \
                     so the input's names must be the column names",
            s.name
        ));
    }
    let truncate = yes(e, "truncate") == Some(true);
    let min_rows = u64::from(truncate && yes(e, "only_when_have_rows") == Some(true));
    if min_rows > 0 {
        notes.push(format!(
            "{}: with no input rows Hop keeps the table and succeeds; this stops with an \
                     error instead and keeps the table",
            s.name
        ));
    }
    let mut out = Vec::new();
    if !keep.is_empty() {
        out.push(StepDef {
            name: named(&s.name, "fields"),
            kind: StepKind::Select {
                columns: keep,
                keep_unspecified: false,
            },
            note: None,
        });
    }
    if !rename.is_empty() {
        out.push(StepDef {
            name: named(&s.name, "column names"),
            kind: StepKind::Rename { columns: rename },
            note: None,
        });
    }
    out.push(StepDef {
        name: s.name.clone(),
        kind: StepKind::DbOutput {
            sum_columns: Vec::new(),
            stage: None,
            stage_url: None,
            url,
            table,
            min_rows,
            work_table: None,
            replace_by: Vec::new(),
            truncate,
            mode: None,
            keys: Vec::new(),
            update: Vec::new(),
        },
        note: None,
    });
    Ok(out)
}

fn insert_update_step(
    s: &Step,
    notes: &mut Vec<String>,
    db: &mut DbCtx,
) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let mut note = |text: String| notes.push(format!("{}: {text}", s.name));
    let sync = s.type_id == "SynchronizeAfterMerge";
    if sync && yes(e, "tablename_in_field") == Some(true) {
        return Err("the table name comes from a field; Hoppin writes to one table".into());
    }
    let flag = if sync {
        Some(
            e.text_of("operation_order_field")
                .map(str::trim)
                .filter(|f| !f.is_empty())
                .ok_or("no operation field is set")?
                .to_string(),
        )
    } else {
        None
    };
    let conn = s
        .connection
        .as_deref()
        .ok_or("no database connection is set")?;
    let lookup = e.child("lookup").ok_or("no target table is set")?;
    let table = lookup.text_of("table").unwrap_or("").trim();
    if table.is_empty() {
        return Err("no target table is set".into());
    }
    let table = match lookup
        .text_of("schema")
        .map(str::trim)
        .filter(|x| !x.is_empty())
    {
        Some(schema) => format!("{schema}.{table}"),
        None => table.to_string(),
    };
    // (stream field, table column) pairs: keys, then values.
    let mut keys = Vec::new();
    for k in lookup.children_named("key") {
        let stream = k.text_of("name").unwrap_or("").trim().to_string();
        let column = k.text_of("field").unwrap_or("").trim().to_string();
        let cond = k.text_of("condition").unwrap_or("=").trim();
        if cond != "=" {
            return Err(format!(
                "key condition {cond:?} on {column}: only = keys are supported"
            ));
        }
        if stream.is_empty() || column.is_empty() {
            continue;
        }
        keys.push((stream, column));
    }
    if keys.is_empty() {
        return Err("no key fields are set".into());
    }
    let mut values = Vec::new();
    let mut update = Vec::new();
    if s.type_id != "Delete" {
        for v in lookup.children_named("value") {
            let column = v.text_of("name").unwrap_or("").trim().to_string();
            let stream = v
                .text_of("rename")
                .map(str::trim)
                .filter(|x| !x.is_empty())
                .unwrap_or(&column)
                .to_string();
            if column.is_empty() {
                continue;
            }
            if s.type_id == "Update" || yes(v, "update") != Some(false) {
                update.push(column.clone());
            }
            values.push((stream, column));
        }
    }
    let mode = match s.type_id.as_str() {
        "SynchronizeAfterMerge" => MergeMode::Upsert,
        "InsertUpdate" => {
            if yes(e, "update_bypassed") == Some(true) || update.is_empty() {
                // No updates: rows whose key exists are left alone.
                MergeMode::InsertNew
            } else {
                MergeMode::Upsert
            }
        }
        "Update" => {
            if yes(e, "error_ignored") == Some(true) {
                note(
                    "Hop ignored rows with no matching key; Hoppin stops before \
                              changing anything when a key is missing"
                        .into(),
                );
            }
            if update.is_empty() {
                return Err("no fields to update are set".into());
            }
            MergeMode::Update
        }
        _ => MergeMode::Delete,
    };
    if sync {
        note(
            "inserts, updates and deletes by key, each in its own transaction, committed \
                     together at the end; a key that appears twice in the input stops the load"
                .into(),
        );
    } else {
        note(format!(
            "{} by key in one transaction; a key that appears twice in the input stops \
                     the load",
            mode.name()
        ));
    }
    let mut keep = Vec::new();
    let mut rename = Vec::new();
    for (stream, column) in keys.iter().chain(&values) {
        if keep.contains(stream) {
            if rename
                .iter()
                .any(|(st, c): &(String, String)| st == stream && c != column)
            {
                return Err(format!(
                    "field {stream} is written to two columns; Hoppin writes each field once"
                ));
            }
            continue;
        }
        if stream != column {
            rename.push((stream.clone(), column.clone()));
        }
        keep.push(stream.clone());
    }
    if let Some(f) = &flag
        && !keep.contains(f)
    {
        keep.push(f.clone());
    }
    let mut out = vec![StepDef {
        name: named(&s.name, "fields"),
        kind: StepKind::Select {
            columns: keep,
            keep_unspecified: false,
        },
        note: None,
    }];
    if !rename.is_empty() {
        out.push(StepDef {
            name: named(&s.name, "column names"),
            kind: StepKind::Rename { columns: rename },
            note: None,
        });
    }
    let all_values_updated = values.iter().all(|(_, c)| update.contains(c));
    if let Some(flag) = flag {
        let when = |k: &str, d: &str| {
            e.text_of(k)
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .unwrap_or(d)
                .to_string()
        };
        out.push(StepDef {
            name: s.name.clone(),
            kind: StepKind::DbSync {
                url: db.url(conn, notes)?,
                table,
                keys: keys.into_iter().map(|(_, c)| c).collect(),
                update: if all_values_updated {
                    Vec::new()
                } else {
                    update
                },
                flag,
                insert_when: when("order_insert", "new"),
                update_when: when("order_update", "changed"),
                delete_when: when("order_delete", "deleted"),
            },
            note: None,
        });
        return Ok(out);
    }
    out.push(StepDef {
        name: s.name.clone(),
        kind: StepKind::DbOutput {
            sum_columns: Vec::new(),
            stage: None,
            stage_url: None,
            url: db.url(conn, notes)?,
            table,
            min_rows: 0,
            work_table: None,
            replace_by: Vec::new(),
            truncate: false,
            mode: Some(mode),
            keys: keys.into_iter().map(|(_, c)| c).collect(),
            update: if mode == MergeMode::Delete || all_values_updated {
                Vec::new()
            } else {
                update
            },
        },
        note: None,
    });
    Ok(out)
}

/// Dimension lookup without update: the row of the dimension that is valid now,
/// with key 0 when there is none. Only the current time is supported as the
/// date; a date taken from a field needs a comparison per row.
fn dimension_lookup(
    s: &Step,
    db: &mut DbCtx,
    conn: &str,
    notes: &mut Vec<String>,
) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let t = |x: &crate::xml::Element, k: &str| {
        x.text_of(k)
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_string)
    };
    let f = e.child("fields").ok_or("no fields")?;
    let d = f.child("date");
    if d.and_then(|d| t(d, "name")).is_some() {
        return Err("lookup only (no update) with a date from a field is not supported yet; use a db-lookup step on the dimension table".into());
    }
    let mut keys = Vec::new();
    for k in f.children_named("key") {
        let stream = t(k, "name").ok_or("a key without a stream field")?;
        let column = t(k, "lookup").unwrap_or_else(|| stream.clone());
        keys.push((stream, column));
    }
    if keys.is_empty() {
        return Err("no key fields".into());
    }
    let r = f.child("return").ok_or("no technical key")?;
    let key = t(r, "name").ok_or("no technical key field")?;
    let output = t(r, "rename").unwrap_or_else(|| key.clone());
    let mut values = vec![(key, output.clone())];
    for fl in f.children_named("field") {
        let column = t(fl, "lookup")
            .or_else(|| t(fl, "name"))
            .ok_or("a field without a name")?;
        let name = t(fl, "name").unwrap_or_else(|| column.clone());
        values.push((column, name));
    }
    let table = t(e, "table").ok_or("no table")?;
    let table = match t(e, "schema") {
        Some(schema) => format!("{schema}.{table}"),
        None => table,
    };
    let from = d
        .and_then(|d| t(d, "from"))
        .unwrap_or_else(|| "date_from".into());
    let to = d
        .and_then(|d| t(d, "to"))
        .unwrap_or_else(|| "date_to".into());
    notes.push(format!(
        "{}: the dimension is read once at the start; rows valid at that time are looked up",
        s.name
    ));
    let url = db.url(conn, notes)?;
    Ok(vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::DbLookup {
            url,
            table: None,
            query: Some(format!(
                "SELECT * FROM {table} WHERE {from} <= CURRENT_TIMESTAMP AND {to} > CURRENT_TIMESTAMP"
            )),
            keys,
            values,
            defaults: vec![(output, "0".into())],
            memory: None,
        },
        note: None,
    }])
}

/// The columns written by a field mapping: keep the stream fields, under
/// the table's column names. A field written to several columns is copied.
fn named_columns(
    step: &str,
    mut keep: Vec<String>,
    mut rename: Vec<(String, String)>,
) -> Vec<StepDef> {
    let mut copies = Vec::new();
    for i in 0..keep.len() {
        let stream = keep[i].clone();
        if !keep[..i].contains(&stream) {
            continue;
        }
        // The column this copy is for, in the order the pairs were read.
        let nth = keep[..i].iter().filter(|k| **k == stream).count();
        let at = rename
            .iter()
            .enumerate()
            .filter(|(_, (from, _))| *from == stream)
            .map(|(at, _)| at)
            .nth(nth.min(rename.iter().filter(|(f, _)| *f == stream).count() - 1));
        let Some(at) = at else { continue };
        let copy = format!("{stream} (copy {i})");
        copies.push((copy.clone(), crate::import::column(&stream)));
        rename[at].0 = copy.clone();
        keep[i] = copy;
    }
    let mut out = Vec::new();
    let mut push = |suffix: &str, kind: StepKind| {
        out.push(StepDef {
            name: named(step, suffix),
            kind,
            note: None,
        });
    };
    if !copies.is_empty() {
        push("copies", StepKind::Calc { columns: copies });
    }
    if !keep.is_empty() {
        push(
            "fields",
            StepKind::Select {
                columns: keep,
                keep_unspecified: false,
            },
        );
    }
    if !rename.is_empty() {
        push("column names", StepKind::Rename { columns: rename });
    }
    out
}

/// pgvector upsert runs as SQL for each row: the table and index are made
/// if asked, a chunk is inserted or updated by its id, and a row without
/// text or embedding is passed on unwritten.
fn pgvector_upsert_step(
    s: &Step,
    notes: &mut Vec<String>,
    db: &mut DbCtx,
) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let get = |k: &str| e.text_of(k).map(str::trim).filter(|v| !v.is_empty());
    let conn = s
        .connection
        .as_deref()
        .or_else(|| get("connection"))
        .ok_or("no database connection is set")?;
    if yes(e, "deleteDocumentBeforeUpsert") == Some(true) {
        return Err("deleting a document's chunks before writing is not supported yet".into());
    }
    if get("idField").is_some()
        || e.child("columnMappings")
            .is_some_and(|m| !m.children.is_empty())
    {
        return Err("an id field and extra columns are not supported yet".into());
    }
    let quoted = |name: &str| format!("\"{}\"", name.replace('"', "\"\""));
    let name = get("tableName").ok_or("no table name")?;
    let table = match get("schemaName") {
        Some(schema) => format!("{}.{}", quoted(schema), quoted(name)),
        None => quoted(name),
    };
    let content = get("contentField").ok_or("no content field")?;
    let embedding = get("embeddingField").ok_or("no embedding field")?;
    let document = get("documentIdField").ok_or("no document id field")?;
    let mut sql = String::new();
    if yes(e, "createTableIfMissing") == Some(true) {
        let size = get("embeddingDimensions").unwrap_or("768");
        sql.push_str(&format!(
            "CREATE EXTENSION IF NOT EXISTS vector;\nCREATE TABLE IF NOT EXISTS {table} (\"id\" TEXT PRIMARY KEY, \"document_id\" TEXT, \"chunk_index\" INTEGER, \"content\" TEXT NOT NULL, \"embedding\" vector({size}));\n"
        ));
    }
    if yes(e, "createHnswIndex") == Some(true) {
        let ops = match get("indexMetric") {
            Some("L2") => "vector_l2_ops",
            Some("INNER_PRODUCT") => "vector_ip_ops",
            _ => "vector_cosine_ops",
        };
        let index = format!(
            "{}_embedding_hnsw_idx",
            table.replace('"', "").replace('.', "_")
        );
        sql.push_str(&format!(
            "CREATE INDEX IF NOT EXISTS {} ON {table} USING hnsw (\"embedding\" {ops});\n",
            quoted(&index)
        ));
    }
    sql.push_str(&format!(
        "INSERT INTO {table} (\"id\", \"document_id\", \"chunk_index\", \"content\", \"embedding\") SELECT CAST(? AS text), CAST(? AS text), CAST(? AS integer), CAST(? AS text), CAST(NULLIF(CAST(? AS text), '') AS vector) WHERE COALESCE(CAST(? AS text), '') <> '' AND COALESCE(CAST(? AS text), '') <> '' ON CONFLICT (\"id\") DO UPDATE SET \"document_id\" = EXCLUDED.\"document_id\", \"chunk_index\" = EXCLUDED.\"chunk_index\", \"content\" = EXCLUDED.\"content\", \"embedding\" = EXCLUDED.\"embedding\""
    ));
    let url = db.url(conn, notes)?;
    let index = match get("chunkIndexField") {
        Some(field) => format!("coalesce(null_if(trim({}), ''), '0')", column(field)),
        None => "'0'".to_string(),
    };
    // Without a document id the row has no id, which the table refuses, as
    // Hop refuses it.
    let id = format!(
        "if(coalesce({doc}, '') = '', null, concat({doc}, '_', {index}))",
        doc = column(document)
    );
    notes.push(format!(
        "{}: all rows are committed together when the run succeeds (Hop commits in batches, so a failed Hop run keeps some rows)",
        s.name
    ));
    let step = |name: String, kind: StepKind| StepDef {
        name,
        kind,
        note: None,
    };
    Ok(vec![
        step(
            s.name.clone(),
            StepKind::Calc {
                columns: vec![("hop_pg_id".into(), id), ("hop_pg_chunk".into(), index)],
            },
        ),
        step(
            named(&s.name, "upsert"),
            StepKind::DbQuery(Box::new(hoppin_engine::db_query::DbQueryOptions {
                url,
                query: sql,
                execute: true,
                transaction: true,
                batch_size: 500,
                params: [
                    "hop_pg_id",
                    document,
                    "hop_pg_chunk",
                    content,
                    embedding,
                    content,
                    embedding,
                ]
                .iter()
                .map(|c| c.to_string())
                .collect(),
                ..Default::default()
            })),
        ),
        step(
            named(&s.name, "columns"),
            StepKind::Remove {
                columns: vec!["hop_pg_id".into(), "hop_pg_chunk".into()],
            },
        ),
    ])
}

/// The CrateDB bulk loader, over HTTP or through a file it copies from,
/// ends with the stream's rows in the table: here each row is inserted over
/// CrateDB's PostgreSQL protocol.
fn cratedb_loader_step(
    s: &Step,
    notes: &mut Vec<String>,
    db: &mut DbCtx,
) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let get = |k: &str| e.text_of(k).map(str::trim).filter(|v| !v.is_empty());
    let conn = s
        .connection
        .as_deref()
        .or_else(|| get("connection"))
        .ok_or("no database connection is set")?;
    for tag in ["truncate", "trim_whitespace", "strip_null"] {
        if yes(e, tag) == Some(true) {
            return Err(format!("`{tag}` is not supported yet"));
        }
    }
    if get("null_if").is_some() {
        return Err("`null_if` is not supported yet".into());
    }
    if yes(e, "use_http_endpoint") != Some(true) && yes(e, "stream_to_s3") != Some(true) {
        return Err("loading a file that is already there is not supported yet".into());
    }
    if yes(e, "specify_fields") != Some(true) {
        return Err("specify the fields to load".into());
    }
    // As Hop writes them: quoted only where the name needs it, so that
    // CrateDB folds plain names to lower case.
    let quoted = |name: &str| {
        let plain = name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            && !name.starts_with(|c: char| c.is_ascii_digit());
        if plain {
            name.to_string()
        } else {
            format!("\"{}\"", name.replace('"', "\"\""))
        }
    };
    let name = get("table").ok_or("no table name")?;
    let table = match get("schema") {
        Some(schema) => format!("{}.{}", quoted(schema), quoted(name)),
        None => quoted(name),
    };
    let mut columns = Vec::new();
    let mut params = Vec::new();
    for f in e
        .child("fields")
        .map(|f| f.children_named("field").collect::<Vec<_>>())
        .unwrap_or_default()
    {
        let get = |k: &str| f.text_of(k).map(str::trim).filter(|v| !v.is_empty());
        let stream = get("stream_name").ok_or("a field without a stream name")?;
        columns.push(quoted(get("column_name").unwrap_or(stream)));
        params.push(stream.to_string());
    }
    if columns.is_empty() {
        return Err("no fields to load".into());
    }
    let sql = format!(
        "INSERT INTO {table} ({}) VALUES ({})",
        columns.join(", "),
        vec!["?"; columns.len()].join(", ")
    );
    let url = db.url(conn, notes)?;
    notes.push(format!(
        "{}: rows are inserted one by one over the PostgreSQL protocol (slower than Hop's bulk load). CrateDB has no transactions: when a row fails, the rows before it stay, and running again can write them twice",
        s.name
    ));
    Ok(vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::DbQuery(Box::new(hoppin_engine::db_query::DbQueryOptions {
            url,
            query: sql,
            execute: true,
            params,
            ..Default::default()
        })),
        note: None,
    }])
}

/// Sequence that takes its values from a database sequence: one query per
/// row, as Hop runs it.
fn db_sequence_step(
    s: &Step,
    notes: &mut Vec<String>,
    db: &mut DbCtx,
) -> Result<Vec<StepDef>, String> {
    let e = &s.element;
    let text = |k: &str| e.text_of(k).map(str::trim).filter(|v| !v.is_empty());
    let conn = s
        .connection
        .as_deref()
        .ok_or("no database connection is set")?;
    let url = db.url(conn, notes)?;
    let param = url.trim_start_matches("${").trim_end_matches('}');
    if !db
        .urls
        .iter()
        .any(|(p, u)| p == param && u.starts_with("postgres:"))
    {
        return Err("database sequences are supported on PostgreSQL only".into());
    }
    let name = text("seqname").ok_or("no sequence name")?;
    let name = match text("schema") {
        Some(schema) => format!("{schema}.{name}"),
        None => name.to_string(),
    };
    let column = text("valuename").ok_or("no field name for the sequence")?;
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
        || column.contains(['"', '?', '$'])
    {
        return Err("this sequence or field name is not supported".into());
    }
    Ok(vec![StepDef {
        name: s.name.clone(),
        kind: StepKind::DbQuery(Box::new(hoppin_engine::db_query::DbQueryOptions {
            url,
            query: format!("SELECT nextval('{name}') AS \"{column}\""),
            ..Default::default()
        })),
        note: None,
    }])
}

/// Database lookup with comparisons: the query Hop sends for each row, of
/// which the first row is used.
#[allow(clippy::too_many_arguments)]
fn ranged_lookup(
    s: &Step,
    url: String,
    table: &str,
    conditions: &[(String, String, String)],
    filters: &[String],
    order: Option<&str>,
    values: &[(String, String)],
    defaults: &[(String, String)],
    drop_missing: bool,
) -> Result<Vec<StepDef>, String> {
    if !drop_missing && !defaults.is_empty() {
        return Err("default values with a comparison in the lookup are not supported yet".into());
    }
    let plain = |n: &str| !n.is_empty() && n.chars().all(|c| c.is_alphanumeric() || c == '_');
    let mut wheres = filters.to_vec();
    let mut params = Vec::new();
    for (cond, field, column) in conditions {
        if !plain(column) || field.is_empty() {
            return Err(format!(
                "lookup condition `{cond}` on column `{column}` is not supported yet"
            ));
        }
        wheres.push(format!("{column} {cond} ?"));
        params.push(field.clone());
    }
    let mut selected = Vec::new();
    let mut renames = Vec::new();
    for (i, (column, to)) in values.iter().enumerate() {
        if !plain(column) {
            return Err(format!(
                "the returned column `{column}` is not supported here"
            ));
        }
        let alias = format!("hoppin_{i}");
        selected.push(format!("{column} AS \"{alias}\""));
        renames.push((alias, to.clone()));
    }
    let mut query = format!(
        "SELECT {} FROM {table} WHERE {}",
        selected.join(", "),
        wheres.join(" AND ")
    );
    if let Some(order) = order {
        query.push_str(&format!(" ORDER BY {order}"));
    }
    Ok(vec![
        StepDef {
            name: s.name.clone(),
            kind: StepKind::DbQuery(Box::new(hoppin_engine::db_query::DbQueryOptions {
                url,
                query,
                params,
                outer: !drop_missing,
                first_row: true,
                ..Default::default()
            })),
            note: None,
        },
        StepDef {
            name: named(&s.name, "names"),
            kind: StepKind::Rename { columns: renames },
            note: None,
        },
    ])
}
