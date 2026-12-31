//! Where each column comes from, through every kind of step that can tell.

use axum::body::Body;
use axum::http::{Request, header};
use hoppin_server::pipeline::parse_text;
use hoppin_server::router;
use serde_json::{Value, json};
use tower::ServiceExt as _;

async fn lineage(toml: &str, step: &str, column: &str) -> Value {
    let parsed = parse_text(toml);
    let pipeline = serde_json::to_value(parsed.pipeline.expect("parses")).unwrap();
    let body = json!({"pipeline": pipeline, "step": step, "column": column});
    let response = router()
        .oneshot(
            Request::post("/api/pipeline/column-lineage")
                .header(header::HOST, "localhost:4580")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

/// `a` and `b` are data grids, then one step per line, chained.
fn chain(steps: &[(&str, &str, &str)]) -> String {
    let mut toml = String::from(
        "[[steps]]\nname = \"a\"\ntype = \"data-grid\"\ncolumns = [\"id\", \"x\"]\nrows = [[\"1\", \"2\"]]\n\
         [[steps]]\nname = \"b\"\ntype = \"data-grid\"\ncolumns = [\"id\", \"y\"]\nrows = [[\"1\", \"3\"]]\n",
    );
    for (name, ty, body) in steps {
        toml.push_str(&format!(
            "[[steps]]\nname = \"{name}\"\ntype = \"{ty}\"\n{body}\n"
        ));
    }
    toml
}

fn hops(links: &[(&str, &str)]) -> String {
    links
        .iter()
        .map(|(f, t)| format!("[[hops]]\nfrom = \"{f}\"\nto = \"{t}\"\n"))
        .collect()
}

#[tokio::test]
async fn follows_every_step() {
    let toml = chain(&[
        ("sel", "select", "columns = [\"id\", \"x\"]"),
        ("ren", "rename", "columns = { x = \"z\" }"),
        ("con", "constant", "columns = { k = \"1\" }"),
        (
            "calc",
            "calc",
            "columns = { m = \"z + 1\", n = \"case when m is null then -m else concat(k, z) end\", o = \"z in (k, 1) and not (z contains k or z = 1)\" }",
        ),
        ("cast", "cast", "columns = { m = \"string\" }"),
        ("flt", "filter", "condition = \"m > 0\""),
        ("sort", "sort", "columns = [\"m\"]"),
        ("rem", "remove", "columns = [\"k\"]"),
        ("out", "csv-output", "file = \"o.csv\""),
    ]) + &hops(&[
        ("a", "sel"),
        ("sel", "ren"),
        ("ren", "con"),
        ("con", "calc"),
        ("calc", "cast"),
        ("cast", "flt"),
        ("flt", "sort"),
        ("sort", "rem"),
        ("rem", "out"),
    ]);
    for column in ["id", "z", "k", "m", "n", "o", "nope", "${V}"] {
        for step in ["out", "calc", "cast", "con", "ren", "sel", "a"] {
            let answer = lineage(&toml, step, column).await;
            assert!(answer["error"].is_null(), "{step} {column}: {answer}");
            assert!(!answer["nodes"].as_array().unwrap().is_empty());
        }
    }
}

#[tokio::test]
async fn joins_and_lookups() {
    let toml = chain(&[
        ("j", "join", "left = \"a\"\nright = \"b\"\nkeys = [\"id\"]"),
        (
            "l",
            "lookup",
            "from = \"b\"\nkeys = [\"id\"]\nvalues = [\"y\"]",
        ),
        ("after", "sort", "columns = [\"id\"]"),
    ]) + &hops(&[
        ("a", "j"),
        ("b", "j"),
        ("j", "after"),
        ("a", "l"),
        ("b", "l"),
    ]);
    for column in ["id", "x", "y", "id_1", "nope"] {
        for step in ["after", "j", "l"] {
            let answer = lineage(&toml, step, column).await;
            assert!(answer["error"].is_null(), "{step} {column}: {answer}");
        }
    }
}

#[tokio::test]
async fn refuses_what_it_cannot_follow() {
    let toml = chain(&[]);
    for (step, column, want) in [("a", "", "column name"), ("zz", "id", "step not found")] {
        let answer = lineage(&toml, step, column).await;
        assert!(answer["error"].as_str().unwrap().contains(want), "{answer}");
    }
    let dynamic = chain(&[
        ("sel", "select", "columns = [\"${C}\"]"),
        ("ren", "rename", "columns = { \"${C}\" = \"d\" }"),
        ("g", "group-by", "group = [\"id\"]"),
    ]) + &hops(&[("a", "sel"), ("sel", "ren"), ("ren", "g")]);
    for step in ["sel", "ren", "g"] {
        let answer = lineage(&dynamic, step, "id").await;
        assert!(answer["error"].is_null(), "{answer}");
    }
}

#[tokio::test]
async fn reliability_steps_say_what_they_compute() {
    let steps = [
        (
            "unit",
            "unit-convert",
            "column = \"x\"\ninto = \"km\"\nfrom = \"m\"\nto = \"km\"",
        ),
        (
            "fuzzy",
            "fuzzy-cluster",
            "columns = [\"x\"]\nblock-by = [\"id\"]",
        ),
        ("tree", "hierarchy", "id = \"id\"\nparent = \"x\""),
        (
            "gate",
            "quality-gate",
            "rules = [{ name = \"r\", columns = [\"x\"], condition = \"id > 0\", metric = \"row-count\", min = \"1\", action = \"warn\" }]",
        ),
        (
            "contract",
            "schema-contract",
            "columns = { id = \"string\", x = \"integer\" }\noptional = [\"x\"]\ncast = true",
        ),
        ("profile", "profile", "sample-size = 10"),
        ("check", "reconcile", "from = \"a\"\nmetrics = [\"sum:x\"]"),
    ];
    let mut refused = Vec::new();
    for (name, ty, body) in steps {
        let toml = chain(&[(name, ty, body), ("after", "sort", "columns = [\"id\"]")])
            + &hops(&[("a", name), (name, "after")]);
        if let Err(e) = hoppin_engine::definition::parse(&toml) {
            refused.push(format!("{ty}: {e}"));
            continue;
        }
        for column in [
            "id",
            "x",
            "w",
            "km",
            "cluster_id",
            "hierarchy_path",
            "profile",
            "metric",
            "nope",
            "schema_changes",
            "quality_report",
        ] {
            for step in ["after", name] {
                let answer = lineage(&toml, step, column).await;
                assert!(answer["error"].is_null(), "{ty} {column}: {answer}");
                assert!(!answer["nodes"].as_array().unwrap().is_empty());
            }
        }
        let made = match ty {
            "unit-convert" => "km",
            "fuzzy-cluster" => "cluster_id",
            "hierarchy" => "hierarchy_path",
            "profile" => "profile",
            "reconcile" => "metric",
            _ => continue,
        };
        let answer = lineage(&toml, name, made).await;
        assert_eq!(answer["nodes"][0]["status"], "computed", "{ty}: {answer}");
    }
    assert!(refused.is_empty(), "{}", refused.join("\n"));
}

/// A later step needs the columns of everything before it.
#[tokio::test]
async fn schemas_are_followed_through_earlier_steps() {
    let tail = "column = \"x\"\ninto = \"km\"\nfrom = \"m\"\nto = \"km\"";
    let steps = [
        ("select", "columns = [\"x\"]\nkeep-unspecified = true"),
        ("select", "columns = [\"x\", \"gone\"]"),
        ("rename", "columns = { x = \"z\" }"),
        ("remove", "columns = [\"id\"]"),
        ("constant", "columns = { x = \"1\" }"),
        ("calc", "columns = { x = \"1\" }"),
        ("cast", "columns = { gone = \"string\" }"),
        ("filter", "condition = \"id > 0\""),
        (
            "quality-gate",
            "rules = [{ name = \"r\", columns = [\"x\"], metric = \"row-count\", min = \"1\", action = \"warn\" }]",
        ),
        (
            "schema-contract",
            "columns = { id = \"string\" }\nallow-extra = true",
        ),
        ("group-by", "group = [\"id\"]"),
    ];
    let mut refused = Vec::new();
    for (ty, body) in steps {
        let toml = chain(&[("mid", ty, body), ("tail", "unit-convert", tail)])
            + &hops(&[("a", "mid"), ("mid", "tail")]);
        if let Err(e) = hoppin_engine::definition::parse(&toml) {
            refused.push(format!("{ty}: {e}"));
            continue;
        }
        for column in ["id", "x", "z", "km", "nope"] {
            let answer = lineage(&toml, "tail", column).await;
            assert!(answer["error"].is_null(), "{ty} {column}: {answer}");
            assert!(!answer["nodes"].as_array().unwrap().is_empty());
        }
    }
    let count = chain(&[
        (
            "l",
            "lookup",
            "from = \"b\"\nkeys = [\"id\"]\nmode = \"count\"",
        ),
        ("tail", "unit-convert", tail),
    ]) + &hops(&[("a", "l"), ("b", "l"), ("l", "tail")]);
    let answer = lineage(&count, "tail", "match_count").await;
    assert!(answer["error"].is_null(), "{answer}");
    assert!(refused.is_empty(), "{}", refused.join("\n"));
}

/// What each reliability step adds, seen from a step after it.
#[tokio::test]
async fn reliability_columns_reach_later_steps() {
    let tail = "column = \"x\"\ninto = \"km\"\nfrom = \"m\"\nto = \"km\"";
    let fuzzy = "from = \"b\"\ncolumn = \"x\"\nlookup-column = \"y\"\nalgorithm = \"levenshtein\"\nmax = 2\nscore-column = \"d\"\nvalues = [{ column = \"y\", name = \"code\" }]";
    let cases = [
        ("reconcile", "from = \"a\"\nmetrics = [\"sum:x\"]", "metric"),
        (
            "schema-contract",
            "columns = { id = \"string\" }\nallow-extra = true",
            "x",
        ),
        ("fuzzy-cluster", "columns = [\"x\"]", "cluster_key"),
        (
            "hierarchy",
            "id = \"id\"\nparent = \"x\"",
            "hierarchy_depth",
        ),
        (
            "external-udf",
            "transport = \"wasm\"\nmodule = \"m.wasm\"\nmodule-sha256 = \"0000000000000000000000000000000000000000000000000000000000000000\"\ncolumns = [\"x\"]\noutputs = { z = \"string\" }",
            "z",
        ),
        ("text-chunk", "column = \"x\"", "chunk_text"),
        ("fuzzy-lookup", fuzzy, "code"),
    ];
    let mut refused = Vec::new();
    for (ty, body, made) in cases {
        let mut links = vec![("a", "mid"), ("mid", "tail")];
        if ty == "fuzzy-lookup" {
            links.push(("b", "mid"));
        }
        let toml = chain(&[("mid", ty, body), ("tail", "unit-convert", tail)]) + &hops(&links);
        if let Err(e) = hoppin_engine::definition::parse(&toml) {
            refused.push(format!("{ty}: {e}"));
            continue;
        }
        for column in [made, "id", "km", "nope"] {
            let answer = lineage(&toml, "tail", column).await;
            assert!(answer["error"].is_null(), "{ty} {column}: {answer}");
            assert!(!answer["nodes"].as_array().unwrap().is_empty());
        }
    }
    assert!(refused.is_empty(), "{}", refused.join("\n"));
}
