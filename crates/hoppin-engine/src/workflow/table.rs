//! `check-table`: how many rows a table has, how that changed since the last
//! run, and how old its newest date is.

use std::sync::Mutex;

use chrono::{DateTime, Duration as Span, FixedOffset, NaiveDate, NaiveDateTime, TimeZone, Utc};
use hoppin_core::data::{Row, Schema, Value as Cell};

use super::files::{age_text, parse_age};
use super::*;

/// Settings of a `check-table` action.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TableCheck {
    pub url: String,
    pub table: Option<String>,
    pub query: Option<String>,
    /// A condition: only the rows it is true for are looked at.
    pub filter: Option<String>,
    pub min_rows: Option<String>,
    pub max_rows: Option<String>,
    /// Percent the row count may fall since the last run.
    pub max_decrease: Option<String>,
    /// Percent the row count may grow since the last run.
    pub max_increase: Option<String>,
    /// A date or timestamp column; its newest value is compared with `max_age`.
    pub column: Option<String>,
    pub max_age: Option<String>,
    /// The zone of values that name none (default: this computer's).
    pub time_zone: Option<String>,
    /// Gets the findings as text, also when the action fails.
    pub result_variable: Option<String>,
}

impl TableCheck {
    /// The optional settings, by the name written in the file.
    pub(super) fn settings(&self) -> [(&'static str, &Option<String>); 11] {
        [
            ("table", &self.table),
            ("query", &self.query),
            ("where", &self.filter),
            ("min-rows", &self.min_rows),
            ("max-rows", &self.max_rows),
            ("max-decrease", &self.max_decrease),
            ("max-increase", &self.max_increase),
            ("column", &self.column),
            ("max-age", &self.max_age),
            ("time-zone", &self.time_zone),
            ("result-variable", &self.result_variable),
        ]
    }

    /// Every setting that may hold a `${NAME}`.
    pub fn texts_mut(&mut self) -> impl Iterator<Item = &mut String> + '_ {
        std::iter::once(&mut self.url).chain(
            [
                &mut self.table,
                &mut self.query,
                &mut self.filter,
                &mut self.min_rows,
                &mut self.max_rows,
                &mut self.max_decrease,
                &mut self.max_increase,
                &mut self.column,
                &mut self.max_age,
                &mut self.time_zone,
            ]
            .into_iter()
            .flatten(),
        )
    }

    /// Checks what does not wait for a parameter.
    pub(super) fn validate(&self) -> Result<(), String> {
        if self.table.is_some() == self.query.is_some() {
            return Err("set `table` or `query` (one of them)".into());
        }
        if self.column.is_some() != self.max_age.is_some() {
            return Err(
                "`column` and `max-age` go together, for example column = \"updated_at\" \
                 and max-age = \"24h\""
                    .into(),
            );
        }
        let fixed = |v: &Option<String>| v.clone().filter(|v| !v.contains("${"));
        if let Some(v) = fixed(&self.min_rows) {
            parse_rows("min-rows", &v)?;
        }
        if let Some(v) = fixed(&self.max_rows) {
            parse_rows("max-rows", &v)?;
        }
        if let Some(v) = fixed(&self.max_decrease) {
            parse_change("max-decrease", &v)?;
        }
        if let Some(v) = fixed(&self.max_increase) {
            parse_change("max-increase", &v)?;
        }
        if let Some(v) = fixed(&self.max_age) {
            parse_age(&v)?;
        }
        if let Some(v) = fixed(&self.time_zone) {
            Zone::parse(&v)?;
        }
        Ok(())
    }
}

fn parse_rows(key: &str, v: &str) -> Result<u64, String> {
    v.trim()
        .parse()
        .map_err(|_| format!("{key} = \"{v}\": write a number of rows, such as 1000"))
}

fn parse_change(key: &str, v: &str) -> Result<f64, String> {
    v.trim()
        .trim_end_matches('%')
        .trim_end()
        .parse::<f64>()
        .ok()
        .filter(|n| n.is_finite() && *n >= 0.0)
        .ok_or_else(|| format!("{key} = \"{v}\": write a percentage of 0 or more, such as 30"))
}

