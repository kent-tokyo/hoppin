//! Database connections saved for reuse in other pipelines.
//!
//! A saved connection is its name and its URL as a pipeline holds it
//! (`postgres://app:${SALES_PASSWORD}@db/sales`), kept in the run history
//! file. Passwords are never part of it: a password written into the URL is
//! masked, and the password itself can be kept in the operating system's
//! credential store ([`crate::secret`]) under `<NAME>_PASSWORD`.

use serde::{Deserialize, Serialize};
use sqlx::Row;

use crate::history::{self, Store, mask_urls, now_millis};
use crate::secret;

/// A saved connection (`GET /api/connections`).
#[derive(Debug, Clone, Serialize)]
pub struct Saved {
    pub name: String,
    pub url: String,
    /// A password is kept in the credential store.
    pub password_kept: bool,
}

/// Answer of `GET /api/connections`.
#[derive(Debug, Serialize)]
pub struct Library {
    pub connections: Vec<Saved>,
    /// Passwords can be kept in the credential store.
    pub keychain: bool,
}

/// Body of `POST /api/connections`.
#[derive(Debug, Deserialize)]
pub struct SaveRequest {
    pub name: String,
    pub url: String,
    /// A password to keep in the credential store; `""` forgets the kept
    /// one; left out: no change.
    #[serde(default)]
    pub password: Option<String>,
}

fn store() -> Result<&'static Store, String> {
    history::store().ok_or_else(|| {
        "saved connections are kept in the run history file; start hoppin serve without --no-history"
            .to_string()
    })
}

/// `NAME_PASSWORD` for connection `NAME`.
pub fn password_name(name: &str) -> String {
    format!("{name}_PASSWORD")
}

fn check_name(name: &str) -> Result<(), String> {
    let mut cs = name.chars();
    if cs.next().is_some_and(|c| c.is_ascii_alphabetic())
        && cs.all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        Ok(())
    } else {
        Err(format!(
            "connection name `{name}`: use letters, digits and _, starting with a letter (for example SALES_DB)"
        ))
    }
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| e.to_string())
}

/// Every saved connection, and whether passwords can be kept.
pub async fn list() -> Result<Library, String> {
    let s = store()?;
    let rows = sqlx::query("SELECT name, url FROM connections ORDER BY name")
        .fetch_all(&s.pool)
        .await
        .map_err(|e| e.to_string())?;
    let found: Vec<(String, String)> = rows.iter().map(|r| (r.get("name"), r.get("url"))).collect();
    blocking(move || {
        let keychain = secret::available();
        Library {
            connections: found
                .into_iter()
                .map(|(name, url)| Saved {
                    password_kept: keychain && secret::get(&password_name(&name)).is_some(),
                    name,
                    url,
                })
                .collect(),
            keychain,
        }
    })
    .await
}

/// Saves (or replaces) a connection, and keeps or forgets its password.
pub async fn save(req: SaveRequest) -> Result<Saved, String> {
    let s = store()?;
    let name = req.name.trim().to_string();
    check_name(&name)?;
    if req.url.trim().is_empty() {
        return Err(format!("connection `{name}` has no URL"));
    }
    let url = mask_urls(req.url.trim());
    if let Some(pw) = req.password {
        let key = password_name(&name);
        blocking(move || {
            if pw.is_empty() {
                secret::delete(&key)
            } else {
                secret::set(&key, &pw)
            }
        })
        .await??;
    }
    sqlx::query(
        "INSERT INTO connections (name, url, updated_at) VALUES (?, ?, ?)
         ON CONFLICT (name) DO UPDATE SET url = excluded.url, updated_at = excluded.updated_at",
    )
    .bind(&name)
    .bind(&url)
    .bind(now_millis() as i64)
    .execute(&s.pool)
    .await
    .map_err(|e| e.to_string())?;
    let key = password_name(&name);
    let password_kept = blocking(move || secret::get(&key).is_some()).await?;
    Ok(Saved {
        name,
        url,
        password_kept,
    })
}

/// Deletes a saved connection and forgets its password; false if there was
/// none.
pub async fn delete(name: &str) -> Result<bool, String> {
    let s = store()?;
    let done = sqlx::query("DELETE FROM connections WHERE name = ?")
        .bind(name)
        .execute(&s.pool)
        .await
        .map_err(|e| e.to_string())?;
    let key = password_name(name);
    blocking(move || secret::delete(&key)).await??;
    Ok(done.rows_affected() > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_checked() {
        assert!(check_name("SALES_DB").is_ok());
        assert!(check_name("db2").is_ok());
        let e = check_name("売上").unwrap_err();
        assert!(e.contains("SALES_DB"), "{e}");
        assert!(check_name("2DB").is_err());
        assert!(check_name("").is_err());
    }
}
