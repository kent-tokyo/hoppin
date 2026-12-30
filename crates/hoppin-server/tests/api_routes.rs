//! The HTTP routes of `hoppin serve`. The API is not part of the compatibility
//! promise (`docs/compatibility.md`), so this only makes a removed or renamed
//! route deliberate: `fixtures/compat/web-routes.txt` lists `METHOD path`.
//! After a change that is meant, run
//! `HOPPIN_UPDATE_COMPAT=1 cargo test -p hoppin-server --test api_routes`.

use std::collections::BTreeSet;
use std::path::Path;

const SOURCES: [&str; 2] = [
    include_str!("../src/lib.rs"),
    include_str!("../src/allowed.rs"),
];

/// The text of a `.route(` call, up to its closing parenthesis.
fn call(text: &str) -> &str {
    let mut depth = 1;
    for (i, c) in text.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return &text[..i];
                }
            }
            _ => {}
        }
    }
    text
}

fn routes() -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for source in SOURCES {
        for part in source.split(".route(").skip(1) {
            let body = call(part);
            let Some(path) = body.split('"').nth(1) else {
                continue;
            };
            let words: Vec<&str> = body
                .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '('))
                .collect();
            for method in ["get", "post", "put", "delete", "patch"] {
                let opening = format!("{method}(");
                if words.iter().any(|w| w.starts_with(&opening)) {
                    found.insert(format!("{} {path}", method.to_uppercase()));
                }
            }
        }
    }
    found
}

#[test]
fn routes_are_still_there() {
    let record = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/compat/web-routes.txt");
    let now = routes();
    if std::env::var_os("HOPPIN_UPDATE_COMPAT").is_some() {
        let text: String = now.iter().map(|r| format!("{r}\n")).collect();
        std::fs::write(&record, text).unwrap();
    }
    let released = std::fs::read_to_string(&record).unwrap();
    let gone: Vec<&str> = released.lines().filter(|r| !now.contains(*r)).collect();
    assert!(gone.is_empty(), "routes removed or renamed: {gone:?}");
}
