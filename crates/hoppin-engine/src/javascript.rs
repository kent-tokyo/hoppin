//! The `javascript` step: a script run for each row, as Hop's Modified
//! JavaScript does. The engine (quickjs-oxide, cargo feature `javascript`) is
//! written in Rust without `unsafe`. Scripts have no file, network or process
//! access, and a memory and time limit.

use serde::{Deserialize, Serialize};

/// A column the script makes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JsOutput {
    /// The script's variable.
    pub variable: String,
    /// The column's name (default: the variable's).
    #[serde(default)]
    pub column: String,
    /// `string`, `integer`, `number`, `boolean`, `date` or `timestamp`.
    #[serde(rename = "type")]
    pub kind: String,
    /// Put the value in the input column named `variable` instead of adding one.
    #[serde(default)]
    pub replace: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JavaScriptConfig {
    pub script: String,
    /// Run once, before the first row (functions and counters).
    #[serde(default)]
    pub start: String,
    pub outputs: Vec<JsOutput>,
    /// Stop the run once the script has taken this many seconds over all
    /// rows together.
    #[serde(
        default,
        rename = "time-limit",
        skip_serializing_if = "Option::is_none"
    )]
    pub time_limit: Option<u64>,
    /// Give the script the columns as Hop does: as objects, so a column is
    /// true even when it is `0` or empty text, is never `===` a plain value,
    /// and a date column is never before or after anything. `hop import`
    /// sets it.
    #[serde(
        default,
        rename = "hop-columns",
        skip_serializing_if = "std::ops::Not::not"
    )]
    pub hop_columns: bool,
}

pub(crate) const TYPES: &[&str] = &[
    "string",
    "integer",
    "number",
    "boolean",
    "date",
    "timestamp",
];

#[cfg(feature = "javascript")]
pub use engine::JavaScript;

#[cfg(feature = "javascript")]
mod engine {
    use super::{JavaScriptConfig, JsOutput};
    use crate::missing_column;
    use crate::transform::{Outcome, Transform};
    use hoppin_core::data::{DataError, DataType, Field, Location, Row, Schema, Value};
    use quickjs_oxide::engine::api::core::{
        Context, FunctionBytecodeRef, HeapLimits, Host, JsString, ObjectRef, PropertyKey, Runtime,
        RuntimeConfig, RuntimeError, RuntimeOptions, Scope, Value as Js,
    };
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{Duration, Instant};

    const MEMORY_LIMIT: usize = 256 << 20;
    const ROW_TIME_LIMIT: Duration = Duration::from_secs(10);
    /// The name of the script in stack traces.
    const SCRIPT: &str = "eval_script";
    /// Integers past this lose digits as JavaScript numbers.
    const EXACT: i64 = 1 << 53;

    /// The helpers the step itself needs, and the Hop functions the importer
    /// lets through.
    const PRELUDE: &str = r#"
function __date(y, m, d, h, mi, s, ms) {
  var v = new Date(2000, 0, 1, h, mi, s, ms);
  v.setFullYear(y, m - 1, d);
  return v;
}
function __object(v) {
  if (v === null) return null;
  if (v instanceof Date) {
    Object.defineProperty(v, "valueOf", { value: function () { return NaN; } });
    return v;
  }
  return Object(v);
}
function __take(v) {
  if (v instanceof Number || v instanceof String || v instanceof Boolean) v = v.valueOf();
  if (v === undefined || v === null) return null;
  if (v instanceof Date) {
    if (isNaN(v.getTime())) return null;
    return [v.getFullYear(), v.getMonth() + 1, v.getDate(),
            v.getHours(), v.getMinutes(), v.getSeconds(), v.getMilliseconds()];
  }
  if (typeof v === "number" || typeof v === "boolean") return v;
  return String(v);
}
function replace(text) {
  if (arguments.length < 3 || arguments.length % 2 !== 1)
    throw new Error("replace() takes a text and pairs of search and replacement");
  if (text === null || arguments[1] === null) return null;
  var out = String(text);
  for (var i = 1; i < arguments.length; i += 2)
    out = out.replace(new RegExp(String(arguments[i]), "g"), String(arguments[i + 1]));
  return out;
}
function truncDate(date, level) {
  if (date === null || date === undefined) return date;
  if (level < 0 || level > 5 || level !== Math.floor(level))
    throw new Error("truncDate() takes a level from 0 to 5");
  var v = new Date(date.getTime());
  if (level >= 5) v.setMonth(0);
  if (level >= 4) v.setDate(1);
  if (level >= 3) v.setHours(0);
  if (level >= 2) v.setMinutes(0);
  if (level >= 1) v.setSeconds(0);
  v.setMilliseconds(0);
  return v;
}
"#;

