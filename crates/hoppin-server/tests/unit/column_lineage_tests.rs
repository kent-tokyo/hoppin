use super::*;
const PIPELINE: &str = r#"
[[steps]]
name = "source"
type = "data-grid"
columns = ["price", "quantity"]
rows = [["2", "3"]]
[[steps]]
name = "rename"
type = "rename"
columns = { price = "unit" }
[[steps]]
name = "calculate"
type = "calc"
columns = { subtotal = "unit * quantity", total = "subtotal + unit", label = "'quantity'" }
[[steps]]
name = "select"
type = "select"
columns = ["total", "label"]
[[steps]]
name = "out"
type = "csv-output"
file = "ignored.csv"
"#;
fn run(src: &str, step: &str, column: &str) -> Answer {
    let pipeline = pipeline::parse_text(src).pipeline.expect("valid pipeline");
    analyze(Request {
        pipeline,
        step: step.into(),
        column: column.into(),
    })
}
#[test]
fn follows_renames_and_sequential_expression_dependencies() {
    let answer = run(PIPELINE, "out", "total");
    assert!(answer.error.is_none(), "{:?}", answer.error);
    let items: Vec<_> = answer
        .nodes
        .iter()
        .map(|n| (n.step.as_str(), n.column.as_str(), n.status))
        .collect();
    assert!(items.contains(&("source", "price", "source")), "{items:?}");
    assert!(
        items.contains(&("source", "quantity", "source")),
        "{items:?}"
    );
    assert!(
        items.contains(&("calculate", "total", "computed")),
        "{items:?}"
    );
    assert!(!items.iter().any(|(_, c, _)| *c == "subtotal"), "{items:?}");
    let label = run(PIPELINE, "out", "label");
    assert_eq!(label.nodes.last().unwrap().status, "computed");
    assert!(label.nodes.last().unwrap().dependencies.is_empty());
    assert_eq!(
        run(PIPELINE, "out", "unit").nodes.last().unwrap().status,
        "missing"
    );
}
#[test]
fn unknown_steps_and_external_sources_are_not_claimed_as_proven() {
    let unknown = PIPELINE.replace(
        "name = \"select\"\ntype = \"select\"\ncolumns = [\"total\", \"label\"]",
        "name = \"select\"\ntype = \"unique\"\ncolumns = [\"total\"]",
    );
    let answer = run(&unknown, "out", "total");
    assert_eq!(answer.nodes.last().unwrap().status, "unknown");
    let source = PIPELINE.replace(
        "type = \"data-grid\"\ncolumns = [\"price\", \"quantity\"]\nrows = [[\"2\", \"3\"]]",
        "type = \"csv-input\"\nfile = \"not-read.csv\"",
    );
    let answer = run(&source, "out", "total");
    assert!(
        answer
            .nodes
            .iter()
            .any(|n| n.step == "source" && n.status == "unverified")
    );
}
#[test]
fn rename_collision_keeps_both_possible_sources() {
    let pipeline = PIPELINE
        .replace(
            "columns = [\"price\", \"quantity\"]",
            "columns = [\"price\", \"unit\", \"quantity\"]",
        )
        .replace("rows = [[\"2\", \"3\"]]", "rows = [[\"2\", \"4\", \"3\"]]");
    let answer = run(&pipeline, "out", "total");
    assert!(
        answer
            .nodes
            .iter()
            .any(|n| n.step == "source" && n.column == "price" && n.status == "source")
    );
    assert!(
        answer
            .nodes
            .iter()
            .any(|n| n.step == "source" && n.column == "unit" && n.status == "source")
    );
}

#[test]
fn multiple_incoming_routes_report_each_possible_origin() {
    let src = r#"
[[steps]]
name='a'
type='data-grid'
columns=['x']
rows=[]
[[steps]]
name='b'
type='data-grid'
columns=['x']
rows=[]
[[steps]]
name='merge'
type='pass'
[[hops]]
from='a'
to='merge'
[[hops]]
from='b'
to='merge'
"#;
    let answer = run(src, "merge", "x");
    assert!(answer.error.is_none(), "{:?}", answer.error);
    assert!(
        answer
            .nodes
            .iter()
            .any(|n| n.step == "a" && n.status == "source")
    );
    assert!(
        answer
            .nodes
            .iter()
            .any(|n| n.step == "b" && n.status == "source")
    );
}

