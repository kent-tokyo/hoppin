//! Load periods for "replace by period" imports.
//!
//! Monthly files such as `売上明細表_202611.xlsx` are loaded by replacing
//! exactly one period in the target table: a single month (`202611`) or a
//! whole year (`2026`).

use std::fmt;

/// The period an import replaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Period {
    /// One calendar month.
    Month { year: u16, month: u8 },
    /// One calendar year (all twelve months).
    Year(u16),
}

/// Error returned when a period string cannot be parsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsePeriodError(String);

impl fmt::Display for ParsePeriodError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "invalid period {:?}: expected YYYYMM, YYYY-MM or YYYY",
            self.0
        )
    }
}

impl std::error::Error for ParsePeriodError {}

impl Period {
    /// Build a month period, validating the month.
    pub fn month(year: u16, month: u8) -> Option<Period> {
        (valid_year(year) && (1..=12).contains(&month)).then_some(Period::Month { year, month })
    }

    /// Build a year period.
    pub fn year(year: u16) -> Option<Period> {
        valid_year(year).then_some(Period::Year(year))
    }

    /// Parse `YYYYMM`, `YYYY-MM`, `YYYY/MM` or `YYYY`.
    pub fn parse(s: &str) -> Result<Period, ParsePeriodError> {
        let err = || ParsePeriodError(s.to_string());
        let t = s.trim();
        let digits: String = t.chars().filter(|c| !matches!(c, '-' | '/')).collect();
        if !digits.bytes().all(|b| b.is_ascii_digit()) {
            return Err(err());
        }
        let sep_ok = match t.len() {
            4 | 6 => digits.len() == t.len(),
            7 => matches!(t.as_bytes()[4], b'-' | b'/'),
            _ => false,
        };
        if !sep_ok {
            return Err(err());
        }
        let year: u16 = digits[..4].parse().map_err(|_| err())?;
        match digits.len() {
            4 => Period::year(year).ok_or_else(err),
            6 => {
                let month: u8 = digits[4..].parse().map_err(|_| err())?;
                Period::month(year, month).ok_or_else(err)
            }
            _ => Err(err()),
        }
    }

    /// Find the month in a file name such as `売上明細表_202611.xlsx`.
    ///
    /// Looks for a run of exactly six ASCII digits forming a valid `YYYYMM`
    /// (longer digit runs such as `20261130` are ignored). If several match,
    /// the last one wins, since prefixes are often fixed codes.
    pub fn from_file_name(name: &str) -> Option<Period> {
        months_in_name(name).last().copied()
    }

    /// First month of the period as `(year, month)`.
    pub fn first_month(self) -> (u16, u8) {
        match self {
            Period::Month { year, month } => (year, month),
            Period::Year(year) => (year, 1),
        }
    }

    /// Last month of the period as `(year, month)`.
    pub fn last_month(self) -> (u16, u8) {
        match self {
            Period::Month { year, month } => (year, month),
            Period::Year(year) => (year, 12),
        }
    }

    /// First day after the period as `(year, month)` of that day's month.
    pub fn end_exclusive_month(self) -> (u16, u8) {
        let (y, m) = self.last_month();
        if m == 12 { (y + 1, 1) } else { (y, m + 1) }
    }

    /// Whether `other` lies entirely inside this period.
    pub fn contains(self, other: Period) -> bool {
        self.first_month() <= other.first_month() && other.last_month() <= self.last_month()
    }

    /// Canonical key: `YYYYMM` for a month, `YYYY` for a year.
    pub fn key(self) -> String {
        self.to_string()
    }
}

impl fmt::Display for Period {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Period::Month { year, month } => write!(f, "{year:04}{month:02}"),
            Period::Year(year) => write!(f, "{year:04}"),
        }
    }
}

impl std::str::FromStr for Period {
    type Err = ParsePeriodError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Period::parse(s)
    }
}

fn valid_year(year: u16) -> bool {
    (1900..=9999).contains(&year)
}

/// A file picked for a period import, with the month read from its name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeriodFile {
    pub path: String,
    pub month: Period,
}

/// Every valid `YYYYMM` in a file name, in order of appearance: runs of
/// exactly six ASCII digits in the last path component, without extension.
pub fn months_in_name(name: &str) -> Vec<Period> {
    let stem = name_stem(name);
    let bytes = stem.as_bytes();
    let mut found = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            if i - start == 6
                && let Ok(p @ Period::Month { .. }) = Period::parse(&stem[start..i])
            {
                found.push(p);
            }
        } else {
            i += 1;
        }
    }
    found
}

