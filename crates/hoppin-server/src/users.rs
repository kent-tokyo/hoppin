//! Users, passwords, sessions and roles of `hoppin serve`.
//!
//! Kept in `.hoppin/users.sqlite` in the folder `hoppin serve` works in.
//! Sign-in is off until the first user is added (`hoppin users add`), so
//! one person working alone sees no change. An administrator may do
//! everything. Anyone else may see, run or change the pipelines and
//! workflows in the folder as their roles say, each on its own: which
//! requests that takes is decided in [`crate::auth`], what they do is in
//! [`crate::allowed`].
//!
//! Passwords are kept as Argon2id hashes and session cookies as SHA-256
//! hashes, so the file does not let its reader sign in.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::Mutex;

use argon2::Argon2;
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::Row;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePool, SqlitePoolOptions};

use crate::history::{keep_private, now_millis};

/// Shortest password accepted.
pub const MIN_PASSWORD: usize = 10;
/// Longest text hashed.
const MAX_PASSWORD: usize = 256;
/// How long a sign-in lasts.
pub const SESSION_MILLIS: u64 = 12 * 60 * 60 * 1000;
/// Wrong passwords in a row before a name has to wait.
const TRIES: u32 = 5;
const WAIT_MILLIS: u64 = 30_000;
/// Names remembered for that.
const MAX_WAITING: usize = 10_000;

/// A user, without the password.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct User {
    pub name: String,
    /// May do everything, whatever the roles say.
    pub admin: bool,
    pub roles: Vec<String>,
    /// The password was set by someone else and must be changed first.
    pub must_change: bool,
}

/// What may be done with a file. None implies another, but changing a
/// definition takes seeing it ([`Can::made_whole`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Can {
    /// See the definition (passwords in it are hidden).
    #[serde(default)]
    pub view: bool,
    /// Run it as saved.
    #[serde(default)]
    pub run: bool,
    /// Change it.
    #[serde(default)]
    pub edit: bool,
}

impl Can {
    pub const ALL: Can = Can {
        view: true,
        run: true,
        edit: true,
    };

    pub fn any(self) -> bool {
        self.view || self.run || self.edit
    }

    fn made_whole(self) -> Can {
        Can {
            view: self.view || self.edit,
            ..self
        }
    }
}

/// What a role lets its users do with some files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Grant {
    /// A file in the folder (`sales/monthly.hoppin.toml`) or a pattern:
    /// `sales/*` for a folder, `sales/**` for the folders below it too.
    pub workflow: String,
    #[serde(flatten)]
    pub can: Can,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Role {
    pub name: String,
    #[serde(default)]
    pub grants: Vec<Grant>,
    /// Parameters its users may give a value for in a run.
    #[serde(default)]
    pub parameters: Vec<String>,
    /// Its users may also change files, connections and commands in the
    /// definitions they edit (see [`crate::edits`]). With that they can do
    /// whatever `hoppin serve` can on this computer.
    #[serde(default)]
    pub trusted: bool,
}

/// What the roles of a user add up to for one file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Allowed {
    pub can: Can,
    /// Parameters that may be given in a run.
    pub parameters: Vec<String>,
    pub trusted: bool,
}

impl Grant {
    fn covers(&self, path: &str) -> bool {
        let options = glob::MatchOptions {
            case_sensitive: true,
            require_literal_separator: true,
            require_literal_leading_dot: true,
        };
        self.workflow == path
            || glob::Pattern::new(&self.workflow).is_ok_and(|p| p.matches_with(path, options))
    }
}