const JOIN: &str = r#"
[[steps]]
name='left'
type='data-grid'
columns=['id', 'Name', 'Name_1']
rows=[]
[[steps]]
name='right'
type='data-grid'
columns=['id', 'name', 'name_1', 'other']
rows=[]
[[steps]]
name='join'
type='join'
left='left'
right='right'
how='cross'
[[hops]]
from='left'
to='join'
[[hops]]
from='right'
to='join'
"#;
#[test]
fn join_traces_collisions_using_engine_naming_rules() {
    for (output, input, column) in [
        ("Name", "left", "Name"),
        ("id_1", "right", "id"),
        ("name_2", "right", "name"),
        ("name_1_1", "right", "name_1"),
        ("other", "right", "other"),
    ] {
        let answer = run(JOIN, "join", output);
        assert!(answer.error.is_none(), "{:?}", answer.error);
        assert_eq!(answer.nodes[0].status, "pass", "{output}");
        assert_eq!(
            answer.nodes[0].dependencies,
            [Key {
                step: input.into(),
                column: column.into()
            }]
        );
        assert!(
            answer
                .nodes
                .iter()
                .any(|n| n.step == input && n.column == column && n.status == "source")
        );
    }
    let executable = format!(
        "{JOIN}\n[[steps]]\nname='out'\ntype='csv-output'\nfile='unused.csv'\n[[hops]]\nfrom='join'\nto='out'\n"
    );
    let definition = hoppin_engine::definition::parse(&executable).unwrap();
    let plan = hoppin_engine::runner::plan(&definition, &Default::default()).unwrap();
    let index = plan
        .steps
        .iter()
        .position(|step| step.name == "join")
        .unwrap();
    let actual: Vec<String> = plan.schemas[index].names().map(str::to_owned).collect();
    let inferred = known_schema(&definition, "join", &mut HashSet::new(), &mut 0).unwrap();
    assert_eq!(inferred, actual);
    assert_eq!(
        run(JOIN, "join", "does-not-exist").nodes[0].status,
        "missing"
    );
    let external = JOIN.replace(
        "type='data-grid'\ncolumns=['id', 'Name', 'Name_1']\nrows=[]",
        "type='csv-input'\nfile='never-read.csv'",
    );
    assert_eq!(run(&external, "join", "name_2").nodes[0].status, "unknown");
}

#[test]
fn inferred_join_schema_agrees_with_engine_after_transforms() {
    let src = r#"
[[steps]]
name='source'
type='data-grid'
columns=['a','b']
rows=[]
[[steps]]
name='rename'
type='rename'
columns={a='item'}
[[steps]]
name='calc'
type='calc'
columns={total='item'}
[[steps]]
name='drop'
type='remove'
columns=['b']
[[steps]]
name='other'
type='data-grid'
columns=['item']
rows=[]
[[steps]]
name='join'
type='join'
left='drop'
right='other'
how='cross'
[[steps]]
name='out'
type='csv-output'
file='unused.csv'
[[hops]]
from='source'
to='rename'
[[hops]]
from='rename'
to='calc'
[[hops]]
from='calc'
to='drop'
[[hops]]
from='drop'
to='join'
[[hops]]
from='other'
to='join'
[[hops]]
from='join'
to='out'
"#;
    let def = hoppin_engine::definition::parse(src).unwrap();
    let plan = hoppin_engine::runner::plan(&def, &Default::default()).unwrap();
    let index = plan.steps.iter().position(|s| s.name == "join").unwrap();
    let actual: Vec<String> = plan.schemas[index].names().map(str::to_owned).collect();
    assert_eq!(
        known_schema(&def, "join", &mut HashSet::new(), &mut 0).unwrap(),
        actual
    );
    assert_eq!(actual, ["item", "total", "item_1"]);
    let answer = run(src, "out", "total");
    assert!(
        answer
            .nodes
            .iter()
            .any(|n| n.step == "source" && n.column == "a" && n.status == "source")
    );
}

#[test]
fn lookup_traces_mapped_values_and_main_input_separately() {
    let src = r#"
[[steps]]
name='main'
type='data-grid'
columns=['id','amount']
rows=[]
[[steps]]
name='table'
type='data-grid'
columns=['id','description']
rows=[]
[[steps]]
name='lookup'
type='lookup'
from='table'
keys=['id']
values={description='label'}
defaults={label='unknown'}
[[hops]]
from='main'
to='lookup'
[[hops]]
from='table'
to='lookup'
"#;
    let label = run(src, "lookup", "label");
    assert!(label.error.is_none(), "{:?}", label.error);
    assert_eq!(label.nodes[0].status, "lookup");
    assert_eq!(
        label.nodes[0].dependencies,
        [
            Key {
                step: "table".into(),
                column: "description".into()
            },
            Key {
                step: "table".into(),
                column: "id".into()
            },
            Key {
                step: "main".into(),
                column: "id".into()
            }
        ]
    );
    let amount = run(src, "lookup", "amount");
    assert_eq!(
        amount.nodes[0].dependencies,
        [Key {
            step: "main".into(),
            column: "amount".into()
        }]
    );
    assert!(amount.nodes.iter().all(|n| n.step != "table"));
}

