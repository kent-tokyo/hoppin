//! Dates and times.

use super::*;

impl Func {
    pub(super) fn eval_calendar(&self, c: &Call) -> Result<Value, String> {
        let args = c.args;
        Ok(match self.f {
            F::Today | F::Now | F::ZonedTime | F::RunStarted => {
                use chrono::{Datelike, Timelike};
                let n = if self.f == F::ZonedTime {
                    let zone = match self.timezone {
                        Some(zone) => zone,
                        None => {
                            let Some(zone) = c.text(0)? else {
                                return Ok(Value::Null);
                            };
                            zone.parse::<crate::zones::Tz>()
                                .map_err(|_| format!("zoned_time(): unknown time zone {zone:?}"))?
                        }
                    };
                    let instant = if args.len() == 2 {
                        let Some(input) = c.text(1)? else {
                            return Ok(Value::Null);
                        };
                        chrono::DateTime::parse_from_rfc3339(&with_colon(&input))
                            .map_err(|e| format!("zoned_time(): expected RFC 3339 timestamp: {e}"))?
                            .to_utc()
                    } else {
                        chrono::Utc::now()
                    };
                    instant.with_timezone(&zone).naive_local()
                } else {
                    self.started
                        .unwrap_or_else(|| chrono::Local::now().naive_local())
                };
                let date = Date::new(n.year() as u16, n.month() as u8, n.day() as u8)
                    .ok_or("today(): the date is out of range")?;
                if self.f == F::Today {
                    Value::Date(date)
                } else {
                    Value::Timestamp(Timestamp {
                        date,
                        hour: n.hour() as u8,
                        minute: n.minute() as u8,
                        second: n.second() as u8,
                        nanos: n.nanosecond().min(999_999_999),
                    })
                }
            }
            F::MakeDate => {
                let (Some(y), Some(m), Some(d)) = (c.int(0)?, c.int(1)?, c.int(2)?) else {
                    return Ok(Value::Null);
                };
                let date = u16::try_from(y)
                    .ok()
                    .zip(u8::try_from(m).ok())
                    .zip(u8::try_from(d).ok())
                    .and_then(|((y, m), d)| Date::new(y, m, d))
                    .ok_or_else(|| format!("make_date(): {y}-{m}-{d} is not a date"))?;
                Value::Date(date)
            }
            F::Year => c.part(&|t| t.date.year as i64)?,
            F::Month => c.part(&|t| t.date.month as i64)?,
            F::Day => c.part(&|t| t.date.day as i64)?,
            F::Quarter => c.part(&|t| (t.date.month as i64 - 1) / 3 + 1)?,
            F::DayOfWeek => c.part(&|t| iso_weekday(t.date))?,
            F::DayOfYear => {
                c.part(&|t| days(t.date) - days(Date::new(t.date.year, 1, 1).unwrap()) + 1)?
            }
            F::WeekOfYear => c.part(&|t| iso_week(t.date))?,
            F::HopWeekOfYear => {
                let (Some(t), Some(first), Some(minimum)) = (c.date(0)?, c.int(1)?, c.int(2)?)
                else {
                    return Ok(Value::Null);
                };
                if !(1..=7).contains(&first) || !(1..=7).contains(&minimum) {
                    return Err(
                        "hop_week_of_year(): first day and minimum days must be 1 through 7".into(),
                    );
                }
                Value::Int(hop_week_of_year(t.date, first, minimum))
            }
            F::IsoWeekYear => c.part(&|t| {
                let year = i64::from(t.date.year);
                let thursday = i64::from(t.date.day) + 4 - iso_weekday(t.date);
                if t.date.month == 1 && thursday < 1 {
                    year - 1
                } else if t.date.month == 12 && thursday > 31 {
                    year + 1
                } else {
                    year
                }
            })?,
            F::DateToJdeJulian => match c.date(0)? {
                None => Value::Null,
                Some(t) if t.date.year < 1900 => {
                    return Err(format!(
                        "date_to_jde_julian(): date {} is before 1900",
                        t.date
                    ));
                }
                Some(t) => {
                    let first = Date::new(t.date.year, 1, 1).expect("valid year");
                    Value::Int(
                        (i64::from(t.date.year) - 1900) * 1000 + days(t.date) - days(first) + 1,
                    )
                }
            },
            F::JdeJulianToDate => match c.int(0)? {
                None => match c.arg(0)? {
                    Value::Null => Value::Null,
                    Value::Text(s) if s.trim().is_empty() => Value::Null,
                    _ => {
                        return Err(
                            "jde_julian_to_date(): input is outside the integer range".into()
                        );
                    }
                },
                Some(julian) => {
                    let year = 1900_i64.checked_add(julian / 1000);
                    let ordinal = julian % 1000;
                    let result = year
                        .and_then(|y| u16::try_from(y).ok())
                        .filter(|y| julian >= 1 && *y >= 1900)
                        .and_then(|y| {
                            let jan1 = Date::new(y, 1, 1)?;
                            let date = from_days(days(jan1) + ordinal - 1)?;
                            (ordinal >= 1 && date.year == y).then_some(date)
                        });
                    Value::Date(result.ok_or_else(|| {
                        format!("jde_julian_to_date(): invalid Julian date `{julian}`")
                    })?)
                }
            },
            F::Hour => c.part(&|t| t.hour as i64)?,
            F::Minute => c.part(&|t| t.minute as i64)?,
            F::Second => c.part(&|t| t.second as i64)?,
            F::AddDays | F::AddMonths => {
                let orig = c.arg(0)?;
                let (Some(t), Some(n)) = (c.date(0)?, c.int(1)?) else {
                    return Ok(Value::Null);
                };
                let d = if self.f == F::AddDays {
                    from_days(days(t.date) + n)
                } else {
                    add_months(t.date, n)
                }
                .ok_or_else(|| format!("{}(): the date is out of range", self.name))?;
                c.keep(&orig, Timestamp { date: d, ..t })
            }
            F::AddHours | F::AddMinutes | F::AddSeconds => {
                let (Some(t), Some(n)) = (c.date(0)?, c.int(1)?) else {
                    return Ok(Value::Null);
                };
                let unit = match self.f {
                    F::AddHours => 3600,
                    F::AddMinutes => 60,
                    _ => 1,
                };
                let secs = days(t.date) * 86400
                    + t.hour as i64 * 3600
                    + t.minute as i64 * 60
                    + t.second as i64
                    + n.saturating_mul(unit);
                let d = from_days(secs.div_euclid(86400))
                    .ok_or_else(|| format!("{}(): the date is out of range", self.name))?;
                let r = secs.rem_euclid(86400);
                Value::Timestamp(Timestamp {
                    date: d,
                    hour: (r / 3600) as u8,
                    minute: (r % 3600 / 60) as u8,
                    second: (r % 60) as u8,
                    nanos: t.nanos,
                })
            }
            F::HopDateDiff => {
                let (value_a, value_b) = (c.arg(0)?, c.arg(1)?);
                if value_a.is_null() || value_b.is_null() {
                    return Ok(Value::Null);
                }
                let parse = |v: &Value| {
                    to_ts(v).map_err(|_| format!("hop_date_diff(): `{v}` is not a date"))
                };
                let (Some(a), Some(b)) = (parse(&value_a)?, parse(&value_b)?) else {
                    return Ok(Value::Null);
                };
                let cutover = Date::new(1582, 10, 15).expect("valid cutover");
                if a.date < cutover || b.date < cutover {
                    return Err("hop_date_diff(): dates before 1582-10-15 are not supported".into());
                }
                let millis = |t: Timestamp| {
                    days(t.date) * 86_400_000
                        + i64::from(t.hour) * 3_600_000
                        + i64::from(t.minute) * 60_000
                        + i64::from(t.second) * 1_000
                        + i64::from(t.nanos / 1_000_000)
                };
                let divisor = match c.arg(2)? {
                    Value::Text(unit) => match unit.as_str() {
                        "d" => 86_400_000,
                        "h" => 3_600_000,
                        "mn" => 60_000,
                        "s" => 1_000,
                        "ms" => 1,
                        _ => return Err(format!("hop_date_diff(): unsupported unit `{unit}`")),
                    },
                    _ => return Err("hop_date_diff(): unit must be d, h, mn, s or ms".into()),
                };
                Value::Int((millis(a) - millis(b)) / divisor)
            }
            F::DaysBetween => {
                let (Some(a), Some(b)) = (c.date(0)?, c.date(1)?) else {
                    return Ok(Value::Null);
                };
                Value::Int(days(b.date) - days(a.date))
            }
            // Hop's DATE_WORKING_DIFF (A - B): the weekdays of the days from
            // the earlier moment, one day at a time, up to the later one.
            F::HopWorkingDiff => {
                let (Some(a), Some(b)) = (c.date(0)?, c.date(1)?) else {
                    return Ok(Value::Null);
                };
                let (from, to, sign) = if a < b { (a, b, -1) } else { (b, a, 1) };
                let clock = |t: Timestamp| (t.hour, t.minute, t.second, t.nanos);
                let last = days(to.date) - i64::from(clock(from) > clock(to));
                Value::Int(sign * workdays(days(from.date), last))
            }
            F::HopToString => {
                let v = c.arg(0)?;
                match &v {
                    Value::Null => Value::Null,
                    Value::Date(_) | Value::Timestamp(_) => {
                        let Some(t) =
                            to_ts(&v).map_err(|_| "hop_to_string(): not a date".to_string())?
                        else {
                            return Ok(Value::Null);
                        };
                        match self.pattern.as_deref() {
                            Some(p) if !p.is_empty() => Value::Text(format_with(p, t)),
                            // Hop's default: yyyy/MM/dd HH:mm:ss.SSS.
                            _ => Value::Text(format!(
                                "{:04}/{:02}/{:02} {:02}:{:02}:{:02}.{:03}",
                                t.date.year,
                                t.date.month,
                                t.date.day,
                                t.hour,
                                t.minute,
                                t.second,
                                t.nanos / 1_000_000
                            )),
                        }
                    }
                    // Without a mask: Hop writes booleans as Y / N and a
                    // Number with a decimal point (`7.0`).
                    Value::Bool(b) if c.text(1)?.is_none_or(|m| m.is_empty()) => {
                        Value::Text(if *b { "Y" } else { "N" }.into())
                    }
                    // `java`: as Java writes the value (CheckSum): `true`, `7.0`.
                    Value::Float(x)
                        if x.fract() == 0.0
                            && c.text(1)?.is_none_or(|m| m.is_empty() || m == "java") =>
                    {
                        Value::Text(format!("{x:.1}"))
                    }
                    v => {
                        let mask = c.text(1)?.filter(|m| m != "java").unwrap_or_default();
                        let text = crate::hop_number_format::parse(&mask)
                            .and_then(|p| crate::hop_number_format::format(v, &p, ".", ","));
                        Value::Text(text.unwrap_or_else(|| v.to_string()))
                    }
                }
            }
            F::WorkdaysBetween => {
                let (Some(a), Some(b)) = (c.date(0)?, c.date(1)?) else {
                    return Ok(Value::Null);
                };
                Value::Int(workdays(days(a.date), days(b.date)))
            }
            F::FirstDay | F::LastDay => {
                let orig = c.arg(0)?;
                let Some(t) = c.date(0)? else {
                    return Ok(Value::Null);
                };
                let d = t.date;
                let day = if self.f == F::FirstDay {
                    1
                } else {
                    month_days(d.year, d.month)
                };
                c.keep(
                    &orig,
                    Timestamp {
                        date: Date::new(d.year, d.month, day).unwrap_or(d),
                        ..t
                    },
                )
            }
            F::ToDate | F::ToTimestamp | F::ToTimestampHop | F::HopToDate | F::HopToDatetime => {
                let v = c.arg(0)?;
                if v.is_null() {
                    return Ok(Value::Null);
                }
                // Dates and timestamps need no pattern.
                let t = match (&self.pattern, &v) {
                    (Some(p), v) if !matches!(v, Value::Date(_) | Value::Timestamp(_)) => {
                        let s = v.to_string();
                        (if self.f == F::ToTimestampHop {
                            hop_jdbc_timestamp(&s)
                        } else {
                            None
                        })
                        .or_else(|| parse_with(p, s.trim()))
                        .ok_or_else(|| {
                            format!(
                                "{}(): {} is `{s}`, which does not match the pattern",
                                self.name,
                                args[0].describe()
                            )
                        })?
                    }
                    _ => match to_ts(&v) {
                        Ok(Some(t)) => t,
                        _ => {
                            return Err(format!(
                                "{}(): {} is `{v}`, not a date (give the pattern, for example to_date(列, 'yyyy/MM/dd'))",
                                self.name,
                                args[0].describe()
                            ));
                        }
                    },
                };
                if matches!(self.f, F::ToDate | F::HopToDate) {
                    Value::Date(t.date)
                } else {
                    Value::Timestamp(t)
                }
            }
            F::FormatDate => match c.date(0)? {
                Some(t) => Value::Text(format_with(self.pattern.as_deref().unwrap_or(&[]), t)),
                None => Value::Null,
            },
            _ => unreachable!("not one of these functions"),
        })
    }
}

/// `+09` and `+0900` as RFC 3339 writes them (`+09:00`); PostgreSQL and
/// other databases print the short forms.
fn with_colon(text: &str) -> std::borrow::Cow<'_, str> {
    let t = text.trim();
    // The offset follows the time, so a date alone has none.
    let Some(i) = t.rfind(['+', '-']).filter(|&i| i > 10) else {
        return t.into();
    };
    let (time, offset) = t.split_at(i);
    let digits = &offset[1..];
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return t.into();
    }
    match digits.len() {
        2 => format!("{time}{offset}:00").into(),
        4 => format!("{time}{}:{}", &offset[..3], &offset[3..]).into(),
        _ => t.into(),
    }
}
