use super::*;

#[test]
fn a_run_that_appends_says_what_would_be_added_twice() {
    let of = |mode: &str| {
        let p = pipeline::parse_text(&format!(
            "name = \"load\"\n[[steps]]\nname = \"in\"\ntype = \"csv-input\"\nfile = \"a.csv\"\n\
                 [[steps]]\nname = \"out\"\ntype = \"db-output\"\nurl = \"sqlite:x.db\"\n\
                 table = \"SALES\"\n{mode}\n[[hops]]\nfrom = \"in\"\nto = \"out\"\n"
        ))
        .pipeline
        .unwrap();
        repeats_of(&p, std::path::PathBuf::from("."))
    };
    let append = of("");
    assert_eq!(append.repeats.len(), 1);
    assert_eq!(append.repeats[0].table, "SALES");
    assert!(!append.unsure);
    assert!(of("mode = \"replace\"").repeats.is_empty());
}
