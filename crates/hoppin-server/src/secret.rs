//! Database passwords kept in the operating system's credential store:
//! Keychain on macOS, Credential Manager on Windows, the Secret Service
//! (GNOME Keyring, KWallet) on Linux. Hoppin never writes a password to a
//! file of its own.
//!
//! A password is kept under the service `hoppin` and the name of the
//! parameter it fills (`SALES_PASSWORD`), so every pipeline that uses the
//! connection `SALES` gets it, and so do scheduled runs.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use crate::pipeline::Pipeline;

const SERVICE: &str = "hoppin";
/// A service of its own for AI API keys: no `${NAME}` in a pipeline can
/// reach them through [`get`].
const AI_SERVICE: &str = "hoppin-ai";

/// Preserve the previous platform stores and service/account identity while
/// selecting the stable Linux backend with the patched D-Bus dependency.
fn initialize_store() -> keyring::Result<()> {
    #[cfg(target_os = "macos")]
    let store = apple_native_keyring_store::keychain::Store::new()?;
    #[cfg(target_os = "windows")]
    let store = windows_native_keyring_store::Store::new()?;
    #[cfg(all(
        unix,
        not(any(target_os = "macos", target_os = "ios", target_os = "android"))
    ))]
    let store = zbus_secret_service_keyring_store::Store::new()?;
    #[cfg(all(any(unix, windows), not(any(target_os = "ios", target_os = "android"))))]
    {
        keyring::set_default_store(store);
        Ok(())
    }
    #[cfg(not(all(any(unix, windows), not(any(target_os = "ios", target_os = "android")))))]
    Err(keyring::Error::NoDefaultStore)
}
fn entry(service: &str, name: &str) -> keyring::Result<keyring::Entry> {
    static STORE: OnceLock<keyring::Result<()>> = OnceLock::new();
    if STORE.get_or_init(initialize_store).is_err() {
        return Err(keyring::Error::NoDefaultStore);
    }
    keyring::Entry::new(service, name)
}

enum Backend {
    /// The operating system's store.
    Os,
    /// Only in this process (tests).
    Memory(Mutex<HashMap<String, String>>),
    /// `hoppin serve --no-keychain`.
    Off,
}

static BACKEND: OnceLock<Backend> = OnceLock::new();
static OS_WORKS: OnceLock<bool> = OnceLock::new();

fn backend() -> &'static Backend {
    BACKEND.get_or_init(|| Backend::Os)
}

/// Keeps passwords in memory only (for tests). Call before any other use.
pub fn use_memory() {
    let _ = BACKEND.set(Backend::Memory(Mutex::new(HashMap::new())));
}

/// Never reads or writes the credential store. Call before any other use.
pub fn turn_off() {
    let _ = BACKEND.set(Backend::Off);
}

/// Whether passwords can be kept. May block (the store can ask the user).
pub fn available() -> bool {
    match backend() {
        Backend::Os => *OS_WORKS.get_or_init(|| {
            entry(SERVICE, "hoppin-probe")
                .is_ok_and(|e| matches!(e.get_password(), Ok(_) | Err(keyring::Error::NoEntry)))
        }),
        Backend::Memory(_) => true,
        Backend::Off => false,
    }
}

/// The password kept for `name`, if any. May block.
pub fn get(name: &str) -> Option<String> {
    match backend() {
        Backend::Os => {
            if !available() {
                return None;
            }
            entry(SERVICE, name).ok()?.get_password().ok()
        }
        Backend::Memory(m) => m.lock().ok()?.get(name).cloned(),
        Backend::Off => None,
    }
}

/// The AI API key kept for `provider`, if any. May block.
pub(crate) fn ai_get(provider: &str) -> Option<String> {
    match backend() {
        Backend::Os => {
            if !available() {
                return None;
            }
            entry(AI_SERVICE, provider).ok()?.get_password().ok()
        }
        Backend::Memory(m) => m.lock().ok()?.get(&ai_slot(provider)).cloned(),
        Backend::Off => None,
    }
}

/// Keeps an AI API key in the credential store; false when there is none.
pub(crate) fn ai_set(provider: &str, key: &str) -> Result<bool, String> {
    match backend() {
        Backend::Os => {
            if !available() {
                return Ok(false);
            }
            entry(AI_SERVICE, provider)
                .and_then(|e| e.set_password(key))
                .map_err(|e| format!("could not keep the API key: {e}"))?;
            Ok(true)
        }
        Backend::Memory(m) => {
            m.lock()
                .map_err(|e| e.to_string())?
                .insert(ai_slot(provider), key.into());
            Ok(true)
        }
        Backend::Off => Ok(false),
    }
}

