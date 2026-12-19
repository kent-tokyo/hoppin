//! `parquet-input` / `parquet-output` steps.

use std::path::PathBuf;
use std::process::Command;

fn hoppin(args: &[&str]) -> (Option<i32>, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .args(args)
        .output()
        .unwrap();
    (
        out.status.code(),
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hoppin-parquet-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// CSV → Parquet (typed with `cast`) → CSV gives the same text back.
#[test]
fn csv_to_parquet_and_back() {
    let dir = temp("round");
    let csv = "店舗,日付,金額\n𠮷野家 本店,2026-11-03,1234.50\n上海店,2026-11-04,-0.05\n서울점,2026-11-05,\n";
    std::fs::write(dir.join("in.csv"), csv).unwrap();
    std::fs::write(
        dir.join("to.hoppin.toml"),
        r#"
[[steps]]
name = "in"
type = "csv-input"
file = "in.csv"
[[steps]]
name = "types"
type = "cast"
columns = { "日付" = "date", "金額" = "decimal(14,2)" }
[[steps]]
name = "out"
type = "parquet-output"
file = "売上.parquet"
compression = "zstd"
"#,
    )
    .unwrap();
    let (code, out, err) = hoppin(&["run", dir.join("to.hoppin.toml").to_str().unwrap()]);
    assert_eq!(code, Some(0), "{out}{err}");
    std::fs::write(
        dir.join("back.hoppin.toml"),
        r#"
[[steps]]
name = "in"
type = "parquet-input"
file = "売上.parquet"
[[steps]]
name = "out"
type = "csv-output"
file = "back.csv"
"#,
    )
    .unwrap();
    let (code, out, err) = hoppin(&["run", dir.join("back.hoppin.toml").to_str().unwrap()]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(std::fs::read_to_string(dir.join("back.csv")).unwrap(), csv);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A decimal with more digits than the column keeps is rejected, never
/// rounded.
#[test]
fn too_many_decimals_are_rejected() {
    let dir = temp("scale");
    std::fs::write(dir.join("in.csv"), "金額\n1.005\n").unwrap();
    std::fs::write(
        dir.join("p.hoppin.toml"),
        r#"
[[steps]]
name = "in"
type = "csv-input"
file = "in.csv"
[[steps]]
name = "types"
type = "cast"
columns = { "金額" = "decimal(10,2)" }
[[steps]]
name = "out"
type = "parquet-output"
file = "out.parquet"
"#,
    )
    .unwrap();
    let (code, out, err) = hoppin(&["run", dir.join("p.hoppin.toml").to_str().unwrap()]);
    assert_eq!(code, Some(2), "{out}{err}");
    assert!(format!("{out}{err}").contains("no rounding"), "{out}{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Hop's Parquet output becomes select + rename + `parquet-output`.
#[test]
fn import_hop_parquet_output() {
    let dir = temp("hop");
    std::fs::write(dir.join("in.csv"), "id,name\n1,山田\n2,王\n").unwrap();
    std::fs::write(
        dir.join("出力.hpl"),
        r#"<?xml version="1.0" encoding="UTF-8"?>
<pipeline>
  <info><name>出力</name></info>
  <order><hop><from>読込</from><to>書込</to><enabled>Y</enabled></hop></order>
  <transform>
    <name>読込</name>
    <type>CSVInput</type>
    <filename>${Internal.Entry.Current.Folder}/in.csv</filename>
    <separator>,</separator>
    <header>Y</header>
  </transform>
  <transform>
    <name>書込</name>
    <type>ParquetFileOutput</type>
    <filename_base>${Internal.Entry.Current.Folder}/out/顧客</filename_base>
    <filename_ext>parquet</filename_ext>
    <filename_include_date>N</filename_include_date>
    <compression_codec>ZSTD</compression_codec>
    <fields>
      <field><source_field>name</source_field><target_field>氏名</target_field></field>
      <field><source_field>id</source_field><target_field>id</target_field></field>
    </fields>
  </transform>
</pipeline>
"#,
    )
    .unwrap();
    let (code, out, err) = hoppin(&["hop", "import", dir.join("出力.hpl").to_str().unwrap()]);
    assert_eq!(code, Some(0), "{out}{err}");
    let text = std::fs::read_to_string(dir.join("出力.hoppin.toml")).unwrap();
    assert!(text.contains("type = \"parquet-output\""), "{text}");
    assert!(text.contains("compression = \"zstd\""), "{text}");
    let (code, out, err) = hoppin(&["run", dir.join("出力.hoppin.toml").to_str().unwrap()]);
    assert_eq!(code, Some(0), "{out}{err}");
    std::fs::write(
        dir.join("back.hoppin.toml"),
        "[[steps]]\nname = \"in\"\ntype = \"parquet-input\"\nfile = \"out/顧客.parquet.zstd\"\n\
         [[steps]]\nname = \"out\"\ntype = \"csv-output\"\nfile = \"back.csv\"\n",
    )
    .unwrap();
    let (code, out, err) = hoppin(&["run", dir.join("back.hoppin.toml").to_str().unwrap()]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(
        std::fs::read_to_string(dir.join("back.csv")).unwrap(),
        "氏名,id\n山田,1\n王,2\n"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
