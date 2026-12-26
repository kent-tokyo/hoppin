//! Reading the arguments of a call.

use super::*;

/// One call: the function, its arguments and the row.
pub(super) struct Call<'a> {
    pub(super) f: &'a Func,
    pub(super) args: &'a [Expr],
    pub(super) row: &'a [Value],
}

impl<'a> Call<'a> {
    pub(super) fn arg(&self, i: usize) -> Result<Value, String> {
        self.args[i].value(self.row).map(|v| v.into_owned())
    }

    /// Text of argument `i`; `None` for NULL.
    pub(super) fn text(&self, i: usize) -> Result<Option<String>, String> {
        Ok(match self.args[i].value(self.row)? {
            v if v.is_null() => None,
            // Already a String of its own: not copied again.
            Cow::Owned(Value::Text(t)) => Some(t),
            v => Some(v.to_string()),
        })
    }

    /// [`Call::text`] without a copy where the value is already text, as a
    /// pattern or a replacement written in the expression is.
    pub(super) fn text_ref(&self, i: usize) -> Result<Option<Cow<'a, str>>, String> {
        Ok(match self.args[i].value(self.row)? {
            v if v.is_null() => None,
            Cow::Borrowed(Value::Text(t)) => Some(Cow::Borrowed(t)),
            Cow::Owned(Value::Text(t)) => Some(Cow::Owned(t)),
            v => Some(Cow::Owned(v.to_string())),
        })
    }

    pub(super) fn js_source(&self) -> Result<String, String> {
        match self.arg(0)? {
            Value::Text(value) => Ok(value),
            _ => Err("JavaScript string method requires a text value".into()),
        }
    }

    pub(super) fn int(&self, i: usize) -> Result<Option<i64>, String> {
        let v = self.args[i].value(self.row)?;
        match num(&self.args[i], &v)? {
            None => Ok(None),
            Some(Num::Int(n)) => Ok(Some(n)),
            Some(n) => match n.dec() {
                Some(d) if d.fract().is_zero() => d
                    .trunc()
                    .normalize()
                    .to_string()
                    .parse()
                    .map(Some)
                    .map_err(|_| format!("{}(): `{v}` is too large for an integer", self.f.name)),
                _ => Err(format!(
                    "{}(): {} is `{v}`, not a whole number",
                    self.f.name,
                    self.args[i].describe()
                )),
            },
        }
    }

    /// The first argument as text, changed by `f`; NULL stays NULL.
    pub(super) fn s(&self, f: &dyn Fn(String) -> String) -> Result<Value, String> {
        Ok(match self.text(0)? {
            Some(t) => Value::Text(f(t)),
            None => Value::Null,
        })
    }

    pub(super) fn date(&self, i: usize) -> Result<Option<Timestamp>, String> {
        let v = self.args[i].value(self.row)?;
        to_ts(&v).map_err(|_| {
            format!(
                "{}(): {} is `{v}`, not a date",
                self.f.name,
                self.args[i].describe()
            )
        })
    }

    /// A number taken from the date in the first argument.
    pub(super) fn part(&self, f: &dyn Fn(Timestamp) -> i64) -> Result<Value, String> {
        Ok(self
            .date(0)?
            .map(|t| Value::Int(f(t)))
            .unwrap_or(Value::Null))
    }

    /// `t` as a date or a timestamp, following what `orig` was.
    pub(super) fn keep(&self, orig: &Value, t: Timestamp) -> Value {
        match orig {
            Value::Timestamp(_) => Value::Timestamp(t),
            Value::Text(s) if parse_date(s).is_none() => Value::Timestamp(t),
            _ => Value::Date(t.date),
        }
    }
}