/// Forgets the AI API key of `provider` (none kept is fine). May block.
pub(crate) fn ai_delete(provider: &str) -> Result<(), String> {
    match backend() {
        Backend::Os => {
            if !available() {
                return Ok(());
            }
            match entry(AI_SERVICE, provider).and_then(|e| e.delete_credential()) {
                Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
                Err(e) => Err(format!("could not remove the API key: {e}")),
            }
        }
        Backend::Memory(m) => {
            m.lock()
                .map_err(|e| e.to_string())?
                .remove(&ai_slot(provider));
            Ok(())
        }
        Backend::Off => Ok(()),
    }
}

/// Parameter names cannot hold a NUL, so no pipeline can ask for this slot.
fn ai_slot(provider: &str) -> String {
    format!("\0{AI_SERVICE}\0{provider}")
}

/// Keeps `password` for `name`. May block.
pub fn set(name: &str, password: &str) -> Result<(), String> {
    match backend() {
        Backend::Os => {
            if !available() {
                return Err(unavailable());
            }
            entry(SERVICE, name)
                .and_then(|e| e.set_password(password))
                .map_err(|e| format!("could not keep the password of {name}: {e}"))
        }
        Backend::Memory(m) => {
            m.lock()
                .map_err(|e| e.to_string())?
                .insert(name.into(), password.into());
            Ok(())
        }
        Backend::Off => Err(unavailable()),
    }
}

/// Forgets the password kept for `name` (none kept is fine). May block.
pub fn delete(name: &str) -> Result<(), String> {
    match backend() {
        Backend::Os => {
            if !available() {
                return Ok(());
            }
            match entry(SERVICE, name).and_then(|e| e.delete_credential()) {
                Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
                Err(e) => Err(format!("could not remove the password of {name}: {e}")),
            }
        }
        Backend::Memory(m) => {
            m.lock().map_err(|e| e.to_string())?.remove(name);
            Ok(())
        }
        Backend::Off => Ok(()),
    }
}

fn unavailable() -> String {
    "this computer has no credential store Hoppin can use (on Linux: a Secret Service such as GNOME Keyring); give the password as an environment variable instead".into()
}

/// Whether a parameter name looks like it holds a password.
pub fn is_password(name: &str) -> bool {
    let n = name.to_ascii_uppercase();
    ["PASSWORD", "PASS", "PWD", "SECRET", "TOKEN", "KEY"]
        .iter()
        .any(|w| n.contains(w))
}

/// Password-like names `p` needs: parameters with no value and `${NAME}`
/// references in parameter values and settings that are not parameters.
pub fn wanted(p: &Pipeline) -> Vec<String> {
    wanted_in(
        &p.parameters,
        p.steps
            .iter()
            .flat_map(|s| s.fields.iter().map(|f| f.value.as_str()))
            .chain(p.functions.iter().map(|f| f.1.as_str()))
            .chain(p.function_files.iter().map(String::as_str)),
    )
}

/// Like [`wanted`], for `parameters` and other `texts` that may name them.
pub fn wanted_in<'a>(
    parameters: &'a [(String, String)],
    texts: impl Iterator<Item = &'a str>,
) -> Vec<String> {
    let mut out: Vec<String> = parameters
        .iter()
        .filter(|(k, v)| v.is_empty() && is_password(k))
        .map(|(k, _)| k.clone())
        .collect();
    for t in parameters.iter().map(|(_, v)| v.as_str()).chain(texts) {
        let mut rest = t;
        while let Some(at) = rest.find("${") {
            rest = &rest[at + 2..];
            let Some(end) = rest.find('}') else { break };
            let name = rest[..end].split(":-").next().unwrap_or_default();
            if is_password(name)
                && !out.iter().any(|x| x == name)
                && !parameters.iter().any(|(k, v)| k == name && !v.is_empty())
            {
                out.push(name.to_string());
            }
            rest = &rest[end + 1..];
        }
    }
    out
}

/// `secrets` plus the kept passwords `p` needs that are given neither
/// there nor as environment variables. May block.
pub fn fill(p: &Pipeline, secrets: &[(String, String)]) -> Vec<(String, String)> {
    fill_names(wanted(p), secrets)
}

/// `secrets` plus the kept passwords of `names` not given there nor as
/// environment variables. May block.
pub fn fill_names(names: Vec<String>, secrets: &[(String, String)]) -> Vec<(String, String)> {
    let mut out = secrets.to_vec();
    if matches!(backend(), Backend::Off) {
        return out;
    }
    for name in names {
        if out.iter().any(|(k, _)| *k == name) || std::env::var_os(&name).is_some() {
            continue;
        }
        if let Some(v) = get(&name) {
            out.push((name, v));
        }
    }
    out
}

#[cfg(test)]
#[path = "../tests/unit/secret_tests.rs"]
mod tests;