    /// What the engine asks of the system: the time, and whether to stop.
    struct Clock {
        /// Milliseconds after `born` at which the running script is stopped.
        deadline: Arc<AtomicU64>,
        born: Instant,
    }

    impl Host for Clock {
        /// UTC minus local time, in minutes.
        fn local_tz_offset_minutes(&mut self, utc_ms: f64) -> i32 {
            use chrono::{Local, Offset, TimeZone};
            Local
                .timestamp_millis_opt(utc_ms as i64)
                .single()
                .map_or(0, |t| -t.offset().fix().local_minus_utc() / 60)
        }

        fn interrupt(&mut self) -> bool {
            self.born.elapsed().as_millis() as u64 > self.deadline.load(Ordering::Relaxed)
        }
    }

    /// An engine, and everything of it that the step holds.
    struct Engine {
        /// Read once and then run for each row.
        script: Option<FunctionBytecodeRef>,
        global: ObjectRef,
        /// The input columns, then the outputs, as the engine's names.
        inputs: Vec<PropertyKey>,
        outputs: Vec<PropertyKey>,
        date: Js,
        object: Js,
        take: Js,
        context: Context,
    }

    /// An engine that can go to another thread with its step.
    struct Movable(Engine);

    // SAFETY: the engine shares its state between its handles with `Rc`, which
    // is why it is not `Send`. Every handle is a field of this one `Engine`:
    // none is given out, and the engine keeps none in thread-local storage
    // after a call returns. So they only move together, and `&mut` on the step
    // keeps two threads from using them at once.
    #[allow(unsafe_code)]
    unsafe impl Send for Movable {}

    /// Runs the script of a `javascript` step.
    pub struct JavaScript {
        config: JavaScriptConfig,
        /// Input columns the script names: (position, name).
        inputs: Vec<(usize, String)>,
        /// Where each output goes: the replaced column, or none to add one.
        targets: Vec<Option<usize>>,
        /// Made at the first row.
        engine: Option<Movable>,
        /// Milliseconds after `born` at which the running script is stopped.
        deadline: Arc<AtomicU64>,
        born: Instant,
        /// Time the script has run so far.
        used: Duration,
    }

    fn error(message: impl Into<String>) -> DataError {
        DataError::new(Location::default(), message)
    }

    fn explain(context: &Context, e: RuntimeError) -> String {
        let thrown = match e {
            RuntimeError::Exception(thrown) => thrown,
            RuntimeError::OutOfMemory => return "out of memory".into(),
            e => return e.to_string(),
        };
        let Js::Object(object) = &thrown else {
            return match &thrown {
                Js::String(s) => s.to_utf8_lossy(),
                _ => "the script threw a value".into(),
            };
        };
        let text = |name: &str| -> Option<String> {
            let value = context.get_property(object, &key(name).ok()?).ok()?;
            match value {
                Js::String(s) => Some(s.to_utf8_lossy()),
                _ => None,
            }
        };
        if !context.is_error_object(object).unwrap_or(false) {
            return "the script threw a value".into();
        }
        let message = text("message").unwrap_or_else(|| "error".into());
        match text("stack").as_deref().and_then(script_line) {
            Some(line) => format!("{message} (line {line})"),
            None => message,
        }
    }

    /// The line of the script a stack trace starts from: the outermost
    /// frame, as the inner ones may be in the step's own helpers.
    fn script_line(stack: &str) -> Option<u32> {
        let frame = stack.lines().rfind(|l| l.contains(SCRIPT))?;
        let mut parts = frame.trim_end().trim_end_matches(')').rsplit(':');
        let (_column, line) = (parts.next()?, parts.next()?);
        line.parse().ok()
    }

    fn key(name: &str) -> Result<PropertyKey, RuntimeError> {
        Ok(PropertyKey::from_js_string(JsString::try_from_utf8(name)?))
    }

