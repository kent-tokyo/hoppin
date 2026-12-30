//! Functions a pipeline defines itself, called from every expression
//! (`calc`, `filter`, `sql`, ...):
//!
//! ```toml
//! function-files = ["../common/functions.toml"]
//!
//! [functions]
//! "税込(金額)" = "round(金額 * 1.1)"
//! ```
//!
//! A file of functions holds a `[functions]` section of the same form, for
//! several pipelines to share. A call is replaced by the function's
//! expression before the run, so a function calculates exactly as the
//! expression written out would, and everything that reads expressions
//! works on it unchanged.

use std::io::Read;
use std::path::Path;

use toml::{Table, Value};

use crate::expr::{self, Tok};
use crate::suggest::closest;

/// Names of the values computed once (see [`expr::Expr::Bind`]).
const BOUND: &str = "hop__p";
/// Longest expression a call may turn into.
const MAX_CHARS: usize = 100_000;
/// Largest file of functions.
const MAX_FILE: u64 = 1 << 20;
const MAX_NESTING: usize = 50;

#[derive(Debug, Clone, PartialEq)]
struct Function {
    name: String,
    params: Vec<String>,
    /// The expression, with calls of other functions written out.
    body: String,
}

/// The functions of a pipeline, checked.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Functions {
    all: Vec<Function>,
}

/// `[functions]`: `"name(parameter, ...)" = "expression"`.
pub(crate) fn parse_table(v: &Value) -> Result<Vec<(String, String)>, String> {
    let shape = "functions must be a [functions] section: \"税込(金額)\" = \"round(金額 * 1.1)\"";
    let list: Vec<(String, String)> = v
        .as_table()
        .ok_or(shape)?
        .iter()
        .map(|(k, v)| match v.as_str() {
            Some(s) => Ok((k.clone(), s.to_string())),
            None => Err(format!("function `{k}` must be text in quotes; {shape}")),
        })
        .collect::<Result<_, _>>()?;
    for (signature, _) in &list {
        parse_signature(signature)?;
    }
    Ok(list)
}

/// Reads a file of functions.
pub(crate) fn read_file(path: &Path) -> Result<Vec<(String, String)>, String> {
    let what = path.display();
    let mut text = String::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(MAX_FILE + 1).read_to_string(&mut text))
        .map_err(|e| format!("function file {what}: {e}"))?;
    if text.len() as u64 > MAX_FILE {
        return Err(format!("function file {what}: larger than 1 MiB"));
    }
    let root: Table = text
        .parse()
        .map_err(|e: toml::de::Error| format!("function file {what}: {}", e.message()))?;
    if let Some(k) = root.keys().find(|k| *k != "functions") {
        return Err(format!(
            "function file {what}: unknown setting `{k}`; the file holds only a [functions] section"
        ));
    }
    let v = root.get("functions").ok_or_else(|| {
        format!(
            "function file {what}: no [functions] section (\"税込(金額)\" = \"round(金額 * 1.1)\")"
        )
    })?;
    parse_table(v).map_err(|e| format!("function file {what}: {e}"))
}

/// `税込(金額, 率)` as a name and its parameters.
fn parse_signature(s: &str) -> Result<(String, Vec<String>), String> {
    let bad = |why: &str| {
        format!(
            "function `{s}`: {why}; write the name and its parameters, for example \"税込(金額)\""
        )
    };
    let toks = expr::tokenize(s).map_err(|e| bad(&e))?;
    let [Tok::Word(name), Tok::Sym("("), rest @ .., Tok::Sym(")")] = &toks[..] else {
        return Err(bad("this is not a name with parameters in brackets"));
    };
    if expr::reserved(name) || expr::has_operator(name) {
        return Err(bad(&format!("`{name}` cannot be the name of a function")));
    }
    if crate::funcs::known(name) || crate::sql_step::is_sql_function(name) {
        return Err(format!(
            "function `{s}`: there is a built-in function `{name}`; choose another name"
        ));
    }
    let mut params: Vec<String> = Vec::new();
    for (i, t) in rest.iter().enumerate() {
        match t {
            Tok::Word(p) if i % 2 == 0 && expr::reserved(p) => {
                return Err(bad(&format!("`{p}` cannot be the name of a parameter")));
            }
            Tok::Word(p) | Tok::Quoted(p) if i % 2 == 0 => {
                if params.contains(p) {
                    return Err(bad(&format!("two parameters are called `{p}`")));
                }
                params.push(p.clone());
            }
            Tok::Sym(",") if i % 2 == 1 && i + 1 < rest.len() => {}
            _ => return Err(bad("the parameters are names with commas between them")),
        }
    }
    Ok((name.clone(), params))
}

/// A call in an expression: the function's name, and where the whole call
/// and each argument are in the text.
struct Call {
    name: String,
    at: std::ops::Range<usize>,
    args: Vec<std::ops::Range<usize>>,
}

