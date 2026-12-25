//! XML templates that are wrong, and child definitions run once per row.

use std::path::{Path, PathBuf};

use hoppin_engine::definition::parse;
use hoppin_engine::runner::{RunOptions, run};

fn folder(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("hoppin-xr-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn pipeline(dir: &Path, step: &str) -> Result<(), String> {
    let def = parse(&format!(
        "[[steps]]\nname = \"in\"\ntype = \"csv-input\"\nfile = \"in.csv\"\n\
         [[steps]]\nname = \"s\"\n{step}\n\
         [[hops]]\nfrom = \"in\"\nto = \"s\"\n"
    ))?;
    let opts = RunOptions {
        base_dir: dir.to_path_buf(),
        ..RunOptions::default()
    };
    let r = run(&def, &opts)?;
    match r.report.rejects.first() {
        Some(e) => Err(format!("{e:?}")),
        None => Ok(()),
    }
}

#[test]
fn xml_templates() {
    let d = folder("xml");
    std::fs::write(d.join("in.csv"), "id,g,x\n1,a,<p/>\n2,a,\n").unwrap();
    for (template, want) in [
        ("", "no element"),
        ("<a>{}</a>", "names no column"),
        ("<a>}</a>", "without"),
        ("text<a/>", "outside the elements"),
        ("<a", "XML"),
        ("<a>", "not closed"),
        ("<a hoppin:each=\"\"/>", "is empty"),
        (
            "<a><hoppin:xml column=\"x\" z=\"1\"/></a>",
            "takes `column`",
        ),
        (
            "<a><hoppin:xml column=\"x\">t</hoppin:xml></a>",
            "must be empty",
        ),
        ("<a a=\"{\"/>", "a"),
    ] {
        let step = format!("type = \"xml-output\"\nfile = \"o.xml\"\ntemplate = '{template}'");
        match pipeline(&d, &step) {
            Ok(()) => panic!("{template}: accepted"),
            Err(e) => assert!(e.contains(want), "{template}: {e}"),
        }
    }
    let good = "type = \"xml-output\"\nfile = \"o.xml\"\n\
                template = '<r><g hoppin:each=\"g\" k=\"{g}\"><i hoppin:each=\"row\" id=\"{id}\"><![CDATA[c]]>&amp;<hoppin:xml column=\"x\"/></i></g></r>'";
    pipeline(&d, good).unwrap();
    let text = std::fs::read_to_string(d.join("o.xml")).unwrap();
    assert!(text.contains("id=\"2\""), "{text}");
}

#[test]
fn run_each_children() {
    let d = folder("each");
    std::fs::write(d.join("in.csv"), "f,p,g\nchild.toml,1,a\nchild.toml,2,b\n").unwrap();
    std::fs::write(
        d.join("child.toml"),
        "[parameters]\nP = \"0\"\n[[steps]]\nname = \"r\"\ntype = \"data-grid\"\ncolumns = [\"v\"]\nrows = [[\"${P}\"]]\n\
         [[steps]]\nname = \"t\"\ntype = \"to-result\"\n[[hops]]\nfrom = \"r\"\nto = \"t\"\n",
    )
    .unwrap();
    std::fs::write(
        d.join("bad.toml"),
        "[[actions]]\nname = \"boom\"\ntype = \"fail\"\nmessage = \"nope\"\n",
    )
    .unwrap();
    let each = |body: &str| pipeline(&d, &format!("type = \"run-each\"\n{body}"));
    each("file = \"child.toml\"\nparams = { P = \"p\" }\nresult = \"ok\"\nerrors = \"n\"\nmessage = \"m\"").unwrap();
    each("file-column = \"f\"\ngroup = [\"g\"]\nresults = { v = \"integer\" }").unwrap();
    each("file = \"child.toml\"\ngroup-size = 2").unwrap();
    each("file = \"bad.toml\"\nresult = \"ok\"\nmessage = \"m\"").unwrap();
    for (body, want) in [
        (
            "file = \"child.toml\"\nparams = { Q = \"p\" }",
            "no parameter",
        ),
        (
            "file = \"child.toml\"\nparams = { P = \"zz\" }",
            "no column",
        ),
        ("file-column = \"zz\"", "file-column"),
        ("file = \"child.toml\"\ngroup = [\"zz\"]", "group"),
        ("file = \"none.toml\"", "none.toml"),
        ("file = \"bad.toml\"", "boom"),
    ] {
        match each(body) {
            Ok(()) => panic!("{body}: accepted"),
            Err(e) => assert!(e.contains(want), "{body}: {e}"),
        }
    }
}
