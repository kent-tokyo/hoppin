use super::*;

#[test]
fn numbers() {
    assert_eq!(thousands(0), "0");
    assert_eq!(thousands(999), "999");
    assert_eq!(thousands(1_284_512), "1,284,512");
    assert_eq!(human_bytes(512), "512 B");
    assert_eq!(human_bytes(1536), "1.5 KB");
}

/// The report does not depend on the number of column threads.
#[test]
fn same_report_on_any_number_of_threads() {
    let mut csv = String::from("code,date,amount,note,flag\n");
    for i in 0..5000 {
        let date = if i == 4321 {
            "not a date".to_string()
        } else {
            format!("2026/11/{:02}", i % 28 + 1)
        };
        let amount = match i % 7 {
            0 => format!("{},{:03}", i / 1000 + 1, i % 1000),
            1 => format!("▲{i}"),
            2 => format!("-{i}.25"),
            _ => i.to_string(),
        };
        let note = match i % 997 {
            0 => "縺ゅ≠縺".to_string(),
            1 => "Ã©t\u{e9}".to_string(),
            2 => "\u{FFFD}x".to_string(),
            _ => format!("備考{i}"),
        };
        let flag = if i % 1300 == 5 {
            "縺繧"
        } else if i % 2 == 0 {
            "true"
        } else {
            "FALSE"
        };
        if i % 1111 == 3 {
            csv.push_str("short,row\n");
        }
        csv.push_str(&format!("{i:05},{date},\"{amount}\",{note},{flag}\n"));
    }
    let dir = std::env::temp_dir().join(format!("hoppin-inspect-threads-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("t.csv");
    std::fs::write(&path, csv).unwrap();
    let types = [("amount".to_string(), ColumnType::Integer)];
    let report = |threads| {
        let mut r = inspect_on(&path, CsvOptions::default(), &types, Some(threads)).unwrap();
        r.elapsed_ms = 0;
        serde_json::to_string(&r).unwrap()
    };
    let one = report(1);
    assert!(!one.contains("\"mojibake_rows\":0,"), "{one}");
    assert!(!one.contains("\"invalid_rows\":0,"), "{one}");
    for threads in 2..=6 {
        assert_eq!(report(threads), one, "{threads} threads");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn widths() {
    assert_eq!(display_width("金額"), 4);
    assert_eq!(display_width("abc"), 3);
    assert_eq!(display_width("매출"), 4);
    assert_eq!(pad("金額", 6), "金額  ");
}
