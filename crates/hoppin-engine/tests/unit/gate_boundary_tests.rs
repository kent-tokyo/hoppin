use std::fmt::Write as _;

use super::*;
use hoppin_core::data::Field;

/// `n / 10^places` as text.
fn decimal(n: u64, places: u32) -> String {
    let unit = 10u64.pow(places);
    if places == 0 {
        n.to_string()
    } else {
        format!(
            "{}.{:0places$}",
            n / unit,
            n % unit,
            places = places as usize
        )
    }
}

/// What the Lean model of `formal/gate/` is compared with: rate limits at,
/// just below and just above the true rate.
#[test]
fn gate_cases() {
    let mut state = 0x2545_f491_4f6c_dd1du64;
    let mut below = move |n: u64| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state % n
    };
    let mut cases = String::new();
    for _ in 0..6000 {
        let rows = 1 + [below(12), below(3000)][below(2) as usize];
        let failed = below(rows + 1);
        let places = below(10) as u32;
        // The limit next to the true rate, when it can be written.
        let near = failed * 10u64.pow(places) / rows;
        let limit = (near + below(3)).saturating_sub(1);
        let upper = below(2) == 0;
        let rule = GateRule {
            name: "r".into(),
            metric: "null-rate".into(),
            columns: vec!["a".into()],
            condition: None,
            min: (!upper).then(|| decimal(limit, places)),
            max: upper.then(|| decimal(limit, places)),
            action: Action::Error,
        };
        let mut gate = Gate::new(GateOptions {
            rules: vec![rule],
            rules_file: None,
            rules_sha256: None,
            rules_version: None,
            report_column: "report".into(),
            memory: None,
        });
        gate.output_schema(&Schema::new(vec![Field {
            name: "a".into(),
            ty: DataType::String,
            nullable: true,
        }]))
        .unwrap();
        for i in 0..rows {
            let value = if i < failed {
                Value::Null
            } else {
                Value::Text("x".into())
            };
            gate.apply(Row {
                row: i,
                values: vec![value],
            })
            .unwrap();
        }
        let stopped = gate.finish().is_err();
        writeln!(
            cases,
            "{}\t{failed}\t{rows}\t{limit}\t{places}\t{stopped}",
            if upper { "max" } else { "min" }
        )
        .unwrap();
    }
    if let Ok(file) = std::env::var("HOPPIN_GATE_CASES") {
        std::fs::write(file, cases).unwrap();
    }
}
