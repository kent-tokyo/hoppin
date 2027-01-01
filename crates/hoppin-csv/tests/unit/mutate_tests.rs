use super::*;

#[test]
fn faults_are_repeatable_and_listed() {
    let file = tempfile::NamedTempFile::new().unwrap();
    let mut text = String::from("code,amount\n");
    for i in 1..=50 {
        text.push_str(&format!("00{i},{i}\n"));
    }
    std::fs::write(file.path(), &text).unwrap();
    let run = || {
        let mut out = Vec::new();
        let done = mutate(file.path(), &CsvOptions::default(), &mut out, 5, 7).unwrap();
        (String::from_utf8(out).unwrap(), done)
    };
    let (out, done) = run();
    assert_eq!(out, run().0);
    assert_eq!(done.len(), 5);
    let kinds: std::collections::HashSet<_> =
        done.iter().map(|d| format!("{:?}", d.fault)).collect();
    assert_eq!(kinds.len(), 5);
    // One row dropped and one doubled.
    assert_eq!(out.lines().count(), 51);
    assert_ne!(out, text);
    for d in done.iter().filter(|d| d.fault == Fault::ChangeNumber) {
        assert_eq!(d.column.as_deref(), Some("amount"));
    }
}
