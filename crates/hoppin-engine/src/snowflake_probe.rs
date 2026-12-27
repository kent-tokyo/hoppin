//! The connection test of a `snowflake://` URL: the version and the tables
//! the session can see.

use std::time::Duration;

use hoppin_core::data::{DataError, RecordSink, Row, Schema};
use hoppin_snowflake::{SnowflakeConfig, SnowflakeSession};

/// What a Snowflake connection answered.
pub struct Probe {
    pub version: Option<String>,
    /// Tables and views of the connection's database, `SCHEMA.TABLE` outside
    /// the current schema.
    pub tables: Vec<String>,
    /// More tables than `max`.
    pub more: bool,
}

#[derive(Default)]
struct Names(Vec<String>);

impl RecordSink for Names {
    fn begin(&mut self, _: &Schema) -> Result<(), DataError> {
        Ok(())
    }
    fn write(&mut self, row: &Row) -> Result<Option<String>, DataError> {
        if let Some(value) = row.values.first().filter(|v| !v.is_null()) {
            self.0.push(value.to_string());
        }
        Ok(None)
    }
    fn finish(&mut self) -> Result<(), DataError> {
        Ok(())
    }
}

/// Lists at most `max` names, and one more to tell that there are others.
fn tables_sql(max: usize) -> String {
    format!(
        "SELECT IFF(table_schema = CURRENT_SCHEMA(), table_name, \
         table_schema || '.' || table_name) FROM information_schema.tables \
         WHERE table_schema <> 'INFORMATION_SCHEMA' ORDER BY 1 LIMIT {}",
        max + 1
    )
}

async fn ask(session: &mut SnowflakeSession, sql: &str) -> Result<Vec<String>, String> {
    let mut names = Names::default();
    session
        .query_bound(sql, Vec::new(), &mut names)
        .await
        .map_err(|e| e.to_string())?;
    Ok(names.0)
}

/// Connects with the settings `url` names and lists at most `max` tables,
/// giving up after `limit`. Blocks: call it off an async runtime.
pub fn probe_blocking(url: &str, max: usize, limit: Duration) -> Result<Probe, String> {
    crate::db_step::runtime()?.block_on(async {
        tokio::time::timeout(limit, probe(url, max))
            .await
            .map_err(|_| format!("no answer within {} seconds", limit.as_secs()))?
    })
}

async fn probe(url: &str, max: usize) -> Result<Probe, String> {
    let config = SnowflakeConfig::from_url(url).map_err(|e| e.to_string())?;
    let mut session = hoppin_snowflake::connect(&config)
        .await
        .map_err(|e| e.to_string())?;
    let version = ask(&mut session, "SELECT CURRENT_VERSION()").await?.pop();
    let mut tables = ask(&mut session, &tables_sql(max)).await?;
    let more = tables.len() > max;
    tables.truncate(max);
    Ok(Probe {
        version,
        tables,
        more,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_name_more_than_listed_is_asked_for() {
        assert!(tables_sql(500).ends_with("LIMIT 501"));
    }
}