/// Why someone could not sign in.
#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
    /// The name or the password is wrong (not said which).
    Wrong,
    /// Too many wrong passwords: try again in this many seconds.
    Wait(u64),
    Failed(String),
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS users (
    name TEXT PRIMARY KEY,
    password TEXT NOT NULL,
    admin INTEGER NOT NULL,
    roles TEXT NOT NULL,
    must_change INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS roles (
    name TEXT PRIMARY KEY,
    grants TEXT NOT NULL,
    parameters TEXT NOT NULL,
    trusted INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS sessions (
    id TEXT PRIMARY KEY,
    user TEXT NOT NULL,
    expires_at INTEGER NOT NULL
);
";

#[derive(Debug)]
pub struct Users {
    pool: SqlitePool,
    /// Name → wrong passwords in a row, and until when it has to wait.
    waiting: Mutex<HashMap<String, (u32, u64)>>,
    /// Hashing takes 19 MiB each time: two at once at most.
    hashing: tokio::sync::Semaphore,
}

/// Where the users of the folder `dir` are kept.
pub fn default_path(dir: &Path) -> PathBuf {
    dir.join(".hoppin").join("users.sqlite")
}

/// The name as it is kept: `Ｔａｎａｋａ ` and `tanaka` are the same user.
fn normal(name: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    name.trim().nfkc().flat_map(char::to_lowercase).collect()
}

fn check_name(what: &str, name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err(format!("the {what} needs a name"));
    }
    if name.chars().count() > 64 || name.chars().any(char::is_control) {
        return Err(format!("the name of a {what} is at most 64 characters"));
    }
    Ok(())
}

fn check_password(password: &str) -> Result<(), String> {
    if password.chars().count() < MIN_PASSWORD {
        Err(format!(
            "use a password of {MIN_PASSWORD} or more characters"
        ))
    } else if password.len() > MAX_PASSWORD {
        Err(format!("the password is longer than {MAX_PASSWORD} bytes"))
    } else {
        Ok(())
    }
}

/// A password to hand to a new user: 16 characters that are not mistaken
/// for one another (80 bits).
pub fn new_password() -> Result<String, String> {
    const LETTERS: &[u8; 32] = b"abcdefghijkmnpqrstuvwxyz23456789";
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|e| format!("cannot make a password: {e}"))?;
    Ok(bytes
        .iter()
        .map(|b| char::from(LETTERS[usize::from(*b) % LETTERS.len()]))
        .collect())
}

fn hash(password: &str) -> Result<String, String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|e| format!("cannot make a salt: {e}"))?;
    let salt = SaltString::encode_b64(&bytes).map_err(|e| e.to_string())?;
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| e.to_string())
}

fn verify(password: &str, kept: &str) -> bool {
    PasswordHash::new(kept).is_ok_and(|h| {
        Argon2::default()
            .verify_password(password.as_bytes(), &h)
            .is_ok()
    })
}

