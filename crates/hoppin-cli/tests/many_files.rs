//! `*` inputs with more files than are held open together.

use std::process::Command;

#[test]
fn many_files_read_as_one_input_in_name_order() {
    let dir = std::env::temp_dir().join(format!("hoppin-many-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("in")).unwrap();
    let mut expected = String::from("id,v\n");
    for f in 0..40 {
        // A column that is a whole number in one file and a decimal in
        // another is read as a decimal in all of them.
        let v = if f == 39 { "0.5" } else { "1" };
        let text = format!("id,v\n{f},{v}\n");
        std::fs::write(dir.join(format!("in/p{f:03}.csv")), text).unwrap();
        expected.push_str(&format!("{f},{v}\n"));
    }
    std::fs::write(
        dir.join("p.toml"),
        "[[steps]]\nname = \"i\"\ntype = \"csv-input\"\nfile = \"in/*.csv\"\n\
         [[steps]]\nname = \"o\"\ntype = \"csv-output\"\nfile = \"o.csv\"\n",
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .current_dir(&dir)
        .args(["run", "p.toml"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("o.csv")).unwrap(),
        expected
    );
    std::fs::remove_dir_all(dir).unwrap();
}
