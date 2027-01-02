use apache_avro::{Reader, types::Value};
use hoppin_engine::{
    definition::parse,
    runner::{RunOptions, run},
};
use std::{fs, path::PathBuf};
#[derive(serde::Deserialize)]
struct Row {
    id: i32,
}
fn main() {
    let base = PathBuf::from(std::env::args().nth(1).unwrap());
    for p in fs::read_dir(&base)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "avro"))
    {
        let k = p.file_stem().unwrap().to_str().unwrap();
        let def = parse(&format!(
            r#"[[steps]]
name="in"
type="avro-input"
file="{k}.avro"
[[steps]]
name="out"
type="csv-output"
file="{k}.csv"
"#
        ))
        .unwrap();
        let result = run(
            &def,
            &RunOptions {
                base_dir: base.clone(),
                ..Default::default()
            },
        );
        println!(
            "{k} hoppin {:?}",
            result.map(|_| ()).map_err(|e| e.to_string())
        );
        let mut r = Reader::new(fs::File::open(&p).unwrap()).unwrap();
        let mut ids = vec![];
        for v in r.by_ref() {
            match v {
                Ok(Value::Record(f)) => {
                    if let Value::Int(x) = f[0].1 {
                        ids.push(x)
                    }
                }
                other => panic!("{other:?}"),
            }
        }
        fs::write(base.join(format!("{k}.rust")), format!("{ids:?}")).unwrap();
        println!("{k} after_none {:?} {:?}", r.next(), r.next());
        let typed = Reader::new(fs::File::open(&p).unwrap())
            .unwrap()
            .into_deser_iter::<Row>()
            .map(|row| row.unwrap().id)
            .collect::<Vec<_>>();
        fs::write(base.join(format!("{k}.typed")), format!("{typed:?}")).unwrap();
    }
}
