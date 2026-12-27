use super::*;

fn of(line: &str) -> Option<(String, String)> {
    let args: Vec<String> = line.split(' ').map(String::from).collect();
    note(&args).map(|n| (n.command, n.target))
}

#[test]
fn what_changes_is_noted_without_its_values() {
    let some = |c: &str, t: &str| Some((c.to_string(), t.to_string()));
    assert_eq!(
        of("run --param PASSWORD=x.toml job.toml"),
        some("hoppin run", "job.toml")
    );
    assert_eq!(of("users add kim --admin"), some("hoppin users add", "kim"));
    assert_eq!(of("users off"), some("hoppin users off", ""));
    assert_eq!(
        of("db load --url postgres://a:b@c/d --table t x.csv"),
        some("hoppin db load", "t")
    );
    assert_eq!(
        of("replace --table=S --execute a.xlsx"),
        some("hoppin replace", "S")
    );
    for quiet in [
        "run --check job.toml",
        "run --help",
        "users list",
        "replace --table S a.xlsx",
        "hop import a.hpl --dry-run",
        "db check --url u",
        "inspect a.csv",
    ] {
        assert_eq!(of(quiet), None, "{quiet}");
    }
}