/// The outermost calls that `wanted` picks.
fn calls(text: &str, wanted: impl Fn(&str) -> bool) -> Result<Vec<Call>, String> {
    let toks = expr::tokenize_at(text)?;
    let mut out = Vec::new();
    let mut i = 0;
    while i < toks.len() {
        let (Tok::Word(name), at) = &toks[i] else {
            i += 1;
            continue;
        };
        if !matches!(toks.get(i + 1), Some((Tok::Sym("("), _)))
            || expr::reserved(name)
            || !wanted(name)
        {
            i += 1;
            continue;
        }
        let mut depth = 0usize;
        let mut args = Vec::new();
        let mut from = toks[i + 1].1.end;
        let mut end = None;
        for (j, (t, r)) in toks.iter().enumerate().skip(i + 1) {
            match t {
                Tok::Sym("(") => depth += 1,
                Tok::Sym(")") => {
                    depth -= 1;
                    if depth == 0 {
                        if j > i + 2 {
                            args.push(from..r.start);
                        }
                        end = Some((j, r.end));
                        break;
                    }
                }
                Tok::Sym(",") if depth == 1 => {
                    args.push(from..r.start);
                    from = r.end;
                }
                _ => {}
            }
        }
        let (j, end) = end.ok_or_else(|| format!("{name}(): the closing `)` is missing"))?;
        out.push(Call {
            name: name.clone(),
            at: at.start..end,
            args,
        });
        i = j + 1;
    }
    Ok(out)
}

/// `text` with the ranges replaced (in order, not overlapping).
fn splice(text: &str, parts: Vec<(std::ops::Range<usize>, String)>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for (r, new) in parts {
        out.push_str(&text[at..r.start]);
        out.push_str(&new);
        at = r.end;
    }
    out.push_str(&text[at..]);
    out
}

impl Functions {
    /// Checks the definitions; functions may call each other in any order.
    pub fn new(defs: &[(String, String)]) -> Result<Functions, String> {
        let mut raw: Vec<Function> = Vec::new();
        for (signature, body) in defs {
            let (name, params) = parse_signature(signature)?;
            if raw.iter().any(|f| f.name.eq_ignore_ascii_case(&name)) {
                return Err(format!(
                    "function `{name}` is defined twice; give one of them another name"
                ));
            }
            raw.push(Function {
                name,
                params,
                body: body.clone(),
            });
        }
        let mut done = Functions::default();
        for i in 0..raw.len() {
            done.add(&raw, i, &mut Vec::new())?;
        }
        Ok(done)
    }

    pub fn is_empty(&self) -> bool {
        self.all.is_empty()
    }

    /// Adds function `i` after those it calls.
    fn add(&mut self, raw: &[Function], i: usize, open: &mut Vec<usize>) -> Result<(), String> {
        let f = &raw[i];
        if self.find(&f.name).is_some() {
            return Ok(());
        }
        let at = |e: String| format!("function `{}`: {e}", f.name);
        if open.contains(&i) {
            return Err(at(
                "it calls itself, directly or through another function".into()
            ));
        }
        if open.len() >= MAX_NESTING {
            return Err(at("functions call each other too deeply".into()));
        }
        open.push(i);
        let index = |n: &str| raw.iter().position(|f| f.name.eq_ignore_ascii_case(n));
        // Every name in front of `(`, at any depth.
        let toks = expr::tokenize(&f.body).map_err(at)?;
        for w in toks.windows(2) {
            if let [Tok::Word(n), Tok::Sym("(")] = w
                && let Some(j) = index(n)
            {
                self.add(raw, j, open)?;
            }
        }
        open.pop();
        let body = self.expand(&f.body).map_err(at)?;
        let parsed = expr::parse(&body).map_err(at)?;
        if let Some(c) = parsed.columns().into_iter().find(|c| !f.params.contains(c)) {
            let hint = if expr::has_operator(&c) {
                "; to calculate, put spaces around the operator".to_string()
            } else {
                closest(&c, f.params.iter().map(String::as_str))
                    .map(|c| format!(" (did you mean `{c}`?)"))
                    .unwrap_or_default()
            };
            return Err(at(format!(
                "`{c}` is not one of its parameters{hint}. A function sees only what is passed to it"
            )));
        }
        self.all.push(Function { body, ..f.clone() });
        Ok(())
    }

    fn find(&self, name: &str) -> Option<&Function> {
        self.all.iter().find(|f| f.name.eq_ignore_ascii_case(name))
    }

    /// The name of a function as defined, if `name` is one.
    pub(crate) fn has(&self, name: &str) -> bool {
        self.find(name).is_some()
    }

    pub(crate) fn names(&self) -> impl Iterator<Item = &str> {
        self.all.iter().map(|f| f.name.as_str())
    }