fn base_name(name: &str) -> &str {
    name.rsplit(['/', '\\']).next().unwrap_or(name)
}

fn name_stem(name: &str) -> &str {
    let base = base_name(name);
    base.rsplit_once('.').map_or(base, |(s, _)| s)
}

/// How to read the month from a file name that may contain several
/// `YYYYMM` runs, such as `売上_202610_修正202611.csv`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum NameRule {
    /// Several different months in one name is an error (the safe default).
    #[default]
    Strict,
    /// Use the first month in the name.
    First,
    /// Use the last month in the name.
    Last,
    /// Match the whole file name (with extension) against a pattern where
    /// `{YYYYMM}` is the month and `*` is any text, for example
    /// `売上_{YYYYMM}_*.csv`. Names that don't match have no month.
    Pattern(String),
}

/// Error for an invalid [`NameRule`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NameRuleError(String);

impl fmt::Display for NameRuleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for NameRuleError {}

impl NameRule {
    /// Parse `strict`, `first`, `last` or `pattern:<pattern>`.
    pub fn parse(s: &str) -> Result<NameRule, NameRuleError> {
        match s.trim() {
            "strict" => Ok(NameRule::Strict),
            "first" => Ok(NameRule::First),
            "last" => Ok(NameRule::Last),
            t => match t.strip_prefix("pattern:") {
                Some(p) if p.matches("{YYYYMM}").count() == 1 => {
                    Ok(NameRule::Pattern(p.to_string()))
                }
                Some(p) => Err(NameRuleError(format!(
                    "pattern {p:?} must contain {{YYYYMM}} exactly once"
                ))),
                None => Err(NameRuleError(format!(
                    "invalid rule {t:?}: expected strict, first, last or pattern:<pattern>"
                ))),
            },
        }
    }
}

/// The month read from one file name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NameMonth {
    Found(Period),
    /// No month in the name (or the pattern did not match).
    None,
    /// Several different months, with [`NameRule::Strict`].
    Ambiguous(Vec<Period>),
}

/// Read the month from a file name with `rule`.
pub fn month_from_name(name: &str, rule: &NameRule) -> NameMonth {
    let pick = |p: Option<&Period>| p.map_or(NameMonth::None, |p| NameMonth::Found(*p));
    match rule {
        NameRule::First => pick(months_in_name(name).first()),
        NameRule::Last => pick(months_in_name(name).last()),
        NameRule::Strict => {
            let mut all = months_in_name(name);
            all.dedup();
            all.sort();
            all.dedup();
            match all.len() {
                0 => NameMonth::None,
                1 => NameMonth::Found(all[0]),
                _ => NameMonth::Ambiguous(all),
            }
        }
        NameRule::Pattern(p) => match match_pattern(p, base_name(name)) {
            Some(ym) => match Period::parse(ym) {
                Ok(m @ Period::Month { .. }) => NameMonth::Found(m),
                _ => NameMonth::None,
            },
            None => NameMonth::None,
        },
    }
}

/// Match `name` against `pattern` (`*` = any text, `{YYYYMM}` = six digits)
/// and return the six digits.
fn match_pattern<'a>(pattern: &str, name: &'a str) -> Option<&'a str> {
    let (before, after) = pattern.split_once("{YYYYMM}")?;
    // Try every position of the six digits; patterns and names are short.
    let idx: Vec<usize> = name.char_indices().map(|(i, _)| i).collect();
    for &start in &idx {
        let end = start + 6;
        let Some(digits) = name.get(start..end) else {
            continue;
        };
        if digits.bytes().all(|b| b.is_ascii_digit())
            && wildcard(before, &name[..start])
            && wildcard(after, &name[end..])
        {
            return Some(digits);
        }
    }
    None
}

/// Whole-string match where `*` is any text (possibly empty).
fn wildcard(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0, 0);
    let (mut star, mut mark) = (None, 0);
    while ti < t.len() {
        if pi < p.len() && p[pi] != '*' && p[pi] == t[ti] {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|c| *c == '*')
}

/// Files picked for a period import, with the reasons others were left out.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileSelection {
    /// Files whose month is in the requested months, sorted by month, path.
    pub picked: Vec<PeriodFile>,
    /// Files with no month in the name.
    pub unknown: Vec<String>,
    /// Files whose name has several different months (strict rule).
    pub ambiguous: Vec<(String, Vec<Period>)>,
}