/// Where a time without a zone was written.
#[derive(Debug, Clone, Copy)]
enum Zone {
    Local,
    Fixed(FixedOffset),
    Named(chrono_tz::Tz),
}

impl Zone {
    fn parse(s: &str) -> Result<Zone, String> {
        let s = s.trim();
        if s.eq_ignore_ascii_case("utc") || s.eq_ignore_ascii_case("z") {
            return Ok(Zone::Named(chrono_tz::UTC));
        }
        if let Some(offset) = parse_offset(s) {
            return Ok(Zone::Fixed(offset));
        }
        s.parse().map(Zone::Named).map_err(|_| {
            format!(
                "time-zone = \"{s}\": write a zone name such as \"Asia/Tokyo\", \"UTC\" \
                 or an offset such as \"+09:00\""
            )
        })
    }

    /// The moment a clock in this zone showed `time`.
    fn moment(self, time: NaiveDateTime) -> DateTime<Utc> {
        fn at<Z: TimeZone>(zone: &Z, time: NaiveDateTime) -> DateTime<Utc> {
            // A time skipped by summer time is read as an hour later.
            zone.from_local_datetime(&time)
                .earliest()
                .or_else(|| {
                    zone.from_local_datetime(&(time + Span::hours(1)))
                        .earliest()
                })
                .map_or_else(|| time.and_utc(), |t| t.with_timezone(&Utc))
        }
        match self {
            Zone::Local => at(&chrono::Local, time),
            Zone::Fixed(z) => at(&z, time),
            Zone::Named(z) => at(&z, time),
        }
    }
}

/// `+09:00`, `-0530`, `+9` or `Z`.
fn parse_offset(s: &str) -> Option<FixedOffset> {
    if s == "Z" {
        return FixedOffset::east_opt(0);
    }
    let sign = match s.chars().next()? {
        '+' => 1,
        '-' => -1,
        _ => return None,
    };
    let rest = &s[1..];
    let (h, m) = match rest.split_once(':') {
        Some((h, m)) => (h, m),
        None if rest.len() > 2 && rest.is_ascii() => rest.split_at(rest.len() - 2),
        None => (rest, "0"),
    };
    let digits = |v: &str| !v.is_empty() && v.len() <= 2 && v.bytes().all(|b| b.is_ascii_digit());
    if !digits(h) || !digits(m) {
        return None;
    }
    let (h, m): (i32, i32) = (h.parse().ok()?, m.parse().ok()?);
    (h <= 18 && m < 60).then_some(())?;
    FixedOffset::east_opt(sign * (h * 3600 + m * 60))
}

/// The moment a database value means. A date stands for the end of that day.
fn moment_of(text: &str, zone: Zone) -> Option<DateTime<Utc>> {
    let text = text.trim();
    if let Some(d) = hoppin_core::date::parse_date(text) {
        let day = NaiveDate::from_ymd_opt(d.year.into(), d.month.into(), d.day.into())?;
        return Some(zone.moment(day.succ_opt()?.and_hms_opt(0, 0, 0)?));
    }
    // A zone follows the time: `Z`, `+09`, `+09:00`, ` +09:00`.
    let time_starts = text.find(':')?;
    let split = text[time_starts..]
        .find(['Z', '+', '-'])
        .map(|i| i + time_starts);
    let (stamp, offset) = match split {
        Some(i) => (text[..i].trim_end(), Some(parse_offset(&text[i..])?)),
        None => (text, None),
    };
    let t = hoppin_core::date::parse_timestamp(stamp)?;
    let time = NaiveDate::from_ymd_opt(t.date.year.into(), t.date.month.into(), t.date.day.into())?
        .and_hms_nano_opt(
            t.hour.into(),
            t.minute.into(),
            t.second.min(59).into(),
            t.nanos,
        )?;
    Some(match offset {
        Some(o) => Zone::Fixed(o).moment(time),
        None => zone.moment(time),
    })
}