    /// Whether `name` stands as a word in `code`.
    fn names(code: &str, name: &str) -> bool {
        let word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
        code.match_indices(name).any(|(at, _)| {
            !code[..at].chars().next_back().is_some_and(word)
                && !code[at + name.len()..].chars().next().is_some_and(word)
        })
    }

    impl JavaScript {
        pub fn new(config: JavaScriptConfig) -> Self {
            Self {
                config,
                inputs: Vec::new(),
                targets: Vec::new(),
                engine: None,
                deadline: Arc::new(AtomicU64::new(u64::MAX)),
                born: Instant::now(),
                used: Duration::ZERO,
            }
        }

        fn open(&self) -> Result<Engine, DataError> {
            let clock = Clock {
                deadline: self.deadline.clone(),
                born: self.born,
            };
            let options = RuntimeOptions::from(HeapLimits {
                max_bytes: MEMORY_LIMIT,
            });
            let runtime = Runtime::try_with_host_config(clock, RuntimeConfig::from(options))
                .map_err(|e| error(e.to_string()))?;
            let context = runtime.context();
            self.arm();
            let make = || -> Result<Engine, RuntimeError> {
                let global = context.global_object()?;
                context.eval_with_filename(PRELUDE, "prelude")?;
                same_mathematics(&context, &global)?;
                let helper = |name| context.get_property(&global, &key(name)?);
                let (date, object, take) =
                    (helper("__date")?, helper("__object")?, helper("__take")?);
                context.eval_with_filename(&self.config.start, SCRIPT)?;
                Ok(Engine {
                    script: None,
                    inputs: self
                        .inputs
                        .iter()
                        .map(|(_, name)| key(name))
                        .collect::<Result<_, _>>()?,
                    outputs: self
                        .config
                        .outputs
                        .iter()
                        .map(|o| key(&o.variable))
                        .collect::<Result<_, _>>()?,
                    date,
                    object,
                    take,
                    global,
                    context: context.clone(),
                })
            };
            make().map_err(|e| error(format!("JavaScript start script: {}", explain(&context, e))))
        }

        fn total(&self) -> Option<Duration> {
            self.config.time_limit.map(Duration::from_secs)
        }

        fn arm(&self) {
            let left = self.total().map_or(ROW_TIME_LIMIT, |t| {
                ROW_TIME_LIMIT.min(t.saturating_sub(self.used))
            });
            let until = (self.born.elapsed() + left).as_millis() as u64;
            self.deadline.store(until, Ordering::Relaxed);
        }
    }

