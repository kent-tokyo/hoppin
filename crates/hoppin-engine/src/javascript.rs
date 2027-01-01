//! The `javascript` step: a script run for each row, as Hop's Modified
//! JavaScript does. The engine (QuickJS, cargo feature `javascript`) has no
//! file, network or process access, and a memory and time limit.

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
    use rquickjs::context::EvalOptions;
    use rquickjs::function::Opt;
    use rquickjs::{Array, Coerced, Context, Ctx, Function, Object, Runtime};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{Duration, Instant};

    const MEMORY_LIMIT: usize = 256 << 20;
    const ROW_TIME_LIMIT: Duration = Duration::from_secs(10);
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
    return ["d", v.getFullYear(), v.getMonth() + 1, v.getDate(),
            v.getHours(), v.getMinutes(), v.getSeconds(), v.getMilliseconds()];
  }
  if (typeof v === "number") return ["n", v];
  if (typeof v === "boolean") return ["b", v];
  return ["s", String(v)];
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

    /// The script of a step, compiled once and then run for each row: reading
    /// the text again for every row took most of the step's time.
    // The only way to run a script a second time without reading it again is
    // through QuickJS's own calls, which Rust cannot check.
    #[allow(unsafe_code)]
    mod compiled {
        use rquickjs::{Ctx, Error, qjs};

        pub(super) struct Script {
            bytecode: qjs::JSValue,
            ctx: *mut qjs::JSContext,
        }

        // SAFETY: a script is only used with the context that compiled it,
        // which the step owns and moves together with it.
        unsafe impl Send for Script {}

        impl Script {
            /// Compiles `source` as a script in the global scope, not strict.
            pub(super) fn compile(ctx: &Ctx<'_>, source: &str) -> Result<Self, Error> {
                let raw = ctx.as_raw().as_ptr();
                let length = source.len();
                // QuickJS wants a zero after the text.
                let mut text = Vec::with_capacity(length + 1);
                text.extend_from_slice(source.as_bytes());
                text.push(0);
                let flags = qjs::JS_EVAL_TYPE_GLOBAL | qjs::JS_EVAL_FLAG_COMPILE_ONLY;
                // SAFETY: the context is locked while `ctx` exists, and the
                // text and the file name are zero-terminated.
                let bytecode = unsafe {
                    qjs::JS_UpdateStackTop(qjs::JS_GetRuntime(raw));
                    qjs::JS_Eval(
                        raw,
                        text.as_ptr().cast(),
                        length as _,
                        c"eval_script".as_ptr(),
                        flags as _,
                    )
                };
                // SAFETY: looking at the tag of a value.
                if unsafe { qjs::JS_IsException(bytecode) } {
                    return Err(Error::Exception);
                }
                Ok(Self { bytecode, ctx: raw })
            }

            pub(super) fn run(&self, ctx: &Ctx<'_>) -> Result<(), Error> {
                let raw = ctx.as_raw().as_ptr();
                assert_eq!(raw, self.ctx, "a script runs where it was compiled");
                // SAFETY: the context is locked while `ctx` exists. Running
                // a function takes one reference to it, so take another
                // first; the result is released at once.
                unsafe {
                    qjs::JS_UpdateStackTop(qjs::JS_GetRuntime(raw));
                    let function = qjs::JS_DupValue(raw, self.bytecode);
                    let result = qjs::JS_EvalFunction(raw, function);
                    if qjs::JS_IsException(result) {
                        return Err(Error::Exception);
                    }
                    qjs::JS_FreeValue(raw, result);
                }
                Ok(())
            }
        }

        impl Drop for Script {
            fn drop(&mut self) {
                // SAFETY: the step drops its script before its context.
                unsafe { qjs::JS_FreeValue(self.ctx, self.bytecode) }
            }
        }
    }

    /// Runs the script of a `javascript` step.
    pub struct JavaScript {
        config: JavaScriptConfig,
        /// Input columns the script names: (position, name).
        inputs: Vec<(usize, String)>,
        /// Where each output goes: the replaced column, or none to add one.
        targets: Vec<Option<usize>>,
        /// Compiled at the first row. Declared before `context`, so that it
        /// is dropped first.
        script: Option<compiled::Script>,
        context: Option<Context>,
        /// Milliseconds after `born` at which the running script is stopped.
        deadline: Arc<AtomicU64>,
        born: Instant,
        /// Time the script has run so far.
        used: Duration,
    }

    fn error(message: impl Into<String>) -> DataError {
        DataError::new(Location::default(), message)
    }

    fn explain(ctx: &Ctx<'_>, e: rquickjs::Error) -> String {
        if matches!(e, rquickjs::Error::Exception) {
            let thrown = ctx.catch();
            if let Some(x) = thrown.as_exception() {
                let message = x.message().unwrap_or_else(|| "error".into());
                return match x.stack().as_deref().and_then(script_line) {
                    Some(line) => format!("{message} (line {line})"),
                    None => message,
                };
            }
            if let Some(s) = thrown.as_string().and_then(|s| s.to_string().ok()) {
                return s;
            }
            return "the script threw a value".into();
        }
        e.to_string()
    }

    /// The line of the script a stack trace starts from: the outermost
    /// frame, as the inner ones may be in the step's own helpers.
    fn script_line(stack: &str) -> Option<u32> {
        let frame = stack.lines().rfind(|l| l.contains("eval_script"))?;
        let mut parts = frame.trim_end().trim_end_matches(')').rsplit(':');
        let (_column, line) = (parts.next()?, parts.next()?);
        line.parse().ok()
    }

    fn run(ctx: &Ctx<'_>, code: &str) -> Result<(), String> {
        let mut options = EvalOptions::default();
        options.strict = false;
        ctx.eval_with_options::<(), _>(code, options)
            .map_err(|e| explain(ctx, e))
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
                script: None,
                context: None,
                deadline: Arc::new(AtomicU64::new(u64::MAX)),
                born: Instant::now(),
                used: Duration::ZERO,
            }
        }

        fn open(&self) -> Result<Context, DataError> {
            let runtime = Runtime::new().map_err(|e| error(e.to_string()))?;
            runtime.set_memory_limit(MEMORY_LIMIT);
            let (deadline, born) = (self.deadline.clone(), self.born);
            runtime.set_interrupt_handler(Some(Box::new(move || {
                born.elapsed().as_millis() as u64 > deadline.load(Ordering::Relaxed)
            })));
            let context = Context::full(&runtime).map_err(|e| error(e.to_string()))?;
            self.arm();
            context
                .with(|ctx| {
                    same_trigonometry(&ctx)?;
                    run(&ctx, PRELUDE)?;
                    run(&ctx, &self.config.start)
                })
                .map_err(|e| error(format!("JavaScript start script: {e}")))?;
            Ok(context)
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

    /// QuickJS takes `Math.sin`, `cos` and `tan` from the system's maths
    /// library, whose last digit differs between systems (macOS:
    /// `Math.sin(4)`). libm's are the same everywhere and, as tested, what
    /// Hop's Java gives. Not so for its `exp` and `log`.
    fn same_trigonometry(ctx: &Ctx<'_>) -> Result<(), String> {
        let install = || -> rquickjs::Result<()> {
            let math: Object = ctx.globals().get("Math")?;
            let give = |name: &str, f: fn(f64) -> f64| -> rquickjs::Result<()> {
                let call = move |x: Opt<Coerced<f64>>| f(x.0.map_or(f64::NAN, |x| x.0));
                math.set(name, Function::new(ctx.clone(), call)?.with_name(name)?)
            };
            give("sin", libm::sin)?;
            give("cos", libm::cos)?;
            give("tan", libm::tan)
        };
        install().map_err(|e| explain(ctx, e))
    }

    fn set<'js>(ctx: &Ctx<'js>, name: &str, value: &Value) -> Result<(), String> {
        let globals = ctx.globals();
        let date = |y: i32, m: u8, d: u8, h: u8, mi: u8, s: u8, ms: u32| {
            let make: Function = globals.get("__date")?;
            let v: rquickjs::Value = make.call((y, m, d, h, mi, s, ms))?;
            globals.set(name, v)
        };
        match value {
            Value::Null => globals.set(name, rquickjs::Value::new_null(ctx.clone())),
            Value::Bool(b) => globals.set(name, *b),
            Value::Int(n) => {
                if n.unsigned_abs() > EXACT as u64 {
                    return Err(format!("{name}: {n} is too large for a JavaScript number"));
                }
                globals.set(name, *n as f64)
            }
            Value::Float(f) => globals.set(name, *f),
            Value::Decimal(d) => globals.set(
                name,
                d.parse::<f64>()
                    .map_err(|_| format!("{name}: `{d}` is not a number"))?,
            ),
            Value::Text(s) => globals.set(name, s.as_str()),
            Value::Date(d) => date(d.year.into(), d.month, d.day, 0, 0, 0, 0),
            Value::Timestamp(t) => date(
                t.date.year.into(),
                t.date.month,
                t.date.day,
                t.hour,
                t.minute,
                t.second,
                t.nanos / 1_000_000,
            ),
        }
        .map_err(|e| explain(ctx, e))
    }

    /// Wrap the column just set, as Hop hands columns to a script.
    fn as_object(ctx: &Ctx<'_>, name: &str) -> Result<(), String> {
        let wrap = || -> rquickjs::Result<()> {
            let globals = ctx.globals();
            let object: Function = globals.get("__object")?;
            let value: rquickjs::Value = globals.get(name)?;
            globals.set(name, object.call::<_, rquickjs::Value>((value,))?)
        };
        wrap().map_err(|e| explain(ctx, e))
    }

    fn take<'js>(ctx: &Ctx<'js>, output: &JsOutput) -> Result<Value, String> {
        let take: Function = ctx.globals().get("__take").map_err(|e| explain(ctx, e))?;
        // A variable the script never set is empty.
        let held: rquickjs::Value = ctx
            .globals()
            .get(output.variable.as_str())
            .map_err(|e| explain(ctx, e))?;
        let tagged: Option<Array> = take.call((held,)).map_err(|e| explain(ctx, e))?;
        let Some(tagged) = tagged else {
            return Ok(Value::Null);
        };
        let at = |i| -> Result<rquickjs::Value<'js>, String> {
            tagged.get(i).map_err(|e| explain(ctx, e))
        };
        let tag = at(0)?
            .as_string()
            .and_then(|s| s.to_string().ok())
            .unwrap_or_default();
        let wrong = || {
            format!(
                "{}: the script's value is not a {}",
                output.variable, output.kind
            )
        };
        let v = at(1)?;
        let number = v.as_number();
        let text = v.as_string().and_then(|s| s.to_string().ok());
        Ok(match (output.kind.as_str(), tag.as_str()) {
            ("string", "s") => Value::Text(text.ok_or_else(wrong)?),
            ("string", "n") => {
                let n = number.ok_or_else(wrong)?;
                Value::Text(if n.fract() == 0.0 && n.abs() < EXACT as f64 {
                    format!("{}", n as i64)
                } else {
                    n.to_string()
                })
            }
            ("string", "b") => {
                Value::Text(if v.as_bool() == Some(true) { "Y" } else { "N" }.into())
            }
            ("integer", "n") => {
                let n = number.ok_or_else(wrong)?;
                if !n.is_finite() || n.abs() > EXACT as f64 {
                    return Err(wrong());
                }
                Value::Int(n.round() as i64)
            }
            ("number", "n") => Value::Float(number.ok_or_else(wrong)?),
            ("integer" | "number", "s") => {
                let s = text.ok_or_else(wrong)?;
                if output.kind == "integer" {
                    Value::Int(s.trim().parse().map_err(|_| wrong())?)
                } else {
                    Value::Float(s.trim().parse().map_err(|_| wrong())?)
                }
            }
            ("boolean", "b") => Value::Bool(v.as_bool().ok_or_else(wrong)?),
            ("date" | "timestamp", "d") => {
                let mut part = [0i64; 7];
                for (i, p) in part.iter_mut().enumerate() {
                    *p = at(i + 1)?.as_number().ok_or_else(wrong)? as i64;
                }
                let iso = format!(
                    "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}",
                    part[0], part[1], part[2], part[3], part[4], part[5], part[6]
                );
                if output.kind == "date" {
                    Value::Date(hoppin_core::date::parse_date(&iso[..10]).ok_or_else(wrong)?)
                } else {
                    Value::Timestamp(hoppin_core::date::parse_timestamp(&iso).ok_or_else(wrong)?)
                }
            }
            _ => return Err(wrong()),
        })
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
            if self.context.is_none() {
                self.context = Some(self.open()?);
            }
            self.arm();
            let context = self.context.as_ref().expect("opened");
            let script = &mut self.script;
            let started = Instant::now();
            let made = context.with(|ctx| -> Result<Vec<Value>, String> {
                for (i, name) in &self.inputs {
                    set(&ctx, name, &row.values[*i])?;
                    if self.config.hop_columns {
                        as_object(&ctx, name)?;
                    }
                }
                if script.is_none() {
                    let compiled = compiled::Script::compile(&ctx, &self.config.script);
                    *script = Some(compiled.map_err(|e| explain(&ctx, e))?);
                }
                let compiled = script.as_ref().expect("compiled");
                compiled.run(&ctx).map_err(|e| explain(&ctx, e))?;
                self.config.outputs.iter().map(|o| take(&ctx, o)).collect()
            });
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