/// The `SELECT` that answers both questions at once.
fn count_sql(target: &str, column: Option<&str>, filter: Option<&str>) -> String {
    let mut sql = match column {
        Some(c) => format!("SELECT COUNT(*), MAX({c}) FROM {target}"),
        None => format!("SELECT COUNT(*) FROM {target}"),
    };
    if let Some(filter) = filter.map(str::trim).filter(|f| !f.is_empty()) {
        let filter = filter.trim_end_matches(';').trim_end();
        // On its own line, so a `--` comment does not hide the bracket.
        sql.push_str(&format!(" WHERE ({filter}\n)"));
    }
    sql
}

fn subquery(query: &str) -> String {
    let query = query.trim().trim_end_matches(';').trim_end();
    // On its own line: the query may end in a `--` comment.
    format!("({query}\n) hoppin_check")
}

/// The rows of one Snowflake query.
#[derive(Default)]
struct Collected(Vec<Vec<Cell>>);

impl hoppin_core::data::RecordSink for Collected {
    fn begin(&mut self, _: &Schema) -> Result<(), hoppin_core::data::DataError> {
        Ok(())
    }
    fn write(&mut self, row: &Row) -> Result<Option<String>, hoppin_core::data::DataError> {
        self.0.push(row.values.clone());
        Ok(None)
    }
    fn finish(&mut self) -> Result<(), hoppin_core::data::DataError> {
        Ok(())
    }
}

/// What the database answered.
struct Measured {
    rows: u64,
    /// The newest value of the column (`None`: there is none).
    newest: Option<String>,
    /// `newest` is UTC although the text does not say so.
    utc: bool,
}

/// Oracle's zoned types (`TIMESTAMP WITH TIME ZONE`, `... LOCAL TIME ZONE`)
/// arrive as UTC without saying so; `DUMP` of the value names the type.
fn oracle_zoned(dump: &str) -> bool {
    matches!(dump.split_whitespace().next(), Some("Typ=181" | "Typ=231"))
}

/// The row count, and the newest value of `column`.
fn measure(
    url: &str,
    table: Option<&str>,
    query: Option<&str>,
    column: Option<&str>,
    filter: Option<&str>,
) -> Result<Measured, String> {
    if crate::neo4j::is_url(url) {
        return Err("check-table reads SQL databases, not Neo4j".into());
    }
    let row = crate::db_step::runtime()?.block_on(async {
        if hoppin_snowflake::is_url(url) {
            use hoppin_snowflake::replace::{quote_ident, quote_name};
            let target = match (table, query) {
                (Some(t), _) => quote_name(t),
                (None, q) => subquery(q.unwrap_or_default()),
            };
            let sql = count_sql(&target, column.map(quote_ident).as_deref(), filter);
            let config =
                hoppin_snowflake::SnowflakeConfig::from_url(url).map_err(|e| e.to_string())?;
            let mut session = hoppin_snowflake::connect(&config)
                .await
                .map_err(|e| e.to_string())?;
            let mut rows = Collected::default();
            session
                .query_bound(&sql, Vec::new(), &mut rows)
                .await
                .map_err(|e| e.to_string())?;
            Ok::<_, String>(rows.0.into_iter().next().map(|r| {
                r.into_iter()
                    .map(|v| (!v.is_null()).then(|| v.to_string()))
                    .collect::<Vec<_>>()
            }))
        } else {
            let mut db = crate::db_step::connect(url).await?;
            let d = db.dialect();
            let target = match (table, query) {
                (Some(t), _) => d.quote_name(t),
                (None, q) => subquery(q.unwrap_or_default()),
            };
            let quoted = column.map(|c| d.quote_ident(c));
            let mut sql = count_sql(&target, quoted.as_deref(), filter);
            if let (hoppin_core::sql::Dialect::Oracle, Some(c)) = (d, &quoted) {
                sql = sql.replacen(" FROM ", &format!(", DUMP(MAX({c})) FROM "), 1);
            }
            let rows = db.query_text(&sql).await.map_err(|e| e.to_string())?;
            Ok(rows.into_iter().next())
        }
    })?;
    let mut row = row.unwrap_or_default().into_iter();
    let rows = row
        .next()
        .flatten()
        .and_then(|v| v.trim().parse().ok())
        .ok_or("the row count query returned no number")?;
    let newest = row.next().flatten();
    let utc = row.next().flatten().is_some_and(|d| oracle_zoned(&d));
    Ok(Measured { rows, newest, utc })
}

