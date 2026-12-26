use super::*;

fn run_toml(src: &str) -> WorkflowResult {
    let opts = RunOptions {
        base_dir: std::env::temp_dir(),
        ..RunOptions::default()
    };
    run(&parse(src).unwrap(), &opts).unwrap()
}

fn act(rest: &str) -> String {
    format!("[[actions]]\nname='pc'\ntype='check-system'\n{rest}\n")
}

#[test]
fn reports_every_value_and_marks_the_high_ones() {
    let (text, high) = report(&[("CPU", 97.24, 90.0), ("memory", 41.0, 85.5)]);
    assert_eq!(text, "CPU 97.2% (limit 90%), memory 41.0%");
    assert!(high);
    assert!(!report(&[("disk", 89.94, 90.0)]).1);
    assert!(report(&[("disk", 89.96, 90.0)]).1);
}

#[test]
fn measures_this_computer() {
    // Every measure is a real percentage, also with no limit given.
    let r = run_toml(&act("seconds=1"));
    let m = &r.actions[0].message;
    for name in ["CPU ", "memory ", "disk "] {
        assert!(m.contains(name), "{m}");
    }
    for part in m.split(", ") {
        let n: f64 = part.split([' ', '%']).nth(1).unwrap().parse().unwrap();
        assert!((0.0..=100.0).contains(&n), "{m}");
    }
    assert!(memory_percent().unwrap() > 0.0);
    // Only what was asked for is measured.
    let r = run_toml(&act("max-memory=100"));
    let m = &r.actions[0].message;
    assert!(r.ok && m.starts_with("memory ") && !m.contains(','), "{m}");
    let r = run_toml(&act("max-disk=100\nfolder='no-such-folder-here'"));
    assert!(!r.ok && r.actions[0].message.contains("no-such-folder-here"));
}

#[test]
fn a_failure_hop_gets_the_values() {
    for (limit, reached) in [("0.1", true), ("100", false)] {
        let r = run_toml(&format!(
            "[parameters]\nLIMIT='{limit}'\n{}[[actions]]\nname='tell'\ntype='log'\ntext='high: ${{STATUS}}'\n[[hops]]\nfrom='pc'\nto='tell'\nwhen='failure'\n",
            act("max-memory='${LIMIT}'\nresult-variable='STATUS'")
        ));
        assert!(r.ok);
        assert_eq!(r.actions.len() == 2, reached, "{limit}");
        if reached {
            let m = &r.actions[1].message;
            assert!(
                m.starts_with("high: memory ") && m.contains("(limit 0.1%)"),
                "{m}"
            );
        }
    }
    // A mistake in a parameter is reported when it runs.
    let r = run_toml(&format!(
        "[parameters]\nLIMIT='lots'\n{}",
        act("max-memory='${LIMIT}'")
    ));
    assert!(!r.ok && r.actions[0].message.contains("such as 90"));
}

#[test]
fn reads_and_writes_its_settings() {
    let all = "max-cpu=90\nmax-memory='85%'\nmax-disk='${D}'\nfolder='data'\nseconds=30\nresult-variable='S'";
    for rest in ["", all] {
        let def = parse(&act(rest)).unwrap();
        assert_eq!(parse(&def.to_toml()).unwrap(), def);
    }
    for bad in [
        "max-cpu=0",
        "max-cpu=101",
        "max-memory='high'",
        "max-disk=-5",
        "max-disk='NaN'",
        "seconds=0",
        "seconds=1.5",
        "seconds=9999",
    ] {
        let e = parse(&act(bad)).unwrap_err();
        assert!(e.contains("such as"), "{bad}: {e}");
    }
    assert!(parse(&act("cpu=90")).unwrap_err().contains("max-cpu"));
}
