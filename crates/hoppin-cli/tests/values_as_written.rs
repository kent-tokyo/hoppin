//! Values that used to stop a run or change on the way: numbers outside a
//! float's range, offsets in timestamps.

mod common;

fn run(dir: &std::path::Path, toml: &str) -> String {
    let file = dir.join("p.toml");
    std::fs::write(&file, toml).unwrap();
    let (_, stdout, stderr) = common::hoppin(&["run", file.to_str().unwrap()]);
    stdout + &stderr
}

fn read(dir: &std::path::Path, name: &str) -> String {
    std::fs::read_to_string(dir.join(name)).unwrap()
}

#[test]
fn a_json_number_too_large_for_a_float_keeps_its_digits() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("in.json"),
        "{\"e\":1e400}\n{\"e\":1e-400}\n",
    )
    .unwrap();
    run(
        dir.path(),
        "name = \"n\"\n[[steps]]\nname = \"i\"\ntype = \"json-input\"\nfile = \"in.json\"\n\
         [[steps]]\nname = \"o\"\ntype = \"csv-output\"\nfile = \"out.csv\"\n",
    );
    assert_eq!(read(dir.path(), "out.csv"), "e\n1e+400\n1e-400\n");
}

#[test]
fn short_offsets_are_read_and_a_cast_says_how_to_convert_them() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("in.csv"),
        "at\n2026-01-01 00:00:00+00\n2026-01-01T09:00:00+0900\n",
    )
    .unwrap();
    run(
        dir.path(),
        "name = \"z\"\n[[steps]]\nname = \"i\"\ntype = \"csv-input\"\nfile = \"in.csv\"\n\
         [[steps]]\nname = \"c\"\ntype = \"calc\"\ncolumns = { t = 'zoned_time(\"Asia/Tokyo\", at)' }\n\
         [[steps]]\nname = \"s\"\ntype = \"select\"\ncolumns = [\"t\"]\n\
         [[steps]]\nname = \"o\"\ntype = \"csv-output\"\nfile = \"out.csv\"\n",
    );
    assert_eq!(
        read(dir.path(), "out.csv"),
        "t\n2026-01-01 09:00:00\n2026-01-01 09:00:00\n"
    );
    let out = run(
        dir.path(),
        "name = \"c\"\n[[steps]]\nname = \"i\"\ntype = \"csv-input\"\nfile = \"in.csv\"\n\
         [[steps]]\nname = \"c\"\ntype = \"cast\"\ncolumns = { at = \"timestamp\" }\n\
         [[steps]]\nname = \"o\"\ntype = \"csv-output\"\nfile = \"cast.csv\"\n",
    );
    assert!(out.contains("zoned_time("), "{out}");
}
