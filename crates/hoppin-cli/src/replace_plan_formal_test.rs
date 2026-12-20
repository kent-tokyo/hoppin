use super::prepare;
use std::fmt::Write as _;

#[test]
fn missing_policy_matrix() {
    let months = ["202601", "202602", "202603", "202604", "202605", "202606"];
    let mut cases = String::new();
    for policy in ["error", "skip", "delete"] {
        for present in 0u8..64 {
            let mut args: Vec<String> = [
                "--table",
                "DB.S.sales",
                "--month-column",
                "month",
                "--columns",
                "month,amount",
                "--period",
                "202601,202602,202603,202604,202605,202606",
                "--today",
                "202606",
                "--on-missing",
                policy,
                "--allow-delete-all",
                "outside_202701.csv",
            ]
            .into_iter()
            .map(str::to_string)
            .collect();
            for (i, month) in months.iter().enumerate() {
                if present & (1 << i) != 0 {
                    args.push(format!("sales_{month}.csv"));
                }
            }
            let result = prepare(&args);
            if policy == "error" && present != 63 {
                assert!(result.is_err(), "policy={policy} present={present}");
                writeln!(cases, "{policy} {present} error").unwrap();
                continue;
            }
            let prepared = result.unwrap_or_else(|e| panic!("{policy} {present}: {e}"));
            let loaded = prepared
                .inputs
                .as_ref()
                .map(|i| i.months.months().to_vec())
                .unwrap_or_default();
            let cleared = &prepared.review.cleared;
            let deleted = prepared
                .plan
                .as_ref()
                .map(|p| p.deleted.months())
                .unwrap_or_default();
            let outside = hoppin_core::Period::month(2027, 1).unwrap();
            assert!(!deleted.contains(&outside));
            let mut actions = String::new();
            for (i, month) in months.iter().copied().enumerate() {
                let action = if loaded.iter().any(|p| p.key() == month) {
                    'L'
                } else if cleared.iter().any(|p| p == month) {
                    'C'
                } else {
                    'P'
                };
                let expected = if present & (1 << i) != 0 {
                    'L'
                } else if policy == "delete" {
                    'C'
                } else {
                    'P'
                };
                assert_eq!(action, expected, "{policy} {present} {month}");
                let is_deleted = deleted.iter().any(|p| p.key() == month);
                assert_eq!(is_deleted, action != 'P', "{policy} {present} {month}");
                assert_eq!(
                    prepared.skipped.iter().any(|p| p == month),
                    action == 'P',
                    "{policy} {present} {month}"
                );
                actions.push(action);
            }
            assert!(!prepared.text.contains("'202701'"));
            writeln!(cases, "{policy} {present} {actions}").unwrap();
        }
    }
    if let Some(path) = std::env::var_os("HOPPIN_MISSING_CASES") {
        std::fs::write(path, cases).unwrap();
    }
}
