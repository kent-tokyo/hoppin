use super::*;

fn run(text: &str, synth: &SynthOptions) -> (String, SynthSummary) {
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(file.path(), text).unwrap();
    let mut out = Vec::new();
    let summary = synthesize(file.path(), &CsvOptions::default(), synth, &mut out).unwrap();
    (String::from_utf8(out).unwrap(), summary)
}

const INPUT: &str = "code,name,amount,date,kind,note\n\
    007,田中太郎,12.50,2026-01-30,A,\n\
    012,佐藤花子,3,2026-02-02,B,abc@ex.jp\n\
    045,鈴木一郎,100.25,2026-03-01,A,xy@ex.jp\n";

#[test]
fn shapes_and_ranges_are_kept_and_values_are_not() {
    let options = SynthOptions {
        rows: Some(200),
        seed: 7,
        keep_categories: false,
    };
    let (out, summary) = run(INPUT, &options);
    assert_eq!(out, run(INPUT, &options).0);
    assert_eq!(summary.rows, 200);
    assert!(summary.kept_values.is_empty());
    let mut lines = out.lines();
    assert_eq!(lines.next(), Some("code,name,amount,date,kind,note"));
    let mut codes = HashSet::new();
    for line in lines {
        let f: Vec<&str> = line.split(',').collect();
        assert!(f[0].len() == 3 && f[0].starts_with('0'), "{line}");
        codes.insert(f[0]);
        assert_eq!(f[1].chars().count(), 4, "{line}");
        let amount: f64 = f[2].parse().unwrap();
        assert!((3.0..=100_000.0).contains(&amount), "{line}");
        assert!(f[3] >= "2026-01-30", "{line}");
        assert!(
            f[5].is_empty() || f[5].ends_with('.') || f[5].contains('@'),
            "{line}"
        );
    }
    // Unique in the input, so as different as the shape allows (about 90).
    assert!(codes.len() > 60, "{}", codes.len());
    assert!(!out.contains("田中太郎") && !out.contains("abc@ex.jp"));
}

#[test]
fn categories_are_copied_only_when_asked() {
    let options = SynthOptions {
        rows: Some(50),
        seed: 1,
        keep_categories: true,
    };
    let (out, summary) = run(INPUT, &options);
    assert_eq!(summary.kept_values, ["kind"]);
    for line in out.lines().skip(1) {
        let kind = line.split(',').nth(4).unwrap();
        assert!(kind == "A" || kind == "B", "{line}");
    }
}

#[test]
fn dates_round_trip() {
    for z in [-800_000, -1, 0, 59, 60, 20_454, 2_900_000] {
        let (y, m, d) = civil(z);
        assert_eq!(days(y, m, d), z);
    }
}