fn session_id(token: &str) -> String {
    Sha256::digest(token.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn list_of(text: &str) -> Vec<String> {
    serde_json::from_str(text).unwrap_or_default()
}

fn json<T: Serialize>(list: &[T]) -> String {
    serde_json::to_string(list).unwrap_or_else(|_| "[]".into())
}

fn user_of(r: &sqlx::sqlite::SqliteRow) -> User {
    User {
        name: r.get("name"),
        admin: r.get::<i64, _>("admin") != 0,
        roles: list_of(&r.get::<String, _>("roles")),
        must_change: r.get::<i64, _>("must_change") != 0,
    }
}

fn failed(e: sqlx::Error) -> String {
    format!("users file: {e}")
}

impl Users {
    /// Opens (or creates) the users file.
    pub async fn open(path: &Path) -> Result<Users, String> {
        let what = |e: String| format!("users file {}: {e}", path.display());
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir).map_err(|e| what(e.to_string()))?;
        }
        keep_private(path).map_err(|e| what(e.to_string()))?;
        let options = SqliteConnectOptions::from_str("sqlite:")
            .map_err(|e| what(e.to_string()))?
            .filename(path)
            .create_if_missing(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .map_err(|e| what(e.to_string()))?;
        sqlx::raw_sql(SCHEMA)
            .execute(&pool)
            .await
            .map_err(|e| what(e.to_string()))?;
        Ok(Users {
            pool,
            waiting: Mutex::default(),
            hashing: tokio::sync::Semaphore::new(2),
        })
    }

    /// The users of the folder `dir`; none when no user was ever added,
    /// and then no one is asked to sign in.
    pub async fn of_folder(dir: &Path) -> Result<Option<Users>, String> {
        let path = default_path(dir);
        if !path.try_exists().map_err(|e| e.to_string())? {
            return Ok(None);
        }
        let users = Users::open(&path).await?;
        Ok((!users.list().await?.is_empty()).then_some(users))
    }

    pub async fn list(&self) -> Result<Vec<User>, String> {
        let rows = sqlx::query("SELECT name, admin, roles, must_change FROM users ORDER BY name")
            .fetch_all(&self.pool)
            .await
            .map_err(failed)?;
        Ok(rows.iter().map(user_of).collect())
    }

    pub async fn roles(&self) -> Result<Vec<Role>, String> {
        let rows = sqlx::query("SELECT name, grants, parameters, trusted FROM roles ORDER BY name")
            .fetch_all(&self.pool)
            .await
            .map_err(failed)?;
        Ok(rows
            .iter()
            .map(|r| Role {
                name: r.get("name"),
                grants: serde_json::from_str(r.get("grants")).unwrap_or_default(),
                parameters: list_of(&r.get::<String, _>("parameters")),
                trusted: r.get::<i64, _>("trusted") != 0,
            })
            .collect())
    }

    async fn hashed(&self, password: &str) -> Result<String, String> {
        check_password(password)?;
        let _permit = self.hashing.acquire().await.map_err(|e| e.to_string())?;
        let password = password.to_string();
        tokio::task::spawn_blocking(move || hash(&password))
            .await
            .map_err(|e| e.to_string())?
    }

    /// Adds a user with a first password, to be changed at the first
    /// sign-in. The first user must be an administrator.
    pub async fn add(
        &self,
        name: &str,
        admin: bool,
        roles: &[String],
        password: &str,
    ) -> Result<User, String> {
        let name = normal(name);
        check_name("user", &name)?;
        let password = self.hashed(password).await?;
        let mut tx = self.pool.begin().await.map_err(failed)?;
        check_roles(&mut tx, roles).await?;
        let added = sqlx::query(
            "INSERT INTO users (name, password, admin, roles, must_change) \
             VALUES (?, ?, ?, ?, 1) ON CONFLICT DO NOTHING",
        )
        .bind(&name)
        .bind(password)
        .bind(admin)
        .bind(json(roles))
        .execute(&mut *tx)
        .await
        .map_err(failed)?;
        if added.rows_affected() == 0 {
            return Err(format!("there is already a user {name}"));
        }
        check_admin(&mut tx).await?;
        tx.commit().await.map_err(failed)?;
        Ok(User {
            name,
            admin,
            roles: roles.to_vec(),
            must_change: true,
        })
    }

    /// Changes what a user may do; it holds from their next request.
    pub async fn change(&self, name: &str, admin: bool, roles: &[String]) -> Result<(), String> {
        let name = normal(name);
        let mut tx = self.pool.begin().await.map_err(failed)?;
        check_roles(&mut tx, roles).await?;
        let changed = sqlx::query("UPDATE users SET admin = ?, roles = ? WHERE name = ?")
            .bind(admin)
            .bind(json(roles))
            .bind(&name)
            .execute(&mut *tx)
            .await
            .map_err(failed)?;
        if changed.rows_affected() == 0 {
            return Err(format!("no user {name}"));
        }
        check_admin(&mut tx).await?;
        tx.commit().await.map_err(failed)
    }

    /// Sets a password and signs the user out everywhere. `must_change`:
    /// someone else chose it.
    pub async fn set_password(
        &self,
        name: &str,
        password: &str,
        must_change: bool,
    ) -> Result<(), String> {
        let name = normal(name);
        let password = self.hashed(password).await?;
        let mut tx = self.pool.begin().await.map_err(failed)?;
        let changed = sqlx::query("UPDATE users SET password = ?, must_change = ? WHERE name = ?")
            .bind(password)
            .bind(must_change)
            .bind(&name)
            .execute(&mut *tx)
            .await
            .map_err(failed)?;
        if changed.rows_affected() == 0 {
            return Err(format!("no user {name}"));
        }
        sqlx::query("DELETE FROM sessions WHERE user = ?")
            .bind(&name)
            .execute(&mut *tx)
            .await
            .map_err(failed)?;
        tx.commit().await.map_err(failed)?;
        self.waiting.lock().expect("not poisoned").remove(&name);
        Ok(())
    }

    /// Removes a user and signs them out.
    pub async fn remove(&self, name: &str) -> Result<(), String> {
        let name = normal(name);
        let mut tx = self.pool.begin().await.map_err(failed)?;
        let removed = sqlx::query("DELETE FROM users WHERE name = ?")
            .bind(&name)
            .execute(&mut *tx)
            .await
            .map_err(failed)?;
        if removed.rows_affected() == 0 {
            return Err(format!("no user {name}"));
        }
        sqlx::query("DELETE FROM sessions WHERE user = ?")
            .bind(&name)
            .execute(&mut *tx)
            .await
            .map_err(failed)?;
        check_admin(&mut tx).await?;
        tx.commit().await.map_err(failed)
    }

    /// Removes every user (roles stay): `hoppin serve` asks no one to sign
    /// in from its next start. One already running lets no one in.
    pub async fn remove_all(&self) -> Result<(), String> {
        sqlx::raw_sql("DELETE FROM sessions; DELETE FROM users;")
            .execute(&self.pool)
            .await
            .map(|_| ())
            .map_err(failed)
    }

    /// Adds a role or replaces the one of that name.
    pub async fn save_role(&self, role: &Role) -> Result<(), String> {
        let name = role.name.trim();
        check_name("role", name)?;
        let mut grants = role.grants.clone();
        grants.retain(|g| g.can.any());
        for g in &mut grants {
            g.can = g.can.made_whole();
            let w = g.workflow.as_str();
            if w.trim().is_empty() {
                return Err("a workflow of the role is empty".into());
            }
            if w.starts_with('/') || w.contains('\\') || w.split('/').any(|p| p == "..") {
                return Err(format!(
                    "{w}: give the path from the folder hoppin serve works in, with `/`"
                ));
            }
            glob::Pattern::new(w).map_err(|e| format!("{w}: {e}"))?;
        }
        sqlx::query(
            "INSERT INTO roles (name, grants, parameters, trusted) VALUES (?, ?, ?, ?) \
             ON CONFLICT (name) DO UPDATE SET grants = excluded.grants, \
             parameters = excluded.parameters, trusted = excluded.trusted",
        )
        .bind(name)
        .bind(json(&grants))
        .bind(json(&role.parameters))
        .bind(role.trusted)
        .execute(&self.pool)
        .await
        .map(|_| ())
        .map_err(failed)
    }

    /// Removes a role, also from its users.
    pub async fn remove_role(&self, name: &str) -> Result<(), String> {
        let mut tx = self.pool.begin().await.map_err(failed)?;
        let removed = sqlx::query("DELETE FROM roles WHERE name = ?")
            .bind(name)
            .execute(&mut *tx)
            .await
            .map_err(failed)?;
        if removed.rows_affected() == 0 {
            return Err(format!("no role {name}"));
        }
        let rows = sqlx::query("SELECT name, admin, roles, must_change FROM users")
            .fetch_all(&mut *tx)
            .await
            .map_err(failed)?;
        for mut u in rows.iter().map(user_of) {
            if u.roles.iter().any(|r| r == name) {
                u.roles.retain(|r| r != name);
                sqlx::query("UPDATE users SET roles = ? WHERE name = ?")
                    .bind(json(&u.roles))
                    .bind(&u.name)
                    .execute(&mut *tx)
                    .await
                    .map_err(failed)?;
            }
        }
        tx.commit().await.map_err(failed)
    }

    /// Whether `password` is the password of `name`, slowing down guesses.
    async fn check(&self, name: &str, password: &str) -> Result<User, Refused> {
        // Before anything slow, for those who have to wait anyway.
        self.may_try(name)?;
        let row = sqlx::query(
            "SELECT name, admin, roles, must_change, password FROM users WHERE name = ?",
        )
        .bind(name)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| Refused::Failed(failed(e)))?;
        let kept: Option<String> = row.as_ref().map(|r| r.get("password"));
        let given = password.to_string();
        let right = {
            let _permit = self
                .hashing
                .acquire()
                .await
                .map_err(|e| Refused::Failed(e.to_string()))?;
            // Counted before it is compared: of many guesses sent at once,
            // no more are looked at than of guesses sent one by one.
            self.count_try(name)?;
            tokio::task::spawn_blocking(move || {
                if given.len() > MAX_PASSWORD {
                    return false;
                }
                match kept {
                    Some(kept) => verify(&given, &kept),
                    // As slow as for a user who exists.
                    None => {
                        let _ = hash(&given);
                        false
                    }
                }
            })
            .await
            .map_err(|e| Refused::Failed(e.to_string()))?
        };
        match row {
            Some(row) if right => {
                self.waiting.lock().expect("not poisoned").remove(name);
                Ok(user_of(&row))
            }
            _ => Err(Refused::Wrong),
        }
    }

    /// Refuses `name` while it has to wait.
    fn may_try(&self, name: &str) -> Result<(), Refused> {
        let now = now_millis();
        let waiting = self.waiting.lock().expect("not poisoned");
        match waiting.get(name) {
            Some((_, until)) if *until > now => Err(Refused::Wait((until - now).div_ceil(1000))),
            _ => Ok(()),
        }
    }

    /// Counts a try as a wrong one, which a right password takes back.
    fn count_try(&self, name: &str) -> Result<(), Refused> {
        let now = now_millis();
        let mut waiting = self.waiting.lock().expect("not poisoned");
        if waiting.len() >= MAX_WAITING {
            waiting.retain(|_, (_, until)| *until > now);
        }
        let (tries, until) = waiting.entry(name.to_string()).or_default();
        if *until > now {
            return Err(Refused::Wait((*until - now).div_ceil(1000)));
        }
        *tries += 1;
        if *tries >= TRIES {
            *until = now + WAIT_MILLIS;
        }
        Ok(())
    }

    async fn begin_session(&self, name: &str) -> Result<String, String> {
        let token = crate::auth::new_token()?;
        let now = now_millis();
        sqlx::query("DELETE FROM sessions WHERE expires_at <= ?")
            .bind(now as i64)
            .execute(&self.pool)
            .await
            .map_err(failed)?;
        sqlx::query("INSERT INTO sessions (id, user, expires_at) VALUES (?, ?, ?)")
            .bind(session_id(&token))
            .bind(name)
            .bind((now + SESSION_MILLIS) as i64)
            .execute(&self.pool)
            .await
            .map_err(failed)?;
        Ok(token)
    }

    /// Signs in; returns the session for the cookie.
    pub async fn sign_in(&self, name: &str, password: &str) -> Result<(User, String), Refused> {
        let user = self.check(&normal(name), password).await?;
        let session = self
            .begin_session(&user.name)
            .await
            .map_err(Refused::Failed)?;
        Ok((user, session))
    }

    /// A user changes their own password; every other session of theirs
    /// ends. Returns the new session.
    pub async fn change_own(&self, name: &str, old: &str, new: &str) -> Result<String, Refused> {
        self.check(name, old).await?;
        if old == new {
            return Err(Refused::Failed("the new password is the old one".into()));
        }
        self.set_password(name, new, false)
            .await
            .map_err(Refused::Failed)?;
        self.begin_session(name).await.map_err(Refused::Failed)
    }

    pub async fn sign_out(&self, session: &str) -> Result<(), String> {
        sqlx::query("DELETE FROM sessions WHERE id = ?")
            .bind(session_id(session))
            .execute(&self.pool)
            .await
            .map(|_| ())
            .map_err(failed)
    }

    /// Who a session belongs to, as they are now.
    pub async fn of_session(&self, session: &str) -> Result<Option<User>, String> {
        let row = sqlx::query(
            "SELECT u.name, u.admin, u.roles, u.must_change FROM sessions s \
             JOIN users u ON u.name = s.user WHERE s.id = ? AND s.expires_at > ?",
        )
        .bind(session_id(session))
        .bind(now_millis() as i64)
        .fetch_optional(&self.pool)
        .await
        .map_err(failed)?;
        Ok(row.as_ref().map(user_of))
    }

    /// The roles of `user`.
    pub async fn roles_of(&self, user: &User) -> Result<Vec<Role>, String> {
        let mut roles = self.roles().await?;
        roles.retain(|r| user.roles.contains(&r.name));
        Ok(roles)
    }
}

