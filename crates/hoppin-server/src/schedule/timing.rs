//! When a schedule starts: its timetable and the next start times.

use super::*;

/// When a schedule runs. Times are `HH:MM` on this computer's clock.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "every", rename_all = "kebab-case")]
pub enum When {
    /// Every `minutes` minutes (5 to 1440), counted from the last start.
    Minutes { minutes: u32 },
    /// Every day.
    Day {
        #[serde(flatten)]
        at: At,
    },
    /// On `days` (1 Monday … 7 Sunday).
    Week {
        days: Vec<u8>,
        #[serde(flatten)]
        at: At,
    },
    /// On days of each month, or of the months listed.
    Month {
        #[serde(flatten)]
        on: MonthOn,
        /// 1 to 12; empty: every month.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        months: Vec<u8>,
        #[serde(flatten)]
        at: At,
    },
    /// When the cron expression `expr` says.
    Cron { expr: String },
}

/// The days of a month a schedule runs on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum MonthOn {
    /// The `week`th (1–5, or -1: the last) `weekday` (1 Monday … 7 Sunday).
    Weekday { week: i8, weekday: u8 },
    /// Each of `days` (1–31; a shorter month: its last day).
    Days { days: Vec<u8> },
    /// On `day` (1–31; a shorter month: its last day).
    Day { day: u8 },
}

impl MonthOn {
    pub(super) fn check(&self) -> Result<(), String> {
        let day_ok = |d: u8| {
            if (1..=31).contains(&d) {
                Ok(())
            } else {
                Err(format!("day {d} of the month: use 1 to 31"))
            }
        };
        match self {
            MonthOn::Day { day } => day_ok(*day),
            MonthOn::Days { days } if days.is_empty() => {
                Err("choose at least one day of the month".into())
            }
            MonthOn::Days { days } => days.iter().try_for_each(|&d| day_ok(d)),
            MonthOn::Weekday { week, weekday } => {
                if !matches!(week, -1 | 1..=5) {
                    Err(format!("week {week}: use 1 to 5, or -1 for the last"))
                } else if !(1..=7).contains(weekday) {
                    Err(format!("weekday {weekday}: use 1 (Monday) to 7 (Sunday)"))
                } else {
                    Ok(())
                }
            }
        }
    }

    /// The days it names in the month starting on `first`, in order.
    pub(super) fn in_month(&self, first: NaiveDate) -> Vec<NaiveDate> {
        let Some(last) = first
            .checked_add_months(Months::new(1))
            .and_then(|d| d.pred_opt())
            .map(|d| d.day())
        else {
            return Vec::new();
        };
        let mut days: Vec<u32> = match self {
            MonthOn::Day { day } => vec![u32::from(*day).min(last)],
            MonthOn::Days { days } => days.iter().map(|&d| u32::from(d).min(last)).collect(),
            MonthOn::Weekday { week, weekday } => {
                let matching: Vec<u32> = (1..=last)
                    .filter(|&d| {
                        first.with_day(d).is_some_and(|x| {
                            x.weekday().number_from_monday() == u32::from(*weekday)
                        })
                    })
                    .collect();
                let found = if *week < 0 {
                    matching.last()
                } else {
                    matching.get((*week as usize).saturating_sub(1))
                };
                found.copied().into_iter().collect()
            }
        };
        days.sort_unstable();
        days.dedup();
        days.into_iter().filter_map(|d| first.with_day(d)).collect()
    }
}

/// The starts within a day a schedule runs on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum At {
    /// At `from`, then every `minutes` minutes (5 to 1440) up to and
    /// including `to`. A `to` earlier than `from` is on the next day.
    Between {
        from: String,
        to: String,
        minutes: u32,
    },
    /// At each of `times`.
    Times { times: Vec<String> },
    /// At `time`.
    Time { time: String },
}

/// The most times of day one schedule may list.
pub(super) const MAX_TIMES: usize = 48;

impl At {
    pub(super) fn check(&self) -> Result<(), String> {
        match self {
            At::Time { time } => time_of(time).map(|_| ()),
            At::Times { times } => {
                if times.is_empty() || times.len() > MAX_TIMES {
                    return Err(format!("give 1 to {MAX_TIMES} times of day, like 09:00"));
                }
                times.iter().try_for_each(|t| time_of(t).map(|_| ()))
            }
            At::Between { from, to, minutes } => {
                check_minutes(*minutes)?;
                if time_of(from)? == time_of(to)? {
                    return Err(format!(
                        "the start and end times are both {from}: use different times, like 09:00 to 18:00 (all day: 00:00 to 23:59)"
                    ));
                }
                Ok(())
            }
        }
    }

    /// The first and last minute of the hours it repeats in, counted from
    /// midnight of the day it starts on (past 1440: the next day).
    pub(super) fn hours(&self) -> Option<(u32, u32)> {
        let At::Between { from, to, .. } = self else {
            return None;
        };
        let (from, to) = (minute_of(from)?, minute_of(to)?);
        Some((from, if to < from { to + DAY_MINUTES } else { to }))
    }