/// Row counts of earlier runs, in `.hoppin` next to the workflow.
const STATE_FILE: &str = "table-checks.json";

/// Actions of one process take turns with the file.
static STATE: Mutex<()> = Mutex::new(());

/// Stores `rows` and returns the count of the run before this one. Another
/// try within the same run gets the same answer.
fn remember(base: &Path, key: &str, rows: u64, run_id: &str) -> Result<Option<u64>, String> {
    use serde_json::{Value as Json, json};
    let _turn = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let folder = base.join(".hoppin");
    let path = folder.join(STATE_FILE);
    let failed = |e: String| format!("cannot keep the row count in {}: {e}", path.display());
    let mut all: serde_json::Map<String, Json> = match std::fs::read(&path) {
        Ok(text) => serde_json::from_slice(&text)
            .map_err(|e| failed(format!("{e}; delete the file to start comparing again")))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Default::default(),
        Err(e) => return Err(failed(e.to_string())),
    };
    let previous = all.get(key).and_then(|seen| {
        let same_run = seen.get("run").and_then(Json::as_str) == Some(run_id);
        seen.get(if same_run { "previous" } else { "rows" })
            .and_then(Json::as_u64)
    });
    all.insert(
        key.to_string(),
        json!({"rows": rows, "previous": previous, "run": run_id}),
    );
    std::fs::create_dir_all(&folder).map_err(|e| failed(e.to_string()))?;
    let tmp = folder.join(format!("{STATE_FILE}.{}.tmp", std::process::id()));
    let text = serde_json::to_vec_pretty(&all).map_err(|e| failed(e.to_string()))?;
    std::fs::write(&tmp, text)
        .and_then(|()| std::fs::rename(&tmp, &path))
        .map_err(|e| failed(e.to_string()))?;
    Ok(previous)
}

/// The limits of one run, with parameters filled in.
struct Limits {
    min: Option<u64>,
    max: Option<u64>,
    decrease: Option<f64>,
    increase: Option<f64>,
}

/// What is wrong with `rows`, and how they compare with the run before.
fn judge_rows(limits: &Limits, rows: u64, previous: Option<u64>) -> (Vec<String>, String) {
    use hoppin_core::sql::thousands;
    let shown = |n: u64| thousands(i64::try_from(n).unwrap_or(i64::MAX));
    let mut wrong = Vec::new();
    let mut said = format!("{} rows", shown(rows));
    if let Some(min) = limits.min.filter(|min| rows < *min) {
        wrong.push(format!("fewer than min-rows {}", shown(min)));
    }
    if let Some(max) = limits.max.filter(|max| rows > *max) {
        wrong.push(format!("more than max-rows {}", shown(max)));
    }
    if limits.decrease.is_some() || limits.increase.is_some() {
        match previous {
            None => said.push_str(" (no earlier count to compare with)"),
            // There is no percentage of nothing; `min-rows` covers it.
            Some(0) => said.push_str(" (0 the run before)"),
            Some(before) => {
                let change = (rows as f64 - before as f64) * 100.0 / before as f64;
                said.push_str(&format!(
                    " ({} the run before, {change:+.1}%)",
                    shown(before)
                ));
                if let Some(limit) = limits.decrease.filter(|l| -change > *l) {
                    wrong.push(format!("fell by more than max-decrease {limit}%"));
                }
                if let Some(limit) = limits.increase.filter(|l| change > *l) {
                    wrong.push(format!("grew by more than max-increase {limit}%"));
                }
            }
        }
    }
    (wrong, said)
}

