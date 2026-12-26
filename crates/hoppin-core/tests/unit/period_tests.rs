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

#[test]
fn parses_days() {
    let d = Period::day(2026, 12, 16).unwrap();
    assert_eq!(Period::parse("20261216"), Ok(d));
    assert_eq!(Period::parse("2026-12-16"), Ok(d));
    assert_eq!(Period::parse("2026/12/16"), Ok(d));
    assert_eq!(d.to_string(), "20261216");
    assert_eq!(d.granularity(), Granularity::Day);
    assert_eq!(
        Period::parse("20240229"),
        Ok(Period::day(2024, 2, 29).unwrap())
    );
    for bad in [
        "20250229",
        "20261232",
        "20261300",
        "20261200",
        "2026-12/16",
        "2026-1216",
        "2026121",
        "202612160",
    ] {
        assert!(Period::parse(bad).is_err(), "{bad}");
    }
    assert!(
        Period::parse("20251301")
            .unwrap_err()
            .to_string()
            .contains("YYYYMMDD")
    );
}

#[test]
fn day_ranges_and_containment() {
    let d = Period::day(2026, 12, 31).unwrap();
    assert_eq!(d.start_date(), (2026, 12, 31));
    assert_eq!(d.end_exclusive_date(), (2027, 1, 1));
    assert_eq!(
        Period::day(2024, 2, 28).unwrap().end_exclusive_date(),
        (2024, 2, 29)
    );
    assert_eq!(
        Period::month(2026, 2).unwrap().end_exclusive_date(),
        (2026, 3, 1)
    );
    assert!(Period::month(2026, 12).unwrap().contains(d));
    assert!(!d.contains(Period::month(2026, 12).unwrap()));
    assert!(d.contains(d));
    for n in [-1000, 0, 1, 20_818, 20_819, 100_000] {
        let (y, m, dd) = date_of_days(n);
        assert_eq!(days_from_civil(y, m, dd), n);
    }
}

#[test]
fn day_specs_resolve_against_run_date() {
    let spec = PeriodSpec::parse("today,yesterday").unwrap();
    assert!(spec.is_relative());
    assert_eq!(spec.granularity(), Granularity::Day);
    assert_eq!(spec.resolve_on((2026, 12, 16)).label(), "20261215-20261216");
    // New Year and leap days roll back correctly.
    assert_eq!(spec.resolve_on((2027, 1, 1)).label(), "20261231-20270101");
    assert_eq!(
        PeriodSpec::parse("yesterday")
            .unwrap()
            .resolve_on((2024, 3, 1))
            .label(),
        "20240229"
    );
    let week = PeriodSpec::parse("last-7-days")
        .unwrap()
        .resolve_on((2026, 12, 3));
    assert_eq!(week.months().len(), 7);
    assert_eq!(week.label(), "20261127-20261203");
    assert_eq!(week.granularity(), Some(Granularity::Day));
    let fixed = PeriodSpec::parse("20261201, 2026-12-03,20261202,20261210").unwrap();
    assert!(!fixed.is_relative());
    assert_eq!(
        fixed.resolve_on((2000, 1, 1)).label(),
        "20261201-20261203,20261210"
    );
    assert_eq!(fixed.resolve_on((2000, 1, 1)).ranges().len(), 2);
    for bad in ["last-0-days", "last-367-days", "last-x-days", "tomorrow"] {
        assert!(PeriodSpec::parse(bad).is_err(), "{bad}");
    }
    // Days and months are never mixed.
    for mixed in ["today,this-month", "20261216,202612", "2026,yesterday"] {
        let e = PeriodSpec::parse(mixed).unwrap_err().to_string();
        assert!(e.contains("cannot be mixed"), "{mixed}: {e}");
    }
    assert_eq!(
        PeriodSpec::parse("this-month").unwrap().granularity(),
        Granularity::Month
    );
}

#[test]
fn day_boundaries_depend_on_time_zone() {
    // 2026-12-15T15:00:00Z = 2026-12-16 00:00 in Japan.
    let t = 1_797_346_800;
    assert_eq!(date_at(t, 0), (2026, 12, 15));
    assert_eq!(date_at(t, 540), (2026, 12, 16));
    assert_eq!(date_at(t - 1, 540), (2026, 12, 15));
    let (y, m, d) = current_date(540);
    assert!(y >= 2024 && (1..=12).contains(&m) && (1..=31).contains(&d));
}

#[test]
fn days_from_file_names() {
    let d = Period::day(2026, 12, 16).unwrap();
    let day = Granularity::Day;
    assert_eq!(days_in_name("売上_20261216.csv"), vec![d]);
    // Six-digit months are not days, and eight digits are not months.
    assert_eq!(days_in_name("売上_202612.csv"), vec![]);
    assert_eq!(months_in_name("売上_20261216.csv"), vec![]);
    assert_eq!(days_in_name("売上_20261232.csv"), vec![]);
    assert_eq!(
        period_from_name("in/売上_202612_20261216.csv", &NameRule::Strict, day),
        NameMonth::Found(d)
    );
    assert_eq!(
        period_from_name("売上_20261215_修正20261216.csv", &NameRule::Strict, day),
        NameMonth::Ambiguous(vec![Period::day(2026, 12, 15).unwrap(), d])
    );
    assert_eq!(
        period_from_name("売上_20261215_修正20261216.csv", &NameRule::Last, day),
        NameMonth::Found(d)
    );
    let r = NameRule::parse("pattern:売上_{YYYYMMDD}_*.csv").unwrap();
    assert_eq!(r.granularity(), Some(Granularity::Day));
    assert_eq!(
        period_from_name("売上_20261216_店舗01.csv", &r, day),
        NameMonth::Found(d)
    );
    // A day pattern never reads months, and a month pattern never days.
    assert_eq!(
        period_from_name("売上_20261216_店舗01.csv", &r, Granularity::Month),
        NameMonth::None
    );
    let m = NameRule::parse("pattern:売上_{YYYYMM}*.csv").unwrap();
    assert_eq!(m.granularity(), Some(Granularity::Month));
    assert_eq!(
        period_from_name("売上_20261216.csv", &m, day),
        NameMonth::None
    );
    assert!(NameRule::parse("pattern:{YYYYMM}_{YYYYMMDD}.csv").is_err());

    let days = PeriodSpec::parse("today,yesterday")
        .unwrap()
        .resolve_on((2026, 12, 16));
    let files = [
        "売上_20261216.csv",
        "売上_20261214.csv",
        "メモ.csv",
        "売上_202612.csv",
    ];
    let sel = select_files_by(files, &days, &NameRule::Strict);
    assert_eq!(sel.picked.len(), 1);
    assert_eq!(sel.picked[0].month, d);
    // The monthly file has no day in its name, so it is reported.
    assert_eq!(
        sel.unknown,
        vec!["メモ.csv".to_string(), "売上_202612.csv".to_string()]
    );
    assert_eq!(
        missing_months(&days, &sel.picked),
        [Period::day(2026, 12, 15).unwrap()]
    );
}