    /// The engine's own `Math.log`, `exp`, `pow` and the like differ from
    /// Hop's Java in the last digit for some values; the system's agree, as
    /// tested. Not so for `sin`, `cos` and `tan`, which stay the engine's:
    /// those of some systems differ (macOS: `Math.sin(4)`).
    fn same_mathematics(context: &Context, global: &ObjectRef) -> Result<(), RuntimeError> {
        let Js::Object(math) = context.get_property(global, &key("Math")?)? else {
            return Err(RuntimeError::Invariant("Math is an object"));
        };
        type Function = fn(f64) -> f64;
        let functions: [(&str, Function); 12] = [
            ("acos", f64::acos),
            ("asin", f64::asin),
            ("atan", f64::atan),
            ("cosh", f64::cosh),
            ("sinh", f64::sinh),
            ("tanh", f64::tanh),
            ("exp", f64::exp),
            ("expm1", f64::exp_m1),
            ("log", f64::ln),
            ("log1p", f64::ln_1p),
            ("log2", f64::log2),
            ("log10", f64::log10),
        ];
        for (name, f) in functions {
            context.define_function(&math, name, 1, move |_: &mut Scope<'_>, x: f64| Ok(f(x)))?;
        }
        context.define_function(&math, "atan2", 2, |_: &mut Scope<'_>, y: f64, x: f64| {
            Ok(y.atan2(x))
        })?;
        context.define_function(&math, "pow", 2, |_: &mut Scope<'_>, x: f64, y: f64| {
            // JavaScript's one exception to the usual rules.
            let undefined = y.is_nan() || (y.is_infinite() && x.abs() == 1.0);
            Ok(if undefined { f64::NAN } else { x.powf(y) })
        })?;
        Ok(())
    }

    impl Engine {
        fn call(&self, function: &Js, arguments: &[Js]) -> Result<Js, RuntimeError> {
            let Js::Object(function) = function else {
                return Err(RuntimeError::Invariant("a helper is a function"));
            };
            let function = self
                .context
                .as_callable(function)?
                .ok_or(RuntimeError::Invariant("a helper is a function"))?;
            self.context.call(&function, Js::Undefined, arguments)
        }

        fn explain(&self, e: RuntimeError) -> String {
            explain(&self.context, e)
        }

        fn set(&self, at: usize, name: &str, value: &Value, wrap: bool) -> Result<(), String> {
            let date = |parts: [i32; 7]| self.call(&self.date, &parts.map(Js::Int));
            let made = match value {
                Value::Null => Ok(Js::Null),
                Value::Bool(b) => Ok(Js::Bool(*b)),
                Value::Int(n) => {
                    if n.unsigned_abs() > EXACT as u64 {
                        return Err(format!("{name}: {n} is too large for a JavaScript number"));
                    }
                    Ok(Js::number(*n as f64))
                }
                Value::Float(f) => Ok(Js::number(*f)),
                Value::Decimal(d) => Ok(Js::number(
                    d.parse::<f64>()
                        .map_err(|_| format!("{name}: `{d}` is not a number"))?,
                )),
                Value::Text(s) => JsString::try_from_utf8(s)
                    .map(Js::String)
                    .map_err(Into::into),
                Value::Date(d) => date([d.year.into(), d.month.into(), d.day.into(), 0, 0, 0, 0]),
                Value::Timestamp(t) => date([
                    t.date.year.into(),
                    t.date.month.into(),
                    t.date.day.into(),
                    t.hour.into(),
                    t.minute.into(),
                    t.second.into(),
                    (t.nanos / 1_000_000) as i32,
                ]),
            };
            made.and_then(|v| {
                // As Hop hands columns to a script.
                if wrap {
                    self.call(&self.object, &[v])
                } else {
                    Ok(v)
                }
            })
            .and_then(|v| self.context.set_property(&self.global, &self.inputs[at], v))
            .map(|_| ())
            .map_err(|e| self.explain(e))
        }

        fn run(&mut self, source: &str) -> Result<(), String> {
            if self.script.is_none() {
                let compiled = self.context.compile_with_filename(source, SCRIPT);
                self.script = Some(compiled.map_err(|e| self.explain(e))?);
            }
            let script = self.script.as_ref().expect("compiled");
            self.context
                .execute(script)
                .map(|_| ())
                .map_err(|e| self.explain(e))
        }

        fn take(&self, at: usize, output: &JsOutput) -> Result<Value, String> {
            // A variable the script never set is empty.
            let held = self
                .context
                .get_property(&self.global, &self.outputs[at])
                .map_err(|e| self.explain(e))?;
            let held = match held {
                Js::Undefined | Js::Null => return Ok(Value::Null),
                v @ (Js::Bool(_) | Js::Int(_) | Js::Float(_) | Js::String(_)) => v,
                v => self.call(&self.take, &[v]).map_err(|e| self.explain(e))?,
            };
            let wrong = || {
                format!(
                    "{}: the script's value is not a {}",
                    output.variable, output.kind
                )
            };
            let kind = output.kind.as_str();
            let number = match &held {
                Js::Int(n) => Some(f64::from(*n)),
                Js::Float(n) => Some(*n),
                _ => None,
            };
            if let Some(n) = number {
                return Ok(match kind {
                    "string" => Value::Text(if n.fract() == 0.0 && n.abs() < EXACT as f64 {
                        format!("{}", n as i64)
                    } else {
                        n.to_string()
                    }),
                    "integer" if n.is_finite() && n.abs() <= EXACT as f64 => {
                        Value::Int(n.round() as i64)
                    }
                    "number" => Value::Float(n),
                    _ => return Err(wrong()),
                });
            }
            Ok(match (kind, held) {
                (_, Js::Null) => Value::Null,
                ("string", Js::String(s)) => Value::Text(s.to_utf8_lossy()),
                ("string", Js::Bool(b)) => Value::Text(if b { "Y" } else { "N" }.into()),
                ("integer", Js::String(s)) => {
                    Value::Int(s.to_utf8_lossy().trim().parse().map_err(|_| wrong())?)
                }
                ("number", Js::String(s)) => {
                    Value::Float(s.to_utf8_lossy().trim().parse().map_err(|_| wrong())?)
                }
                ("boolean", Js::Bool(b)) => Value::Bool(b),
                // `__take` gives a date's parts as an array.
                ("date" | "timestamp", Js::Object(parts)) => {
                    let mut part = [0i64; 7];
                    for (i, p) in part.iter_mut().enumerate() {
                        let held = key(&i.to_string())
                            .and_then(|k| self.context.get_property(&parts, &k))
                            .map_err(|e| self.explain(e))?;
                        *p = held.as_number().ok_or_else(wrong)? as i64;
                    }
                    let iso = format!(
                        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}",
                        part[0], part[1], part[2], part[3], part[4], part[5], part[6]
                    );
                    if kind == "date" {
                        Value::Date(hoppin_core::date::parse_date(&iso[..10]).ok_or_else(wrong)?)
                    } else {
                        Value::Timestamp(
                            hoppin_core::date::parse_timestamp(&iso).ok_or_else(wrong)?,
                        )
                    }
                }
                _ => return Err(wrong()),
            })
        }
    }

    fn data_type(kind: &str) -> DataType {
        match kind {
            "integer" => DataType::Integer,
            "number" => DataType::Float,
            "boolean" => DataType::Boolean,
            "date" => DataType::Date,
            "timestamp" => DataType::Timestamp,
            _ => DataType::String,
        }
    }

    impl Transform for JavaScript {
        fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
            let code = format!("{}\n{}", self.config.start, self.config.script);
            self.inputs = input
                .fields
                .iter()
                .enumerate()
                .filter(|(_, f)| names(&code, &f.name))
                .map(|(i, f)| (i, f.name.clone()))
                .collect();
            let mut fields = input.fields.clone();
            self.targets.clear();
            for output in &self.config.outputs {
                let column = if output.column.is_empty() {
                    &output.variable
                } else {
                    &output.column
                };
                let field = Field::new(column.clone(), data_type(&output.kind));
                if output.replace {
                    let at = input
                        .index_of(&output.variable)
                        .ok_or_else(|| missing_column(&output.variable, input))?;
                    fields[at] = field;
                    self.targets.push(Some(at));
                } else {
                    if fields.iter().any(|f| &f.name == column) {
                        return Err(error(format!("column `{column}` is already there")));
                    }
                    fields.push(field);
                    self.targets.push(None);
                }
            }
            Ok(Schema::new(fields))
        }

        fn apply(&mut self, mut row: Row) -> Result<Outcome, DataError> {
            if self.engine.is_none() {
                self.engine = Some(Movable(self.open()?));
            }
            self.arm();
            let config = &self.config;
            let engine = &mut self.engine.as_mut().expect("opened").0;
            let started = Instant::now();
            let inputs = &self.inputs;
            let mut each = || -> Result<Vec<Value>, String> {
                for (at, (column, name)) in inputs.iter().enumerate() {
                    engine.set(at, name, &row.values[*column], config.hop_columns)?;
                }
                engine.run(&config.script)?;
                let outputs = config.outputs.iter().enumerate();
                outputs.map(|(at, o)| engine.take(at, o)).collect()
            };
            let made = each();
            self.used += started.elapsed();
            if let Some(limit) = self.total()
                && self.used >= limit
            {
                return Err(DataError::new(
                    Location::default().with_row(row.row),
                    format!(
                        "JavaScript: the script has taken more than the `time-limit` of {} seconds",
                        limit.as_secs()
                    ),
                ));
            }
            let made = made.map_err(|e| {
                DataError::new(
                    Location::default().with_row(row.row),
                    format!("JavaScript: {e}"),
                )
            })?;
            for (target, value) in self.targets.iter().zip(made) {
                match target {
                    Some(at) => row.values[*at] = value,
                    None => row.values.push(value),
                }
            }
            Ok(Outcome::Keep(row))
        }
    }
}