#[test]
fn large_graph_reports_truncation() {
    let mut src =
        String::from("[[steps]]\nname='source'\ntype='data-grid'\ncolumns=['x']\nrows=[]\n");
    for i in 0..300 {
        src.push_str(&format!("[[steps]]\nname='s{i}'\ntype='pass'\n"));
    }
    let definition = hoppin_engine::definition::parse(&src).unwrap();
    let mut nodes = Vec::new();
    let mut seen = HashSet::new();
    let mut truncated = false;
    visit(
        &definition,
        Key {
            step: "s299".into(),
            column: "x".into(),
        },
        &mut seen,
        &mut nodes,
        &mut truncated,
    );
    assert!(truncated);
    assert_eq!(nodes.len(), 256);
}

#[test]
fn expression_dependencies_are_bounded() {
    let columns: Vec<_> = (0..5000)
        .map(|i| {
            (
                format!("v{i}"),
                if i == 0 {
                    "input".into()
                } else {
                    format!("v{} + v{}", i - 1, i - 1)
                },
            )
        })
        .collect();
    assert!(calc_inputs(&columns, "v4999", columns.len(), &mut Vec::new()).is_err());
}

#[test]
fn temporal_lookup_tracks_time_version_and_matching_metadata() {
    let src = r#"
[[steps]]
name='sales'
type='data-grid'
columns=['id','date']
rows=[]
[[steps]]
name='master'
type='data-grid'
columns=['id','price','start','end','version']
rows=[]
[[steps]]
name='lookup'
type='lookup'
from='master'
keys=['id']
values=['price']
as-of='date'
valid-from='start'
valid-to='end'
version-column='version'
reference-version='v1'
match-count='n'
[[hops]]
from='sales'
to='lookup'
[[hops]]
from='master'
to='lookup'
"#;
    for output in ["price", "n"] {
        let answer = run(src, "lookup", output);
        assert!(answer.error.is_none());
        let deps = &answer.nodes[0].dependencies;
        for (step, col) in [
            ("sales", "id"),
            ("sales", "date"),
            ("master", "id"),
            ("master", "start"),
            ("master", "end"),
            ("master", "version"),
        ] {
            assert!(
                deps.contains(&Key {
                    step: step.into(),
                    column: col.into()
                }),
                "{deps:?}"
            );
        }
    }
}
#[test]
fn quality_report_and_unit_conversion_trace_their_input_columns() {
    let src = r#"
[[steps]]
name='source'
type='data-grid'
columns=['amount','limit']
rows=[]
[[steps]]
name='gate'
type='quality-gate'
rules=[{name='within limit',metric='failure-rate',condition='amount <= limit',max='0'}]
[[steps]]
name='units'
type='unit-convert'
column='amount'
into='meters'
from='cm'
to='m'
"#;
    let answer = run(src, "gate", "quality_report");
    assert_eq!(answer.nodes[0].status, "computed");
    assert_eq!(answer.nodes[0].dependencies.len(), 2);
    let answer = run(src, "units", "meters");
    assert!(
        answer
            .nodes
            .iter()
            .any(|n| n.step == "source" && n.column == "amount")
    );
}