/// Like [`select_files`], reading each name's month with `rule`.
pub fn select_files_by<'a, I>(paths: I, months: &MonthSet, rule: &NameRule) -> FileSelection
where
    I: IntoIterator<Item = &'a str>,
{
    let mut sel = FileSelection::default();
    for path in paths {
        match month_from_name(path, rule) {
            NameMonth::Found(month) if months.contains(month) => sel.picked.push(PeriodFile {
                path: path.to_string(),
                month,
            }),
            NameMonth::Found(_) => {}
            NameMonth::None => sel.unknown.push(path.to_string()),
            NameMonth::Ambiguous(all) => sel.ambiguous.push((path.to_string(), all)),
        }
    }
    sel.picked
        .sort_by(|a, b| a.month.cmp(&b.month).then_with(|| a.path.cmp(&b.path)));
    sel
}

/// Pick the files whose name month falls inside `months`, sorted by month.
///
/// Files without a recognizable month are returned separately so callers can
/// report them instead of silently skipping them.
pub fn select_files<'a, I>(paths: I, months: &MonthSet) -> (Vec<PeriodFile>, Vec<String>)
where
    I: IntoIterator<Item = &'a str>,
{
    let mut picked = Vec::new();
    let mut unknown = Vec::new();
    for path in paths {
        match Period::from_file_name(path) {
            Some(month) if months.contains(month) => picked.push(PeriodFile {
                path: path.to_string(),
                month,
            }),
            Some(_) => {}
            None => unknown.push(path.to_string()),
        }
    }
    picked.sort_by(|a, b| a.month.cmp(&b.month).then_with(|| a.path.cmp(&b.path)));
    (picked, unknown)
}

/// Which months to replace, possibly relative to the run date.
///
/// Written as a comma-separated list, for example:
///
/// * `202611`, `2026-11` — one fixed month
/// * `2026` — one fixed year
/// * `this-month`, `last-month` — relative to the run date
/// * `this-year`, `last-year`
/// * `last-2-months` — the current month and the N-1 months before it
///
/// A daily job that refreshes the current and previous month uses
/// `this-month,last-month` (or `last-2-months`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeriodSpec(Vec<SpecItem>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SpecItem {
    Fixed(Period),
    /// `offset` months before the current month (0 = this month).
    RelMonth(u32),
    /// `offset` years before the current year.
    RelYear(u16),
    /// The current month and the `n - 1` months before it.
    LastMonths(u32),
}

impl PeriodSpec {
    /// Parse a comma-separated period spec.
    pub fn parse(s: &str) -> Result<PeriodSpec, ParsePeriodError> {
        let err = || ParsePeriodError(s.to_string());
        let mut items = Vec::new();
        for part in s.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            let lower = part.to_ascii_lowercase();
            let item = match lower.as_str() {
                "this-month" | "current-month" => SpecItem::RelMonth(0),
                "last-month" | "previous-month" => SpecItem::RelMonth(1),
                "this-year" | "current-year" => SpecItem::RelYear(0),
                "last-year" | "previous-year" => SpecItem::RelYear(1),
                _ => match lower
                    .strip_prefix("last-")
                    .and_then(|r| r.strip_suffix("-months"))
                {
                    Some(n) => match n.parse::<u32>() {
                        Ok(n @ 1..=120) => SpecItem::LastMonths(n),
                        _ => return Err(err()),
                    },
                    None => SpecItem::Fixed(Period::parse(part).map_err(|_| err())?),
                },
            };
            items.push(item);
        }
        if items.is_empty() {
            return Err(err());
        }
        Ok(PeriodSpec(items))
    }

    /// Whether the spec depends on the run date.
    pub fn is_relative(&self) -> bool {
        self.0.iter().any(|i| !matches!(i, SpecItem::Fixed(_)))
    }

    /// Resolve to a sorted, de-duplicated list of months, given the run
    /// date's `(year, month)`.
    pub fn resolve(&self, today: (u16, u8)) -> MonthSet {
        let mut months = Vec::new();
        let back = |n: u32| month_minus(today, n);
        for item in &self.0 {
            match *item {
                SpecItem::Fixed(p) => months.extend(months_of(p)),
                SpecItem::RelMonth(n) => months.push(back(n)),
                SpecItem::RelYear(n) => {
                    months.extend(months_of(Period::Year(today.0.saturating_sub(n))))
                }
                SpecItem::LastMonths(n) => months.extend((0..n).map(back)),
            }
        }
        MonthSet::new(months)
    }
}