#[cfg(all(test, feature = "javascript"))]
mod tests {
    use super::*;
    use crate::transform::Transform;
    use hoppin_core::data::{DataType, Field, Row, Schema, Value};

    #[test]
    fn the_time_limit_covers_all_rows() {
        let mut step = JavaScript::new(JavaScriptConfig {
            script: "var until = Date.now() + 400; while (Date.now() < until) {} var r = 1;".into(),
            start: String::new(),
            outputs: vec![],
            time_limit: Some(1),
            hop_columns: false,
        });
        let input = Schema::new(vec![Field::new("a".to_string(), DataType::Integer)]);
        step.output_schema(&input).unwrap();
        let failed = (1..=5).find_map(|row| {
            let values = vec![Value::Int(2)];
            step.apply(Row { row, values }).err()
        });
        assert!(failed.unwrap().to_string().contains("time-limit"));
    }

    fn run(script: &str, kind: &str) -> Result<Vec<Value>, String> {
        let mut step = JavaScript::new(JavaScriptConfig {
            script: script.into(),
            start: String::new(),
            outputs: vec![JsOutput {
                variable: "r".into(),
                column: String::new(),
                kind: kind.into(),
                replace: false,
            }],
            time_limit: None,
            hop_columns: false,
        });
        let input = Schema::new(vec![Field::new("a".to_string(), DataType::Integer)]);
        step.output_schema(&input).map_err(|e| e.to_string())?;
        match step.apply(Row {
            row: 1,
            values: vec![Value::Int(2)],
        }) {
            Ok(crate::transform::Outcome::Keep(row)) => Ok(row.values),
            Ok(_) => Err("no row".into()),
            Err(e) => Err(e.to_string()),
        }
    }