    /// The expression with every call of these functions written out.
    pub fn expand(&self, text: &str) -> Result<String, String> {
        if self.is_empty() {
            return Ok(text.to_string());
        }
        self.expand_at(text, 0)
    }

    fn expand_at(&self, text: &str, depth: usize) -> Result<String, String> {
        if depth > MAX_NESTING {
            return Err("function calls are nested too deeply".into());
        }
        // Built-in functions are left to the expression parser, but their
        // arguments may hold calls.
        let mut parts = Vec::new();
        for c in calls(text, |_| true)? {
            let args: Vec<String> = c
                .args
                .iter()
                .map(|r| self.expand_at(text[r.clone()].trim(), depth + 1))
                .collect::<Result<_, _>>()?;
            let new = if self.has(&c.name) {
                self.call(&c.name, &args)?
            } else {
                if !crate::funcs::known(&c.name)
                    && let Some(near) = closest(&c.name, self.names())
                {
                    return Err(format!(
                        "unknown function `{}` (did you mean `{near}`?)",
                        c.name
                    ));
                }
                format!("{}({})", c.name, args.join(", "))
            };
            parts.push((c.at, new));
        }
        let out = splice(text, parts);
        if out.len() > MAX_CHARS {
            return Err("the functions called here make too long an expression".into());
        }
        Ok(out)
    }

    /// The expression a call stands for; `args` are expressions.
    pub(crate) fn call(&self, name: &str, args: &[String]) -> Result<String, String> {
        let f = self
            .find(name)
            .ok_or_else(|| format!("unknown function `{name}`"))?;
        if f.params.len() != args.len() {
            return Err(format!(
                "{}() takes {} value{} ({}), not {}",
                f.name,
                f.params.len(),
                if f.params.len() == 1 { "" } else { "s" },
                f.params.join(", "),
                args.len()
            ));
        }
        let toks = expr::tokenize_at(&f.body)?;
        let mut used: Vec<(usize, std::ops::Range<usize>)> = Vec::new();
        for (i, (t, r)) in toks.iter().enumerate() {
            let p = match t {
                Tok::Quoted(p) => p,
                Tok::Word(p)
                    if !expr::reserved(p)
                        && !matches!(toks.get(i + 1), Some((Tok::Sym("("), _))) =>
                {
                    p
                }
                _ => continue,
            };
            if let Some(k) = f.params.iter().position(|x| x == p) {
                used.push((k, r.clone()));
            }
        }
        // A value that changes from call to call, read twice, is computed
        // once: `x - x` of `random()` is 0.
        let once: Vec<usize> = (0..args.len())
            .filter(|&k| {
                used.iter().filter(|u| u.0 == k).count() > 1 && expr::is_volatile(&args[k])
            })
            .collect();
        // Names no inner binding uses.
        let first = args
            .iter()
            .chain([&f.body])
            .flat_map(|t| t.split(BOUND).skip(1))
            .filter_map(|t| t.split('`').next()?.parse::<usize>().ok())
            .max()
            .map_or(0, |n| n + 1);
        let name = |k: usize| format!("`{BOUND}{}`", first + k);
        let parts = used
            .into_iter()
            .map(|(k, r)| match once.contains(&k) {
                true => (r, name(k)),
                false => (r, format!("({})", args[k])),
            })
            .collect();
        let mut out = format!("({})", splice(&f.body, parts));
        if !once.is_empty() {
            let bound: Vec<String> = once
                .iter()
                .map(|&k| format!("{}, {}", name(k), args[k]))
                .collect();
            out = format!("{}({}, {out})", expr::BIND, bound.join(", "));
        }
        if out.len() > MAX_CHARS {
            return Err(format!("{}() makes too long an expression", f.name));
        }
        Ok(out)
    }
}

/// What reading a definition knows of its functions: those in files are
/// read only before a run, when the folder is known.
#[derive(Debug, Default)]
pub(crate) struct Known {
    functions: Functions,
    files: bool,
}

impl Known {
    pub(crate) fn new(defs: &[(String, String)], files: bool) -> Result<Known, String> {
        Ok(Known {
            functions: match Functions::new(defs) {
                Ok(f) => f,
                // It may call a function of a file.
                Err(_) if files => Functions::default(),
                Err(e) => return Err(e),
            },
            files,
        })
    }

    /// Checks an expression as far as its functions are known.
    pub(crate) fn check(&self, text: &str) -> Result<(), String> {
        if self.files {
            let toks = expr::tokenize(text)?;
            let later = toks.windows(2).any(|w| {
                matches!(w, [Tok::Word(n), Tok::Sym("(")]
                    if !expr::reserved(n) && !crate::funcs::known(n))
            });
            if later {
                return Ok(());
            }
        }
        expr::parse(&self.functions.expand(text)?).map(|_| ())
    }
}

#[cfg(test)]
#[path = "../tests/unit/user_functions_tests.rs"]
mod tests;