impl Ctx<'_> {
    pub(super) fn check_table_action(&mut self, check: &TableCheck) -> Result<String, String> {
        let fill = |v: &Option<String>| v.as_deref().map(|v| self.sub(v)).transpose();
        let url = self.sub(&check.url)?;
        let (table, query) = (fill(&check.table)?, fill(&check.query)?);
        let column = fill(&check.column)?;
        let filter = fill(&check.filter)?;
        let mut limits = Limits {
            min: fill(&check.min_rows)?
                .map(|v| parse_rows("min-rows", &v))
                .transpose()?,
            max: fill(&check.max_rows)?
                .map(|v| parse_rows("max-rows", &v))
                .transpose()?,
            decrease: fill(&check.max_decrease)?
                .map(|v| parse_change("max-decrease", &v))
                .transpose()?,
            increase: fill(&check.max_increase)?
                .map(|v| parse_change("max-increase", &v))
                .transpose()?,
        };
        let max_age = fill(&check.max_age)?.map(|v| parse_age(&v)).transpose()?;
        let zone = match fill(&check.time_zone)? {
            Some(z) => Zone::parse(&z)?,
            None => Zone::Local,
        };
        let compares = limits.decrease.is_some() || limits.increase.is_some();
        // With nothing to check for, an empty table is the problem.
        if !compares && limits.min.is_none() && limits.max.is_none() && max_age.is_none() {
            limits.min = Some(1);
        }

        let (u, t, q, c) = (url.clone(), table.clone(), query.clone(), column.clone());
        let w = filter.clone();
        let measured = std::thread::spawn(move || {
            measure(&u, t.as_deref(), q.as_deref(), c.as_deref(), w.as_deref())
        })
        .join()
        .map_err(|_| "the database side crashed".to_string())??;
        let Measured { rows, newest, utc } = measured;
        let zone = if utc {
            Zone::Named(chrono_tz::UTC)
        } else {
            zone
        };

        let previous = if compares {
            // A query is told apart as written, so that one with today's
            // date in it still has a run before.
            let mut counted = vec![
                serde_json::json!(self.def.name),
                serde_json::json!(hoppin_db::redact_url(&url)),
                serde_json::json!(table),
                serde_json::json!(check.query),
            ];
            counted.extend(check.filter.as_ref().map(|f| serde_json::json!(f)));
            let key =
                crate::recovery::connection_digest(&serde_json::Value::Array(counted).to_string());
            remember(self.base, &key, rows, self.run_id)?
        } else {
            None
        };
        let (mut wrong, mut said) = judge_rows(&limits, rows, previous);

        if let (Some(limit), Some(column)) = (max_age, &column) {
            match &newest {
                None => wrong.push(format!("no date in {column}")),
                Some(text) => {
                    let moment = moment_of(text, zone).ok_or_else(|| {
                        format!("{column} holds `{text}`, which is not a date or a time")
                    })?;
                    let age = Utc::now().signed_duration_since(moment);
                    // A clock a little ahead is new data; a day ahead is not.
                    if age < -Span::days(1) {
                        wrong.push(format!("{column} is in the future"));
                        said.push_str(&format!("; newest {column} {text}"));
                    } else {
                        let age = age.to_std().unwrap_or_default();
                        said.push_str(&format!("; newest {column} {text}, {} ago", age_text(age)));
                        if age >= limit {
                            wrong.push(format!("older than max-age {}", age_text(limit)));
                        }
                    }
                }
            }
        }

        let target = table.as_deref().unwrap_or("query");
        let message = if wrong.is_empty() {
            format!("{target}: {said}")
        } else {
            format!("{target}: {said}: {}", wrong.join(", "))
        };
        if let Some(name) = &check.result_variable {
            match self.values.iter_mut().find(|(key, _)| key == name) {
                Some((_, value)) => *value = message.clone(),
                None => self.values.push((name.clone(), message.clone())),
            }
        }
        if wrong.is_empty() {
            Ok(message)
        } else {
            Err(message)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utc(text: &str) -> String {
        moment_of(text, Zone::parse("+09:00").unwrap())
            .map_or_else(|| "-".into(), |t| t.format("%F %T").to_string())
    }

    #[test]
    fn reads_the_times_databases_write() {
        for (text, want) in [
            ("2026-12-26 09:00:00", "2026-12-26 00:00:00"),
            ("2026-12-26T09:00:00.123", "2026-12-26 00:00:00"),
            ("2026-12-26 09:00:00+09", "2026-12-26 00:00:00"),
            ("2026-12-26 00:00:00Z", "2026-12-26 00:00:00"),
            ("2026-12-26T09:00:00+09:00", "2026-12-26 00:00:00"),
            ("2026-12-25 19:00:00.0000000 -05:00", "2026-12-26 00:00:00"),
            ("2026-12-26 05:30:00 +0530", "2026-12-26 00:00:00"),
            // A date counts to the end of its day.
            ("2026-12-26", "2026-12-26 15:00:00"),
            ("20261226", "2026-12-26 15:00:00"),
        ] {
            assert_eq!(utc(text), want, "{text}");
        }
        for bad in [
            "",
            "yesterday",
            "1766700000",
            "09:00",
            "2026-12-26 09:00 JST",
        ] {
            assert_eq!(utc(bad), "-", "{bad}");
        }
    }

    #[test]
    fn oracle_zoned_types() {
        for (typ, zoned) in [
            (181, true),
            (231, true),
            (180, false),
            (12, false),
            (1, false),
        ] {
            assert_eq!(oracle_zoned(&format!("Typ={typ} Len=13: 120")), zoned);
        }
    }

    #[test]
    fn zones() {
        let at = |zone: &str| {
            moment_of("2026-07-01 12:00:00", Zone::parse(zone).unwrap())
                .unwrap()
                .format("%T")
                .to_string()
        };
        assert_eq!(at("UTC"), "12:00:00");
        assert_eq!(at("Asia/Tokyo"), "03:00:00");
        assert_eq!(at("Europe/London"), "11:00:00");
        assert_eq!(at("-5"), "17:00:00");
        for bad in ["JST+9", "Tokyo", "+25:00", "+9:99"] {
            assert!(Zone::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn rows_are_judged_against_limits_and_the_run_before() {
        let limits = Limits {
            min: Some(100),
            max: Some(2000),
            decrease: Some(30.0),
            increase: Some(50.0),
        };
        let judge = |rows, previous| judge_rows(&limits, rows, previous);
        assert!(judge(700, Some(1000)).0.is_empty());
        assert_eq!(
            judge(699, Some(1000)),
            (
                vec!["fell by more than max-decrease 30%".into()],
                "699 rows (1,000 the run before, -30.1%)".into()
            )
        );
        assert!(judge(1501, Some(1000)).0[0].contains("max-increase 50%"));
        assert!(judge(1500, Some(1000)).0.is_empty());
        assert_eq!(judge(0, None).0, ["fewer than min-rows 100"]);
        assert!(judge(2001, None).0[0].contains("max-rows 2,000"));
        assert!(judge(500, Some(0)).0.is_empty());
        assert!(judge(500, None).1.contains("no earlier count"));
    }

    #[test]
    fn the_count_of_the_run_before() {
        let d = std::env::temp_dir().join(format!("hoppin-check-table-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        assert_eq!(remember(&d, "k", 10, "run1").unwrap(), None);
        // Another try of the same run has the same run before.
        assert_eq!(remember(&d, "k", 11, "run1").unwrap(), None);
        assert_eq!(remember(&d, "k", 5, "run2").unwrap(), Some(11));
        assert_eq!(remember(&d, "k", 6, "run2").unwrap(), Some(11));
        assert_eq!(remember(&d, "other", 1, "run3").unwrap(), None);
        assert_eq!(remember(&d, "k", 7, "run3").unwrap(), Some(6));
        std::fs::write(d.join(".hoppin").join(STATE_FILE), "not json").unwrap();
        let e = remember(&d, "k", 1, "run4").unwrap_err();
        assert!(e.contains("delete the file"), "{e}");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn the_query_is_wrapped_safely() {
        assert_eq!(
            count_sql(&subquery("SELECT 1 -- one ;"), None, None),
            "SELECT COUNT(*) FROM (SELECT 1 -- one\n) hoppin_check"
        );
        assert_eq!(
            count_sql("\"t\"", Some("\"at\""), None),
            "SELECT COUNT(*), MAX(\"at\") FROM \"t\""
        );
        assert_eq!(
            count_sql("t", None, Some("a = 1 OR b = 2 -- both;")),
            "SELECT COUNT(*) FROM t WHERE (a = 1 OR b = 2 -- both\n)"
        );
    }
}