    /// The starts in order, as minutes from midnight of the day they belong
    /// to (past 1440: the next day). Empty when a value is invalid.
    pub(super) fn starts(&self) -> Vec<u32> {
        match self {
            At::Time { time } => minute_of(time).into_iter().collect(),
            At::Times { times } => {
                let mut all: Vec<u32> = times.iter().filter_map(|t| minute_of(t)).collect();
                all.sort_unstable();
                all.dedup();
                all
            }
            At::Between { minutes, .. } => match self.hours() {
                Some((from, to)) if *minutes > 0 => {
                    (from..=to).step_by(*minutes as usize).collect()
                }
                _ => Vec::new(),
            },
        }
    }
}

pub(super) const DAY_MINUTES: u32 = 24 * 60;

pub(super) fn minute_of(time: &str) -> Option<u32> {
    let t = time_of(time).ok()?;
    Some(t.hour() * 60 + t.minute())
}

pub(super) fn check_minutes(minutes: u32) -> Result<(), String> {
    if (5..=DAY_MINUTES).contains(&minutes) {
        Ok(())
    } else {
        Err(format!("every {minutes} minutes: use 5 to 1440"))
    }
}

/// `minute` minutes after midnight of `date`, or the first valid minute
/// after it (a clock change can skip a local time).
pub(super) fn local<Tz: TimeZone>(tz: &Tz, date: NaiveDate, minute: u32) -> Option<DateTime<Tz>> {
    let date = date.checked_add_days(Days::new(u64::from(minute / DAY_MINUTES)))?;
    let minute = minute % DAY_MINUTES;
    let mut dt = date.and_hms_opt(minute / 60, minute % 60, 0)?;
    for _ in 0..180 {
        if let Some(x) = tz.from_local_datetime(&dt).earliest() {
            return Some(x);
        }
        dt += chrono::Duration::minutes(1);
    }
    None
}

pub(super) fn time_of(s: &str) -> Result<NaiveTime, String> {
    NaiveTime::parse_from_str(s.trim(), "%H:%M")
        .map_err(|_| format!("invalid time `{s}`: use HH:MM, like 07:30"))
}

/// How far ahead a start is looked for, in days: a fifth Sunday in February
/// comes once in 28 years.
pub(super) const HORIZON_DAYS: u32 = 29 * 366;

impl When {
    /// Checks the values; the message says which one is wrong.
    pub fn check(&self) -> Result<(), String> {
        match self {
            When::Minutes { minutes } => check_minutes(*minutes),
            When::Day { at } => at.check(),
            When::Week { days, at } => {
                if days.is_empty() || days.iter().any(|d| !(1..=7).contains(d)) {
                    return Err("choose at least one day of the week".into());
                }
                at.check()
            }
            When::Month { on, months, at } => {
                on.check()?;
                if months.iter().any(|m| !(1..=12).contains(m)) {
                    return Err("months are 1 to 12".into());
                }
                at.check()?;
                if self.next_after(&Local::now()).is_none() {
                    return Err("this never runs: the chosen months have no such day".into());
                }
                Ok(())
            }
            When::Cron { expr } => Cron::parse(expr).map(|_| ()).map_err(|p| p.message),
        }
    }

    pub(super) fn at(&self) -> Option<&At> {
        match self {
            When::Minutes { .. } | When::Cron { .. } => None,
            When::Day { at } | When::Week { at, .. } | When::Month { at, .. } => Some(at),
        }
    }

