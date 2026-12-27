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
