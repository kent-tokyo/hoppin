//! Cron expressions for schedules: `minute hour day-of-month month
//! day-of-week`, as in Unix cron.
//!
//! Each field takes `*`, numbers, lists (`1,15`), ranges (`9-18`) and steps
//! (`*/15`, `9-18/3`). Months and weekdays also take names (`JAN`, `MON`);
//! weekday 0 and 7 are Sunday. `L` in the day of the month is its last day,
//! `5L` the last Friday, `1#2` the second Monday. When both day fields are
//! restricted, a day matching either one counts, as in cron. `@hourly`,
//! `@daily`, `@weekly`, `@monthly` and `@yearly` are short forms.

use chrono::{Datelike, Months, NaiveDate};
use serde::Serialize;

/// What is wrong with an expression, for the web UI to say it in its
/// language (`code` and `params`) and for everyone else (`message`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Problem {
    pub code: &'static str,
    pub params: std::collections::BTreeMap<&'static str, String>,
    pub message: String,
}

impl Problem {
    pub(crate) fn new(
        code: &'static str,
        params: &[(&'static str, &str)],
        message: String,
    ) -> Self {
        Problem {
            code,
            params: params.iter().map(|&(k, v)| (k, v.to_string())).collect(),
            message,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Field {
    name: &'static str,
    min: u32,
    max: u32,
    /// Names for `min`, `min + 1`, …
    names: &'static [&'static str],
}

const MINUTE: Field = Field {
    name: "minute",
    min: 0,
    max: 59,
    names: &[],
};
const HOUR: Field = Field {
    name: "hour",
    min: 0,
    max: 23,
    names: &[],
};
const DAY: Field = Field {
    name: "day",
    min: 1,
    max: 31,
    names: &[],
};
const MONTH: Field = Field {
    name: "month",
    min: 1,
    max: 12,
    names: &[
        "JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC",
    ],
};
const WEEKDAY: Field = Field {
    name: "weekday",
    min: 0,
    max: 7,
    names: &["SUN", "MON", "TUE", "WED", "THU", "FRI", "SAT"],
};

impl Field {
    fn bad(&self, text: &str) -> Problem {
        let (min, max) = (self.min.to_string(), self.max.to_string());
        Problem::new(
            "cron_value",
            &[
                ("field", self.name),
                ("value", text),
                ("min", &min),
                ("max", &max),
            ],
            format!(
                "cron {} field: `{text}` is not valid; use {min} to {max}, like `*`, `5`, `1,15`, `1-5` or `*/10`",
                self.name
            ),
        )
    }

    fn value(&self, text: &str) -> Result<u32, Problem> {
        if let Some(i) = self.names.iter().position(|n| n.eq_ignore_ascii_case(text)) {
            return Ok(self.min + i as u32);
        }
        text.parse::<u32>()
            .ok()
            .filter(|v| (self.min..=self.max).contains(v) && !text.starts_with('+'))
            .ok_or_else(|| self.bad(text))
    }

    /// One item of a list, as a bit per value.
    fn item(&self, item: &str) -> Result<u64, Problem> {
        let (range, step) = match item.split_once('/') {
            Some((range, step)) => {
                let step = step
                    .parse::<u32>()
                    .ok()
                    .filter(|&s| s > 0)
                    .ok_or_else(|| self.bad(item))?;
                (range, Some(step))
            }
            None => (item, None),
        };
        let (from, to) = if range == "*" || (range == "?" && step.is_none()) {
            (self.min, self.max)
        } else if let Some((a, b)) = range.split_once('-') {
            let (from, mut to) = (self.value(a)?, self.value(b)?);
            // `FRI-SUN`: Sunday at the end of a range is day 7.
            if self.name == WEEKDAY.name && to == 0 && from > 0 {
                to = 7;
            }
            if to < from {
                return Err(self.bad(item));
            }
            (from, to)
        } else {
            let from = self.value(range)?;
            // `5/10`: from 5 to the end.
            (from, if step.is_some() { self.max } else { from })
        };
        Ok((from..=to)
            .step_by(step.unwrap_or(1) as usize)
            .fold(0, |bits, v| bits | 1 << v))
    }

    fn list(&self, text: &str) -> Result<u64, Problem> {
        text.split(',')
            .try_fold(0, |bits, item| Ok(bits | self.item(item)?))
    }
}

/// A parsed expression.
#[derive(Debug, Clone)]
pub struct Cron {
    /// Minutes of the day it starts at, in order.
    pub times: Vec<u32>,
    months: u64,
    days: u64,
    last_day: bool,
    weekdays: u64,
    /// Weekdays whose last one of the month counts.
    last_weekdays: u64,
    /// (weekday, which one of the month).
    nth: Vec<(u32, u32)>,
    /// A day field written as `*…`: then both must match, not either.
    any_day: bool,
    /// The hour field starts with `*`: in the hour that a clock change
    /// repeats, it runs both times, as cron does.
    pub every_hour: bool,
}

impl Cron {
    pub fn parse(expr: &str) -> Result<Cron, Problem> {
        let text = expr.trim();
        let text = match text.to_ascii_lowercase().as_str() {
            "@yearly" | "@annually" => "0 0 1 1 *",
            "@monthly" => "0 0 1 * *",
            "@weekly" => "0 0 * * 0",
            "@daily" | "@midnight" => "0 0 * * *",
            "@hourly" => "0 * * * *",
            _ => text,
        };
        let fields: Vec<&str> = text.split_whitespace().collect();
        let [minute, hour, day, month, weekday] = fields[..] else {
            let n = fields.len().to_string();
            return Err(Problem::new(
                "cron_fields",
                &[("n", &n)],
                format!(
                    "a cron expression has 5 fields (minute hour day month weekday), like `0 9 * * 1-5`; this one has {n}"
                ),
            ));
        };
        let minutes = MINUTE.list(minute)?;
        let hours = HOUR.list(hour)?;
        let times = (0..24u32)
            .filter(|h| hours & (1 << h) != 0)
            .flat_map(|h| {
                (0..60u32)
                    .filter(|m| minutes & (1 << m) != 0)
                    .map(move |m| h * 60 + m)
            })
            .collect();

        let (mut days, mut last_day) = (0, false);
        for item in day.split(',') {
            if item.eq_ignore_ascii_case("L") {
                last_day = true;
            } else {
                days |= DAY.item(item)?;
            }
        }

        let (mut weekdays, mut last_weekdays, mut nth) = (0, 0, Vec::new());
        for item in weekday.split(',') {
            if let Some((d, n)) = item.split_once('#') {
                let n = n
                    .parse::<u32>()
                    .ok()
                    .filter(|n| (1..=5).contains(n))
                    .ok_or_else(|| WEEKDAY.bad(item))?;
                nth.push((WEEKDAY.value(d)? % 7, n));
            } else if let Some(d) = item.strip_suffix(['L', 'l']) {
                last_weekdays |= 1 << (WEEKDAY.value(d)? % 7);
            } else {
                let bits = WEEKDAY.item(item)?;
                // 7 is Sunday too.
                weekdays |= (bits & 0x7f) | (bits >> 7 & 1);
            }
        }

        let cron = Cron {
            times,
            months: MONTH.list(month)?,
            days,
            last_day,
            weekdays,
            last_weekdays,
            nth,
            any_day: day.starts_with(['*', '?']) || weekday.starts_with(['*', '?']),
            every_hour: hour.starts_with(['*', '?']),
        };
        // 2000 to 2027 holds every combination of date and weekday.
        let mut date = NaiveDate::from_ymd_opt(2000, 1, 1);
        while let Some(d) = date.filter(|d| d.year() < 2028) {
            if cron.matches(d) {
                return Ok(cron);
            }
            date = d.succ_opt();
        }
        Err(Problem::new(
            "cron_never",
            &[],
            format!("`{expr}` never runs: no month has that day"),
        ))
    }

    /// Whether it runs on `date`.
    pub fn matches(&self, date: NaiveDate) -> bool {
        if self.months & (1 << date.month()) == 0 {
            return false;
        }
        let last = date
            .with_day(1)
            .and_then(|d| d.checked_add_months(Months::new(1)))
            .and_then(|d| d.pred_opt())
            .map_or(31, |d| d.day());
        let day = self.days & (1 << date.day()) != 0 || (self.last_day && date.day() == last);
        let w = date.weekday().num_days_from_sunday();
        let weekday = self.weekdays & (1 << w) != 0
            || (self.last_weekdays & (1 << w) != 0 && date.day() + 7 > last)
            || self.nth.contains(&(w, (date.day() - 1) / 7 + 1));
        if self.any_day {
            day && weekday
        } else {
            day || weekday
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The days of January 2027 (which starts on a Friday) it runs on.
    fn january(expr: &str) -> Vec<u32> {
        let cron = Cron::parse(expr).unwrap();
        (1..=31)
            .filter(|&d| cron.matches(NaiveDate::from_ymd_opt(2027, 1, d).unwrap()))
            .collect()
    }

    #[test]
    fn times_of_day() {
        let times = |e: &str| Cron::parse(e).unwrap().times;
        assert_eq!(times("30 9,17 * * *"), [570, 1050]);
        assert_eq!(times("*/20 9 * * *"), [540, 560, 580]);
        assert_eq!(times("5/25 0 * * *"), [5, 30, 55]);
        assert_eq!(times("0 9-18/3 * * *"), [540, 720, 900, 1080]);
        assert_eq!(times("@hourly").len(), 24);
        assert_eq!(times("* * * * *").len(), 1440);
    }

    #[test]
    fn days() {
        assert_eq!(january("0 0 1,15 * *"), [1, 15]);
        assert_eq!(january("0 0 L * *"), [31]);
        assert_eq!(january("0 0 * * MON"), [4, 11, 18, 25]);
        assert_eq!(january("0 0 * * fri-sun").len(), 15);
        assert_eq!(january("0 0 * * 0"), january("0 0 * * 7"));
        assert_eq!(january("0 0 * * 5L"), [29]);
        assert_eq!(january("0 0 * * MON#2"), [11]);
        // Both restricted: either one. One `*`: both.
        assert_eq!(january("0 0 13 * FRI"), [1, 8, 13, 15, 22, 29]);
        assert_eq!(january("0 0 */10 * FRI"), [1]);
        assert_eq!(january("0 0 ? * MON"), january("0 0 * * MON"));
        assert!(january("0 0 * FEB-DEC *").is_empty());
        assert!(Cron::parse("0 0 29 2 *").is_ok());
    }

    #[test]
    fn mistakes_name_the_field() {
        let code = |e: &str| Cron::parse(e).unwrap_err();
        assert_eq!(code("0 9 * *").code, "cron_fields");
        assert_eq!(code("0 9 * * * *").code, "cron_fields");
        for (expr, field) in [
            ("60 * * * *", "minute"),
            ("0 24 * * *", "hour"),
            ("0 0 0 * *", "day"),
            ("0 0 * 13 *", "month"),
            ("0 0 * * MOON", "weekday"),
            ("0 0 * * 1#6", "weekday"),
            ("*/0 * * * *", "minute"),
            ("0 18-9 * * *", "hour"),
            ("1,,2 * * * *", "minute"),
        ] {
            let p = code(expr);
            assert_eq!(
                (p.code, p.params["field"].as_str()),
                ("cron_value", field),
                "{expr}"
            );
        }
        assert_eq!(code("0 0 30 2 *").code, "cron_never");
    }
}
