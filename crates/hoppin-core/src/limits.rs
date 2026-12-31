//! How many threads a run uses and how much memory a step may hold.
//!
//! Set for the whole process: by `hoppin run --threads` and `--step-memory`,
//! or by the `HOPPIN_THREADS` and `HOPPIN_STEP_MEMORY` environment variables.

use std::cell::Cell;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Rows a sort, join or other holding step keeps in memory before it writes
/// temporary files, unless set.
pub const DEFAULT_STEP_MEMORY: usize = 256 * 1024 * 1024;

/// The most threads that can be asked for.
pub const MOST_THREADS: usize = 64;

/// 0: not set.
static THREADS: AtomicUsize = AtomicUsize::new(0);
static STEP_MEMORY: AtomicUsize = AtomicUsize::new(0);
static MEMORY: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    /// What [`step_memory`] says while a step is being made with a share of
    /// the whole run's memory. 0: not set.
    static SHARE: Cell<usize> = const { Cell::new(0) };
}

pub fn set_threads(threads: usize) {
    THREADS.store(threads.min(MOST_THREADS), Ordering::Relaxed);
}

pub fn set_step_memory(bytes: usize) {
    STEP_MEMORY.store(bytes, Ordering::Relaxed);
}

/// The number asked for, or `None` to leave it to the machine.
pub fn asked_threads() -> Option<usize> {
    match THREADS.load(Ordering::Relaxed) {
        0 => std::env::var("HOPPIN_THREADS")
            .ok()
            .and_then(|v| parse_threads(&v).ok()),
        n => Some(n),
    }
}

/// The threads to work with: the number asked for, or one for each CPU. With
/// 1, work is not split up, which also uses the least memory.
pub fn threads() -> usize {
    asked_threads().unwrap_or_else(|| std::thread::available_parallelism().map_or(1, |n| n.get()))
}

/// The memory all holding steps of a pipeline share, if asked for.
pub fn set_memory(bytes: usize) {
    MEMORY.store(bytes, Ordering::Relaxed);
}

pub fn asked_memory() -> Option<usize> {
    match MEMORY.load(Ordering::Relaxed) {
        0 => std::env::var("HOPPIN_MEMORY")
            .ok()
            .and_then(|v| parse_bytes(&v).ok()),
        n => Some(n),
    }
}

/// Runs `make` with [`step_memory`] cut to one of `holders` equal parts of
/// the memory asked for, if any was.
pub fn with_step_share<T>(holders: usize, make: impl FnOnce() -> T) -> T {
    let Some(total) = asked_memory() else {
        return make();
    };
    let mut share = (total / holders.max(1)).max(1);
    // A step's own limit holds where one was asked for too.
    if STEP_MEMORY.load(Ordering::Relaxed) != 0 || std::env::var_os("HOPPIN_STEP_MEMORY").is_some()
    {
        share = share.min(step_memory());
    }
    let before = SHARE.replace(share);
    let made = make();
    SHARE.set(before);
    made
}

pub fn step_memory() -> usize {
    let share = SHARE.get();
    if share != 0 {
        return share;
    }
    match STEP_MEMORY.load(Ordering::Relaxed) {
        0 => std::env::var("HOPPIN_STEP_MEMORY")
            .ok()
            .and_then(|v| parse_bytes(&v).ok())
            .unwrap_or(DEFAULT_STEP_MEMORY),
        n => n,
    }
}

/// Fails if an environment variable holds something that cannot be used.
pub fn check_env() -> Result<(), String> {
    if let Ok(v) = std::env::var("HOPPIN_THREADS") {
        parse_threads(&v).map_err(|e| format!("HOPPIN_THREADS: {e}"))?;
    }
    if let Ok(v) = std::env::var("HOPPIN_MEMORY") {
        parse_bytes(&v).map_err(|e| format!("HOPPIN_MEMORY: {e}"))?;
    }
    if let Ok(v) = std::env::var("HOPPIN_STEP_MEMORY") {
        parse_bytes(&v).map_err(|e| format!("HOPPIN_STEP_MEMORY: {e}"))?;
    }
    Ok(())
}

/// `1` to [`MOST_THREADS`].
pub fn parse_threads(text: &str) -> Result<usize, String> {
    match text.trim().parse() {
        Ok(n @ 1..=MOST_THREADS) => Ok(n),
        _ => Err(format!(
            "`{text}` is not a number of threads from 1 to {MOST_THREADS}"
        )),
    }
}

/// Bytes, or with `k`, `m` or `g` (1024s): `536870912`, `512m`, `2g`.
pub fn parse_bytes(text: &str) -> Result<usize, String> {
    let wrong = || format!("`{text}` is not a size such as 512m or 2g");
    let t = text.trim().to_ascii_lowercase();
    let t = t.strip_suffix('b').unwrap_or(&t);
    let (number, unit) = match t.char_indices().last() {
        Some((at, 'k')) => (&t[..at], 1usize << 10),
        Some((at, 'm')) => (&t[..at], 1 << 20),
        Some((at, 'g')) => (&t[..at], 1 << 30),
        _ => (t, 1),
    };
    match number.parse::<usize>() {
        Ok(n) if n > 0 => n.checked_mul(unit).ok_or_else(wrong),
        _ => Err(wrong()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_and_thread_counts() {
        assert_eq!(parse_bytes("512m"), Ok(512 << 20));
        assert_eq!(parse_bytes("2GB"), Ok(2 << 30));
        assert_eq!(parse_bytes("1000"), Ok(1000));
        for wrong in ["", "0", "m", "1.5g", "-1"] {
            assert!(parse_bytes(wrong).is_err(), "{wrong}");
        }
        assert_eq!(parse_threads("8"), Ok(8));
        assert!(parse_threads("0").is_err());
        assert!(parse_threads("65").is_err());
    }
}