    /// The days it runs on, in order, from the day before `today` (whose
    /// hours can go past midnight) on. Not for cron expressions.
    pub(super) fn dates<'a>(
        &'a self,
        today: NaiveDate,
    ) -> Box<dyn Iterator<Item = NaiveDate> + 'a> {
        let Some(yesterday) = today.pred_opt() else {
            return Box::new(std::iter::empty());
        };
        let days = (0..HORIZON_DAYS)
            .filter_map(move |d| yesterday.checked_add_days(Days::new(u64::from(d))));
        match self {
            When::Minutes { .. } | When::Cron { .. } => Box::new(std::iter::empty()),
            When::Day { .. } => Box::new(days),
            When::Week { days: chosen, .. } => {
                Box::new(days.filter(move |date| {
                    chosen.contains(&(date.weekday().number_from_monday() as u8))
                }))
            }
            When::Month { on, months, .. } => Box::new(
                (0..HORIZON_DAYS / 30)
                    .filter_map(move |m| yesterday.with_day(1)?.checked_add_months(Months::new(m)))
                    .filter(move |first| {
                        months.is_empty() || months.contains(&(first.month() as u8))
                    })
                    .flat_map(move |first| on.in_month(first))
                    .filter(move |date| *date >= yesterday),
            ),
        }
    }

    /// The first start after `after`.
    pub fn next_after<Tz: TimeZone>(&self, after: &DateTime<Tz>) -> Option<DateTime<Tz>> {
        let today = after.date_naive();
        match self {
            When::Minutes { minutes } => {
                Some(after.clone() + chrono::Duration::minutes(i64::from(*minutes)))
            }
            When::Cron { expr } => {
                let cron = Cron::parse(expr).ok()?;
                let dates = (0..HORIZON_DAYS)
                    .filter_map(|d| today.checked_add_days(Days::new(u64::from(d))))
                    .filter(|date| cron.matches(*date));
                if cron.every_hour {
                    first_start_each_time(dates, &cron.times, after)
                } else {
                    first_start(dates, &cron.times, after)
                }
            }
            _ => first_start(self.dates(today), &self.at()?.starts(), after),
        }
    }

    /// Whether a late start may still run at `now`: always, unless the
    /// schedule has hours and `now` is outside them.
    pub(super) fn open_at<Tz: TimeZone>(&self, now: &DateTime<Tz>) -> bool {
        let Some((from, to)) = self.at().and_then(At::hours) else {
            return true;
        };
        let tz = now.timezone();
        let today = now.date_naive();
        self.dates(today)
            .take_while(|date| *date <= today)
            .any(|date| {
                local(&tz, date, from).is_some_and(|x| x <= *now)
                    && local(&tz, date, to).is_some_and(|x| *now <= x)
            })
    }
}

/// Like [`first_start`], but a local time that a clock change repeats counts
/// both times.
fn first_start_each_time<Tz: TimeZone>(
    dates: impl Iterator<Item = NaiveDate>,
    times: &[u32],
    after: &DateTime<Tz>,
) -> Option<DateTime<Tz>> {
    if times.is_empty() {
        return None;
    }
    let tz = after.timezone();
    let floor = after.naive_local() - chrono::Duration::hours(3);
    for date in dates {
        let midnight = date.and_time(NaiveTime::MIN);
        let skip = (floor - midnight).num_minutes();
        let from = times.partition_point(|&m| i64::from(m) < skip);
        let mut best: Option<DateTime<Tz>> = None;
        for &m in &times[from..] {
            let Some(first) = local(&tz, date, m) else {
                continue;
            };
            // First times only get later with `m`.
            if best.as_ref().is_some_and(|b| first > *b) {
                break;
            }
            let again = midnight
                .checked_add_signed(chrono::Duration::minutes(i64::from(m)))
                .and_then(|t| tz.from_local_datetime(&t).latest());
            for x in [Some(first), again].into_iter().flatten() {
                if x > *after && best.as_ref().is_none_or(|b| x < *b) {
                    best = Some(x);
                }
            }
        }
        if best.is_some() {
            return best;
        }
    }
    None
}

/// The first of `times` (minutes of the day) on `dates` that is after
/// `after`.
pub(super) fn first_start<Tz: TimeZone>(
    dates: impl Iterator<Item = NaiveDate>,
    times: &[u32],
    after: &DateTime<Tz>,
) -> Option<DateTime<Tz>> {
    if times.is_empty() {
        return None;
    }
    let tz = after.timezone();
    // Local times well before `after` need no time zone lookup.
    let floor = after.naive_local() - chrono::Duration::hours(3);
    for date in dates {
        let midnight = date.and_time(NaiveTime::MIN);
        let skip = (floor - midnight).num_minutes();
        let from = times.partition_point(|&m| i64::from(m) < skip);
        let found = times[from..]
            .iter()
            .filter_map(|&m| local(&tz, date, m))
            .find(|x| x > after);
        if found.is_some() {
            return found;
        }
    }
    None
}

/// The next `count` starts of `when` after `now`, in milliseconds since 1970.
pub fn preview(when: &When, now: u64, count: usize) -> Result<Vec<u64>, Problem> {
    if let When::Cron { expr } = when {
        Cron::parse(expr)?;
    }
    when.check()
        .map_err(|m| Problem::new("sch_invalid", &[("message", &m)], m.clone()))?;
    let mut starts = Vec::new();
    let mut at = now;
    while starts.len() < count {
        let Some(next) = next_millis(when, at).filter(|&n| n > at) else {
            break;
        };
        starts.push(next);
        at = next;
    }
    Ok(starts)
}

pub(super) fn next_millis(when: &When, after_ms: u64) -> Option<u64> {
    let after = Local.timestamp_millis_opt(after_ms as i64).single()?;
    when.next_after(&after).map(|x| x.timestamp_millis() as u64)
}

pub(super) fn open_at_millis(when: &When, now_ms: u64) -> bool {
    Local
        .timestamp_millis_opt(now_ms as i64)
        .single()
        .is_none_or(|now| when.open_at(&now))
}