#[test]
fn candidate_clusters_trace_comparison_and_blocking_columns() {
    let src = r#"
[[steps]]
name='source'
type='data-grid'
columns=['name','region','other']
rows=[]
[[steps]]
name='groups'
type='fuzzy-cluster'
columns=['name']
block-by=['region']
cluster-column='candidate_id'
size-column='candidate_size'
key-column='representative'
"#;
    for column in ["candidate_id", "candidate_size", "representative"] {
        let answer = run(src, "groups", column);
        assert!(answer.error.is_none());
        assert_eq!(answer.nodes[0].status, "computed");
        for input in ["name", "region"] {
            assert!(
                answer
                    .nodes
                    .iter()
                    .any(|n| n.step == "source" && n.column == input)
            );
        }
        assert!(!answer.nodes.iter().any(|n| n.column == "other"));
    }
}
#[test]
fn fuzzy_lookup_records_both_sides_of_mapped_blocking_keys() {
    let src = r#"
[[steps]]
name='events'
type='data-grid'
columns=['name','country']
rows=[]
[[steps]]
name='master'
type='data-grid'
columns=['name','region','value']
rows=[]
[[steps]]
name='match'
type='lookup'
from='master'
keys=['name']
values=['value']
fuzzy-threshold=0.8
block-by={country='region'}
match-score='score'
[[hops]]
from='events'
to='match'
[[hops]]
from='master'
to='match'
"#;
    for column in ["value", "score"] {
        let answer = run(src, "match", column);
        assert!(answer.error.is_none());
        for (step, column) in [("events", "country"), ("master", "region")] {
            assert!(
                answer
                    .nodes
                    .iter()
                    .any(|n| n.step == step && n.column == column)
            );
        }
    }
}
#[test]
fn pinned_reference_columns_remain_unverified_definition_sources() {
    let src = format!(
        "[[steps]]\nname='master'\ntype='reference-input'\nfile='not-read.hoppin-ref'\nreference='Prices'\nversion='v1'\nsha256='{}'\ncolumns=[{{name='code',type='string'}},{{name='price',type='decimal(12,2)'}}]\n[[steps]]\nname='orders'\ntype='data-grid'\ncolumns=['code']\nrows=[]\n[[steps]]\nname='lookup'\ntype='lookup'\nfrom='master'\nkeys=['code']\nvalues=['price']\n[[steps]]\nname='out'\ntype='csv-output'\nfile='out.csv'\n[[hops]]\nfrom='master'\nto='lookup'\n[[hops]]\nfrom='orders'\nto='lookup'\n[[hops]]\nfrom='lookup'\nto='out'",
        "0".repeat(64)
    );
    let a = run(&src, "out", "price");
    assert!(a.error.is_none(), "{:?}", a.error);
    assert!(
        a.nodes
            .iter()
            .any(|n| n.step == "master" && n.column == "price" && n.status == "unverified")
    );
}
#[test]
fn an_exact_budget_graph_is_not_truncated_by_a_repeated_dependency() {
    use std::fmt::Write;
    let mut src =
        "[[steps]]\nname='source'\ntype='data-grid'\ncolumns=['x']\nrows=[]\n".to_string();
    for i in 0..254 {
        writeln!(src, "[[steps]]\nname='pass{i}'\ntype='pass'").unwrap();
    }
    src.push_str("[[steps]]\nname='merge'\ntype='pass'\n[[hops]]\nfrom='source'\nto='pass0'\n");
    for i in 1..254 {
        writeln!(src, "[[hops]]\nfrom='pass{}'\nto='pass{i}'", i - 1).unwrap();
    }
    src.push_str("[[hops]]\nfrom='pass253'\nto='merge'\n[[hops]]\nfrom='source'\nto='merge'\n");
    let a = run(&src, "merge", "x");
    assert!(a.error.is_none(), "{:?}", a.error);
    assert_eq!(a.nodes.len(), 256);
    assert!(!a.truncated);
}
#[test]
fn ancestor_metadata_traces_id_and_parent_with_custom_names() {
    let src = "[[steps]]\nname='nodes'\ntype='data-grid'\ncolumns=['id','parent']\nrows=[]\n[[steps]]\nname='h'\ntype='hierarchy'\nid='id'\nparent='parent'\nmode='ancestors'\nancestor-column='ancestor'\ndistance-column='distance'\n[[steps]]\nname='out'\ntype='csv-output'\nfile='out.csv'";
    for column in ["ancestor", "distance"] {
        let a = run(src, "out", column);
        assert!(a.error.is_none());
        for source in ["id", "parent"] {
            assert!(
                a.nodes
                    .iter()
                    .any(|n| n.step == "nodes" && n.column == source)
            );
        }
        assert!(
            a.nodes
                .iter()
                .any(|n| n.step == "h" && n.status == "computed")
        );
    }
}
#[test]
fn follows_columns_through_own_functions() {
    let src = PIPELINE.replace("unit * quantity", "times(unit, quantity)");
    let src = format!("[functions]\n\"times(a, b)\" = \"a * b\"\n{src}");
    let answer = run(&src, "calculate", "subtotal");
    assert!(answer.error.is_none(), "{:?}", answer.error);
    let columns: Vec<_> = answer.nodes[0]
        .dependencies
        .iter()
        .map(|d| d.column.as_str())
        .collect();
    assert_eq!(columns, ["unit", "quantity"]);
}