impl std::str::FromStr for PeriodSpec {
    type Err = ParsePeriodError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        PeriodSpec::parse(s)
    }
}

fn months_of(p: Period) -> Vec<Period> {
    match p {
        Period::Month { .. } => vec![p],
        Period::Year(year) => (1..=12)
            .map(|month| Period::Month { year, month })
            .collect(),
    }
}

fn month_minus((y, m): (u16, u8), n: u32) -> Period {
    let idx = u32::from(y) * 12 + u32::from(m - 1) - n;
    Period::Month {
        year: (idx / 12) as u16,
        month: (idx % 12) as u8 + 1,
    }
}

/// A sorted, de-duplicated set of months to replace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonthSet(Vec<Period>);

impl MonthSet {
    /// Build from any months (years are expanded to their twelve months).
    pub fn new(periods: impl IntoIterator<Item = Period>) -> MonthSet {
        let mut v: Vec<Period> = periods.into_iter().flat_map(months_of).collect();
        v.sort();
        v.dedup();
        MonthSet(v)
    }

    /// The months, oldest first.
    pub fn months(&self) -> &[Period] {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Whether `p` lies entirely inside the set.
    pub fn contains(&self, p: Period) -> bool {
        months_of(p).iter().all(|m| self.0.binary_search(m).is_ok())
    }

    /// Contiguous runs of months as inclusive `(first, last)` pairs.
    pub fn ranges(&self) -> Vec<(Period, Period)> {
        let mut out: Vec<(Period, Period)> = Vec::new();
        for &m in &self.0 {
            match out.last_mut() {
                Some((_, last)) if month_minus(m.first_month(), 1) == *last => *last = m,
                _ => out.push((m, m)),
            }
        }
        out
    }

    /// Human-readable label such as `202611-202612` or `202601,202603`.
    pub fn label(&self) -> String {
        self.ranges()
            .iter()
            .map(|(a, b)| if a == b { a.key() } else { format!("{a}-{b}") })
            .collect::<Vec<_>>()
            .join(",")
    }
}

impl From<Period> for MonthSet {
    fn from(p: Period) -> MonthSet {
        MonthSet::new([p])
    }
}

/// The current `(year, month)` at a fixed UTC offset in minutes
/// (for example `540` for Japan Standard Time).
pub fn current_month(utc_offset_minutes: i32) -> (u16, u8) {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    month_at(secs, utc_offset_minutes)
}

/// The `(year, month)` of a Unix time (seconds) at a fixed UTC offset.
pub fn month_at(unix_secs: i64, utc_offset_minutes: i32) -> (u16, u8) {
    let days = (unix_secs + i64::from(utc_offset_minutes) * 60).div_euclid(86_400);
    let (y, m, _) = civil_from_days(days);
    (y as u16, m as u8)
}

/// Days since 1970-01-01 to `(year, month, day)` (Howard Hinnant's algorithm).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

/// Months in `months` that none of `files` covers.
///
/// Replacing such a month would delete its rows and insert nothing, so
/// callers should stop unless the user explicitly allows it.
pub fn missing_months(months: &MonthSet, files: &[PeriodFile]) -> Vec<Period> {
    months
        .months()
        .iter()
        .copied()
        .filter(|m| !files.iter().any(|f| f.month.contains(*m)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_months_and_years() {
        assert_eq!(
            Period::parse("202611"),
            Ok(Period::month(2026, 11).unwrap())
        );
        assert_eq!(
            Period::parse("2026-01"),
            Ok(Period::month(2026, 1).unwrap())
        );
        assert_eq!(
            Period::parse("2026/12"),
            Ok(Period::month(2026, 12).unwrap())
        );
        assert_eq!(Period::parse(" 2026 "), Ok(Period::Year(2026)));
        for bad in [
            "202613", "202600", "2026-1", "20261", "abcd", "2026_11", "1800", "",
        ] {
            assert!(Period::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn display_round_trips() {
        for s in ["202611", "2026"] {
            assert_eq!(Period::parse(s).unwrap().to_string(), s);
        }
    }

    #[test]
    fn month_from_file_name() {
        let m = |y, mo| Some(Period::month(y, mo).unwrap());
        assert_eq!(
            Period::from_file_name("売上明細表_202611.xlsx"),
            m(2026, 11)
        );
        assert_eq!(
            Period::from_file_name("C:\\data\\2025\\売上明細表_202601.xlsx"),
            m(2026, 1)
        );
        assert_eq!(
            Period::from_file_name("/x/202512/sales-202601.xlsx"),
            m(2026, 1)
        );
        assert_eq!(
            Period::from_file_name("店舗01_売上_202611.xlsx"),
            m(2026, 11)
        );
        // A full date is not a month token.
        assert_eq!(Period::from_file_name("売上_20261130.xlsx"), None);
        assert_eq!(Period::from_file_name("売上明細表.xlsx"), None);
        assert_eq!(Period::from_file_name("売上_202613.xlsx"), None);
    }

    #[test]
    fn year_contains_its_months() {
        let y = Period::Year(2026);
        assert!(y.contains(Period::month(2026, 1).unwrap()));
        assert!(y.contains(Period::month(2026, 12).unwrap()));
        assert!(!y.contains(Period::month(2025, 12).unwrap()));
        assert!(y.contains(y));
        let m = Period::month(2026, 11).unwrap();
        assert!(m.contains(m));
        assert!(!m.contains(y));
    }

    #[test]
    fn end_exclusive_rolls_over_year() {
        assert_eq!(Period::Year(2026).end_exclusive_month(), (2027, 1));
        assert_eq!(
            Period::month(2026, 12).unwrap().end_exclusive_month(),
            (2027, 1)
        );
        assert_eq!(
            Period::month(2026, 11).unwrap().end_exclusive_month(),
            (2026, 12)
        );
    }

    #[test]
    fn selects_files_in_period() {
        let files = [
            "売上明細表_202612.xlsx",
            "売上明細表_202611.xlsx",
            "売上明細表_202512.xlsx",
            "メモ.xlsx",
        ];
        let (picked, unknown) = select_files(files, &Period::Year(2026).into());
        let names: Vec<_> = picked.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(names, ["売上明細表_202611.xlsx", "売上明細表_202612.xlsx"]);
        assert_eq!(unknown, ["メモ.xlsx"]);

        let (picked, _) = select_files(files, &Period::parse("202611").unwrap().into());
        assert_eq!(picked.len(), 1);
        assert_eq!(picked[0].month.key(), "202611");

        let want = PeriodSpec::parse("202610,202611")
            .unwrap()
            .resolve((2026, 12));
        let (picked, _) = select_files(files, &want);
        assert_eq!(
            missing_months(&want, &picked),
            [Period::month(2026, 10).unwrap()]
        );
    }

    #[test]
    fn relative_specs_resolve_against_run_month() {
        let spec = PeriodSpec::parse("this-month,last-month").unwrap();
        assert!(spec.is_relative());
        assert_eq!(spec.resolve((2026, 12)).label(), "202611-202612");
        // January rolls back into the previous year.
        assert_eq!(spec.resolve((2027, 1)).label(), "202612-202701");
        assert_eq!(
            PeriodSpec::parse("last-2-months")
                .unwrap()
                .resolve((2027, 1)),
            spec.resolve((2027, 1))
        );
        assert_eq!(
            PeriodSpec::parse("last-year")
                .unwrap()
                .resolve((2026, 5))
                .label(),
            "202501-202512"
        );
    }

    #[test]
    fn fixed_specs_and_gaps() {
        let spec = PeriodSpec::parse("202601, 2026-03,202602,202606").unwrap();
        assert!(!spec.is_relative());
        let set = spec.resolve((2000, 1));
        assert_eq!(set.label(), "202601-202603,202606");
        assert_eq!(set.ranges().len(), 2);
        assert_eq!(
            PeriodSpec::parse("2026")
                .unwrap()
                .resolve((2000, 1))
                .months()
                .len(),
            12
        );
        for bad in [
            "",
            "next-month",
            "last-0-months",
            "2026-13",
            "last-x-months",
        ] {
            assert!(PeriodSpec::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn month_boundaries_depend_on_time_zone() {
        // 2026-11-30T15:00:00Z = 2026-12-01 00:00 in Japan.
        let t = 1_796_050_800;
        assert_eq!(month_at(t, 0), (2026, 11));
        assert_eq!(month_at(t, 540), (2026, 12));
        assert_eq!(month_at(t - 1, 540), (2026, 11));
        // New Year: 2026-12-31T16:00:00Z = 2027-01-01 00:00 in China/Taiwan (+08:00).
        let ny = 1_798_732_800;
        assert_eq!(month_at(ny, 480), (2027, 1));
        assert_eq!(month_at(ny - 1, 480), (2026, 12));
        // Negative offsets roll back.
        assert_eq!(month_at(1_798_761_600, -300), (2026, 12)); // 2027-01-01T00:00Z
        // Relative spec at the boundary.
        let spec = PeriodSpec::parse("this-month,last-month").unwrap();
        assert_eq!(spec.resolve(month_at(ny, 480)).label(), "202612-202701");
        assert_eq!(spec.resolve(month_at(ny, 0)).label(), "202611-202612");
    }

    #[test]
    fn chinese_file_names() {
        let m = Some(Period::month(2026, 11).unwrap());
        assert_eq!(Period::from_file_name("销售明细_202611.xlsx"), m);
        assert_eq!(Period::from_file_name("銷售明細表-202611.xlsx"), m);
        assert_eq!(
            Period::from_file_name("D:\\报表\\2026年\\销售202611.xlsx"),
            m
        );
    }

    #[test]
    fn civil_dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(20_819), (2027, 1, 1));
        assert_eq!(civil_from_days(20_818), (2026, 12, 31));
        let (y, m) = current_month(540);
        assert!(y >= 2024 && (1..=12).contains(&m));
    }

    #[test]
    fn several_months_in_a_name() {
        let name = "data/売上_202610_修正202611.csv";
        let (oct, nov) = (
            Period::month(2026, 10).unwrap(),
            Period::month(2026, 11).unwrap(),
        );
        assert_eq!(months_in_name(name), vec![oct, nov]);
        assert_eq!(
            month_from_name(name, &NameRule::Strict),
            NameMonth::Ambiguous(vec![oct, nov])
        );
        assert_eq!(
            month_from_name(name, &NameRule::First),
            NameMonth::Found(oct)
        );
        assert_eq!(
            month_from_name(name, &NameRule::Last),
            NameMonth::Found(nov)
        );
        // The same month twice is not ambiguous.
        assert_eq!(
            month_from_name("202611_売上_202611.csv", &NameRule::Strict),
            NameMonth::Found(nov)
        );
        assert_eq!(
            month_from_name("売上.csv", &NameRule::Strict),
            NameMonth::None
        );
        // 8-digit dates are not months.
        assert_eq!(
            month_from_name("売上_202611_20261205.csv", &NameRule::Strict),
            NameMonth::Found(nov)
        );
    }

    #[test]
    fn name_patterns() {
        let r = NameRule::parse("pattern:売上_{YYYYMM}_修正*.csv").unwrap();
        let oct = Period::month(2026, 10).unwrap();
        assert_eq!(
            month_from_name("in/売上_202610_修正202611.csv", &r),
            NameMonth::Found(oct)
        );
        assert_eq!(
            month_from_name("売上_202610_修正.csv", &r),
            NameMonth::Found(oct)
        );
        assert_eq!(month_from_name("売上_202610.csv", &r), NameMonth::None);
        assert_eq!(month_from_name("売上_202613_修正.csv", &r), NameMonth::None);
        let star = NameRule::parse("pattern:*_{YYYYMM}.xlsx").unwrap();
        assert_eq!(
            month_from_name("销售_202610_202611.xlsx", &star),
            NameMonth::Found(Period::month(2026, 11).unwrap())
        );
        assert!(NameRule::parse("pattern:売上.csv").is_err());
        assert!(NameRule::parse("pattern:{YYYYMM}{YYYYMM}").is_err());
        assert!(NameRule::parse("newest").is_err());
        assert_eq!(NameRule::parse("first").unwrap(), NameRule::First);
        assert_eq!(NameRule::default(), NameRule::Strict);
    }

    #[test]
    fn selection_reports_ambiguous_names() {
        let months: MonthSet = Period::year(2026).unwrap().into();
        let files = [
            "売上_202611.csv",
            "売上_202610_修正202611.csv",
            "不明.csv",
            "売上_202511.csv",
        ];
        let sel = select_files_by(files, &months, &NameRule::Strict);
        assert_eq!(sel.picked.len(), 1);
        assert_eq!(sel.unknown, vec!["不明.csv".to_string()]);
        assert_eq!(sel.ambiguous.len(), 1);
        assert_eq!(sel.ambiguous[0].0, "売上_202610_修正202611.csv");
        let sel = select_files_by(files, &months, &NameRule::First);
        assert_eq!(sel.picked.len(), 2);
        assert!(sel.ambiguous.is_empty());
    }
}