    #[test]
    fn a_script_makes_a_column() {
        assert_eq!(
            run("var r = a * 3;", "integer").unwrap(),
            [Value::Int(2), Value::Int(6)]
        );
    }

    #[test]
    fn an_error_says_its_line() {
        let says = run("var r = 1;\nvar s = 2;\nnoSuch();", "integer").unwrap_err();
        assert!(says.contains("(line 3)"), "{says}");
        let thrown = run("\nreplace('a');", "integer").unwrap_err();
        assert!(thrown.contains("(line 2)"), "{thrown}");
    }

    #[test]
    fn the_script_keeps_its_globals_from_row_to_row() {
        let mut step = JavaScript::new(JavaScriptConfig {
            script: "var seen; seen = (seen || 0) + 1; var r = seen * 10 + a;".into(),
            start: String::new(),
            outputs: vec![JsOutput {
                variable: "r".into(),
                column: String::new(),
                kind: "integer".into(),
                replace: false,
            }],
            time_limit: None,
            hop_columns: false,
        });
        let input = Schema::new(vec![Field::new("a".to_string(), DataType::Integer)]);
        step.output_schema(&input).unwrap();
        for row in 1..=3 {
            let values = vec![Value::Int(5)];
            match step.apply(Row { row, values }).unwrap() {
                crate::transform::Outcome::Keep(out) => {
                    assert_eq!(out.values[1], Value::Int(row as i64 * 10 + 5));
                }
                _ => panic!("no row"),
            }
        }
    }

    #[test]
    fn mathematics_agree_with_hop_to_the_last_digit() {
        for (script, says) in [
            ("var r = '' + Math.log(3);", "1.0986122886681098"),
            ("var r = '' + Math.sin(4);", "-0.7568024953079282"),
            ("var r = '' + Math.pow(1, Infinity);", "NaN"),
            ("var r = '' + Math.pow('2', 10);", "1024"),
        ] {
            let made = run(script, "string").unwrap();
            assert_eq!(made[1], Value::Text(says.into()), "{script}");
        }
    }

    #[test]
    fn a_script_that_cannot_be_read_says_its_line() {
        let says = run("var r = 1;\nvar = ;", "integer").unwrap_err();
        assert!(says.contains("(line 2)"), "{says}");
    }

    #[test]
    fn errors_and_limits_stop_the_run() {
        for (script, says) in [
            ("throw new Error('bad')", "bad"),
            (
                "var r = []; for (;;) r.push('x'.repeat(1 << 20));",
                "memory",
            ),
            ("var r = 'x';", "is not a"),
        ] {
            let e = run(script, "integer").unwrap_err();
            assert!(e.contains(says), "{script}: {e}");
        }
        assert!(run("for (;;) {}", "integer").is_err());
    }
}