/// What `roles` together let their users do with `path`. Parameters count
/// only where the same role lets them run the file, and trust only where it
/// lets them change it.
pub fn allowed(roles: &[Role], path: &str) -> Allowed {
    let mut sum = Allowed::default();
    for r in roles {
        let mut can = Can::default();
        for g in r.grants.iter().filter(|g| g.covers(path)) {
            can.view |= g.can.view;
            can.run |= g.can.run;
            can.edit |= g.can.edit;
        }
        if can.run {
            sum.parameters.extend(r.parameters.iter().cloned());
        }
        sum.trusted |= can.edit && r.trusted;
        sum.can.view |= can.view;
        sum.can.run |= can.run;
        sum.can.edit |= can.edit;
    }
    sum.can = sum.can.made_whole();
    sum
}

async fn check_roles(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    roles: &[String],
) -> Result<(), String> {
    for r in roles {
        let known = sqlx::query("SELECT 1 FROM roles WHERE name = ?")
            .bind(r)
            .fetch_optional(&mut **tx)
            .await
            .map_err(failed)?;
        if known.is_none() {
            return Err(format!("no role {r}: add it first"));
        }
    }
    Ok(())
}

/// Refuses a change that leaves no one to manage users.
async fn check_admin(tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>) -> Result<(), String> {
    let admins: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users WHERE admin <> 0")
        .fetch_one(&mut **tx)
        .await
        .map_err(failed)?;
    if admins == 0 {
        return Err("at least one user must be an administrator".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Grants as `rwx`-like letters: `v`iew, `r`un, `e`dit.
    fn role(name: &str, grants: &[(&str, &str)], parameters: &[&str]) -> Role {
        Role {
            name: name.into(),
            grants: grants
                .iter()
                .map(|(w, can)| Grant {
                    workflow: w.to_string(),
                    can: Can {
                        view: can.contains('v'),
                        run: can.contains('r'),
                        edit: can.contains('e'),
                    },
                })
                .collect(),
            parameters: parameters.iter().map(|s| s.to_string()).collect(),
            trusted: false,
        }
    }

    fn letters(roles: &[Role], path: &str) -> String {
        let can = allowed(roles, path).can;
        [(can.view, 'v'), (can.run, 'r'), (can.edit, 'e')]
            .iter()
            .filter(|(on, _)| *on)
            .map(|(_, c)| *c)
            .collect()
    }

    #[test]
    fn roles_cover_files_and_folders() {
        let sales = [role(
            "sales",
            &[("経理/*", "r"), ("all/**", "r"), ("a[1].toml", "r")],
            &["MONTH"],
        )];
        for yes in ["経理/x.toml", "all/x.toml", "all/b/x.toml", "a[1].toml"] {
            assert_eq!(letters(&sales, yes), "r", "{yes}");
        }
        for no in ["x.toml", "経理/b/x.toml", "経理部/x.toml", "All/x.toml"] {
            assert_eq!(letters(&sales, no), "", "{no}");
        }
    }

    #[test]
    fn each_permission_stands_alone() {
        let roles = [role(
            "a",
            &[
                ("v", "v"),
                ("r", "r"),
                ("vr", "vr"),
                ("e", "e"),
                ("er", "er"),
            ],
            &["MONTH"],
        )];
        for (path, can) in [
            ("v", "v"),
            ("r", "r"),
            ("vr", "vr"),
            ("e", "ve"),
            ("er", "vre"),
        ] {
            assert_eq!(letters(&roles, path), can);
        }
        // Roles add up; parameters and trust stay with the files of a role.
        let mut b = role("b", &[("v", "r"), ("x", "e")], &["YEAR"]);
        b.trusted = true;
        let both = [roles[0].clone(), b];
        assert_eq!(letters(&both, "v"), "vr");
        assert_eq!(allowed(&both, "v").parameters, ["YEAR"]);
        assert_eq!(allowed(&both, "r").parameters, ["MONTH"]);
        assert!(!allowed(&both, "v").trusted && !allowed(&both, "e").trusted);
        assert!(allowed(&both, "x").trusted);
    }

    #[tokio::test]
    async fn users_sign_in_and_out() {
        let dir = tempfile::tempdir().unwrap();
        assert!(Users::of_folder(dir.path()).await.unwrap().is_none());
        let u = Users::open(&default_path(dir.path())).await.unwrap();
        assert!(Users::of_folder(dir.path()).await.unwrap().is_none());
        assert!(u.add("a", false, &[], "first password").await.is_err());
        assert!(u.add("Admin", true, &[], "short").await.is_err());
        u.add("Admin", true, &[], "first password").await.unwrap();
        assert!(
            u.add("ａｄｍｉｎ", true, &[], "first password")
                .await
                .is_err()
        );
        assert!(
            u.add("b", false, &["x".into()], "first password")
                .await
                .is_err()
        );
        u.save_role(&role("x", &[("*", "e"), ("y", "")], &[]))
            .await
            .unwrap();
        assert_eq!(u.roles().await.unwrap(), [role("x", &[("*", "ve")], &[])]);
        u.add("b", false, &["x".into()], "first password")
            .await
            .unwrap();
        assert!(Users::of_folder(dir.path()).await.unwrap().is_some());

        // The last administrator stays one.
        assert!(u.change("admin", false, &[]).await.is_err());
        assert!(u.remove("admin").await.is_err());

        let (who, session) = u.sign_in("B", "first password").await.unwrap();
        assert!(who.must_change && !who.admin);
        assert_eq!(u.of_session(&session).await.unwrap(), Some(who));
        let changed = u
            .change_own("b", "first password", "second password")
            .await
            .unwrap();
        assert_eq!(u.of_session(&session).await.unwrap(), None);
        assert!(!u.of_session(&changed).await.unwrap().unwrap().must_change);

        u.remove_role("x").await.unwrap();
        assert!(
            u.of_session(&changed)
                .await
                .unwrap()
                .unwrap()
                .roles
                .is_empty()
        );
        u.remove("b").await.unwrap();
        assert_eq!(u.of_session(&changed).await.unwrap(), None);

        let (_, session) = u.sign_in("admin", "first password").await.unwrap();
        u.sign_out(&session).await.unwrap();
        assert_eq!(u.of_session(&session).await.unwrap(), None);
        // Neither the password nor the session can be read from the file.
        let raw = std::fs::read(default_path(dir.path())).unwrap();
        assert!(!raw.windows(14).any(|w| w == b"first password"));
    }

    #[tokio::test]
    async fn guesses_have_to_wait() {
        let dir = tempfile::tempdir().unwrap();
        let u = Users::open(&default_path(dir.path())).await.unwrap();
        u.add("admin", true, &[], "first password").await.unwrap();
        for _ in 0..TRIES {
            assert_eq!(
                u.sign_in("admin", "guess").await.err(),
                Some(Refused::Wrong)
            );
        }
        assert!(matches!(
            u.sign_in("admin", "first password").await,
            Err(Refused::Wait(1..=30))
        ));
        assert_eq!(
            u.sign_in("nobody", "guess").await.err(),
            Some(Refused::Wrong)
        );
        // A password set anew lets the user in at once.
        u.set_password("admin", "another password", true)
            .await
            .unwrap();
        assert!(u.sign_in("admin", "another password").await.is_ok());
    }

    #[tokio::test]
    async fn guesses_sent_at_once_have_to_wait_too() {
        let dir = tempfile::tempdir().unwrap();
        let u = Users::open(&default_path(dir.path())).await.unwrap();
        u.add("admin", true, &[], "first password").await.unwrap();
        let u = std::sync::Arc::new(u);
        let mut all = tokio::task::JoinSet::new();
        for _ in 0..20 {
            let u = u.clone();
            all.spawn(async move { u.sign_in("admin", "guess").await.err() });
        }
        let answers = all.join_all().await;
        let looked_at = answers.iter().filter(|a| **a == Some(Refused::Wrong));
        assert_eq!(looked_at.count(), TRIES as usize);
        assert!(matches!(
            u.sign_in("admin", "first password").await,
            Err(Refused::Wait(_))
        ));
    }

    /// Writes what [`allowed`] answers for every case, for
    /// `formal/access/Check.lean` to compare with its model.
    #[test]
    fn access_matrix() {
        let Ok(file) = std::env::var("HOPPIN_ACCESS_CASES") else {
            return;
        };
        let patterns = ["a/x", "a/*", "a/**", "ab/*", "*", "**"];
        let paths = [
            "a/x", "a/y", "a/b/x", "ab/x", "a/.h", "a/.h/x", "a/b/.h", "x", ".h",
        ];
        let mut roles = Vec::new();
        for (p, pattern) in patterns.iter().enumerate() {
            for bits in 0..8 {
                for trusted in [false, true] {
                    // A second grant, to add up within one role.
                    let other = patterns[(p + 1 + bits) % patterns.len()];
                    let second = if bits % 3 == 0 { "010" } else { "100" };
                    let first = format!("{}{}{}", bits >> 2 & 1, bits >> 1 & 1, bits & 1);
                    roles.push((trusted, [(*pattern, first), (other, second.to_string())]));
                }
            }
        }
        let built = |n: usize| {
            let (trusted, grants) = &roles[n];
            let grants: Vec<(&str, String)> = grants
                .iter()
                .map(|(w, bits)| {
                    let can = "vre"
                        .chars()
                        .zip(bits.chars())
                        .filter_map(|(c, b)| (b == '1').then_some(c))
                        .collect();
                    (*w, can)
                })
                .collect();
            let grants: Vec<(&str, &str)> = grants.iter().map(|(w, c)| (*w, c.as_str())).collect();
            let parameter = format!("p{n}");
            let mut r = role("r", &grants, &[&parameter]);
            r.trusted = *trusted;
            r
        };
        let told = |n: usize| {
            let (trusted, grants) = &roles[n];
            let grants: Vec<String> = grants.iter().map(|(w, b)| format!("{w}={b}")).collect();
            format!("{},p{n},{}", u8::from(*trusted), grants.join("+"))
        };
        let mut out = String::new();
        for i in 0..roles.len() {
            for j in (i % 7..roles.len()).step_by(7) {
                let pair = [built(i), built(j)];
                for path in paths {
                    let a = allowed(&pair, path);
                    out.push_str(&format!(
                        "{path} {};{} {}{}{}{}:{}\n",
                        told(i),
                        told(j),
                        u8::from(a.can.view),
                        u8::from(a.can.run),
                        u8::from(a.can.edit),
                        u8::from(a.trusted),
                        a.parameters.join(","),
                    ));
                }
            }
        }
        std::fs::write(file, out).unwrap();
    }
}
