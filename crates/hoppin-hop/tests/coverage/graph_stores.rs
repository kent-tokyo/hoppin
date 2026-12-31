//! Hop's Neo4j, MongoDB and LDAP transforms and the Neo4j actions.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use hoppin_hop::import::convert;
use hoppin_hop::model::HopFile;
use hoppin_hop::project::Project;
use hoppin_hop::{import::Imported, import_wf};

fn project() -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "hoppin-graph-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let write = |folder: &str, file: &str, text: &str| {
        let folder = dir.join("metadata").join(folder);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join(format!("{file}.json")), text).unwrap();
    };
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("project-config.json"), "{}").unwrap();
    write(
        "neo4j-connection",
        "neo",
        r#"{"name":"neo","server":"h","databaseName":"d","username":"u","password":"plain","manualUrls":["x"]}"#,
    );
    write(
        "neo4j-connection",
        "secure",
        r#"{"name":"secure","server":"h","usingEncryption":true,"username":"u","password":"${PW}"}"#,
    );
    for (name, body) in [
        ("mem", r#""MEMGRAPH":{"server":"h","usingEncryption":true}"#),
        (
            "falkor",
            r#""FALKORDB":{"hostname":"h","usingTls":true,"graphName":"g","port":7}"#,
        ),
        (
            "age",
            r#""AGE":{"hostname":"h","graphName":"g","creatingGraph":true}"#,
        ),
        ("nograph", r#""FALKORDB":{"hostname":"h"}"#),
        ("other", r#""JANUS":{}"#),
    ] {
        write(
            "graph-database-connection",
            name,
            &format!(r#"{{"name":"{name}","graphDatabase":{{{body}}}}}"#),
        );
    }
    for (name, body) in [
        (
            "mg",
            r#""hostname":"h","port":"27017","authenticationUser":"u","authenticationPassword":"p","dbName":"d","usingSslSocketFactory":true,"readPreference":"nearest","connectionString":"x""#,
        ),
        ("srv", r#""hostname":"h","connectionType":"SRV""#),
        ("nohost", r#""port":"1""#),
        (
            "x509",
            r#""hostname":"h","authenticationMechanism":"MONGODB_X509""#,
        ),
    ] {
        write(
            "mongodb-connection",
            name,
            &format!(r#"{{"name":"{name}",{body}}}"#),
        );
    }
    write(
        "neo4j-graph-model",
        "model",
        r#"{"name":"model",
        "nodes":[
          {"name":"Person","labels":["Person","Human"],"properties":[
            {"name":"id","type":"Integer","primary":true},{"name":"born","type":"Date"},
            {"name":"v","type":"Vector"},{"name":"p","type":"Point"}]},
          {"name":"City","labels":["City"],"properties":[{"name":"name","type":"String","primary":true}]},
          {"name":"Bare","labels":[],"properties":[{"name":"id","type":"String","primary":true}]}],
        "relationships":[{"name":"LIVES","label":"LIVES_IN","nodeSource":"Person","nodeTarget":"City",
          "properties":[{"name":"since","type":"Integer"}]}]}"#,
    );
    dir
}

/// `gen -> act`; without `fed`, `act` stands alone.
fn import(type_id: &str, body: &str, fed: bool) -> Result<Imported, String> {
    let dir = project();
    let (source, hop) = if fed {
        (
            "<transform><name>gen</name><type>RowGenerator</type><limit>1</limit><fields><field><name>a</name><type>String</type><nullif>x</nullif></field></fields></transform>",
            "<order><hop><from>gen</from><to>act</to><enabled>Y</enabled></hop></order>",
        )
    } else {
        ("", "<order/>")
    };
    let xml = format!(
        "<pipeline><info><name>p</name></info>{source}<transform><name>act</name><type>{type_id}</type>{body}</transform>{hop}</pipeline>"
    );
    let file = HopFile::parse(xml.as_bytes()).unwrap();
    let out = convert(&file, &Project::find(&dir), &dir, &[]);
    let _ = std::fs::remove_dir_all(&dir);
    out
}

fn ok(type_id: &str, body: &str, fed: bool, text: &[&str], notes: &[&str]) {
    let out = import(type_id, body, fed).unwrap_or_else(|e| panic!("{type_id}: {e}\n{body}"));
    let written = out.definition.to_toml();
    for part in text {
        assert!(written.contains(part), "no {part:?} in\n{written}");
    }
    for part in notes {
        assert!(
            out.notes.iter().any(|n| n.contains(part)),
            "no note {part:?} in {:?}",
            out.notes
        );
    }
}

fn refused(type_id: &str, body: &str, fed: bool, part: &str) {
    let e = match import(type_id, body, fed) {
        Ok(out) => panic!("{type_id} was converted: {}", out.definition.to_toml()),
        Err(e) => e,
    };
    assert!(e.contains(part), "expected {part:?} in {e}");
}

/// `<k>v</k>` for each pair.
fn t(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("<{k}>{v}</{k}>"))
        .collect()
}

fn wrap(tag: &str, inner: &str) -> String {
    format!("<{tag}>{inner}</{tag}>")
}

#[test]
fn neo4j_connections_of_every_kind() {
    let cypher = |c: &str| t(&[("connection", c), ("cypher", "RETURN 1")]);
    for (connection, url_param, note) in [
        ("neo", "NEO4J_NEO", "password is not written"),
        ("secure", "NEO4J_SECURE", "HTTP port (7473)"),
        ("mem", "MEMGRAPH_MEM", ""),
        ("falkor", "FALKORDB_FALKOR", ""),
        ("age", "AGE_AGE", ""),
        ("gone", "NEO4J_GONE", "was not found"),
    ] {
        let notes: &[&str] = if note.is_empty() { &[] } else { &[note] };
        ok(
            "Neo4jCypherOutput",
            &cypher(connection),
            true,
            &[url_param],
            notes,
        );
    }
    refused(
        "Neo4jCypherOutput",
        &cypher("nograph"),
        true,
        "names no graph",
    );
    refused("Neo4jCypherOutput", &cypher("other"), true, "is JANUS");
}

#[test]
fn neo4j_cypher() {
    let mapping = |ty: &str, name: &str| {
        wrap(
            "mapping",
            &t(&[("parameter", name), ("field", "a"), ("type", ty)]),
        )
    };
    let body = format!(
        "{}{}{}",
        t(&[
            ("connection", "neo"),
            ("cypher", "RETURN $s"),
            ("batch_size", "5")
        ]),
        wrap(
            "mappings",
            &(mapping("String", "s") + &mapping("Date", "d"))
        ),
        wrap(
            "returns",
            &(wrap("return", &t(&[("name", "n"), ("type", "BigNumber")]))
                + &wrap("return", &t(&[("name", "m"), ("source_type", "Node")])))
        ),
    );
    // No input rows: the statement runs once.
    ok(
        "Neo4jCypherOutput",
        &body,
        false,
        &["act (start)", "neo4j-cypher"],
        &[
            "datetime($d)",
            "can differ from Hop's",
            "committed on its own",
        ],
    );
    ok(
        "Neo4jCypherOutput",
        &t(&[
            ("connection", "neo"),
            ("cypher", "x"),
            ("unwind", "Y"),
            ("unwind_map", "rows"),
            ("batch_size", "9"),
        ]),
        true,
        &["unwind"],
        &[],
    );
    ok(
        "Neo4jCypherOutput",
        &t(&[
            ("connection", "neo"),
            ("cypher_from_field", "Y"),
            ("cypher_field", "a"),
        ]),
        true,
        &["query-column"],
        &[],
    );
    for (body, part) in [
        (t(&[("returning_graph", "Y")]), "graph value"),
        (t(&[]), "no Neo4j connection"),
        (t(&[("connection", "neo")]), "no Cypher statement"),
        (
            t(&[("connection", "neo"), ("cypher_from_field", "Y")]),
            "no field with the Cypher",
        ),
        (
            t(&[("connection", "neo"), ("cypher", "x"), ("unwind", "Y")]),
            "without a map name",
        ),
        (
            t(&[
                ("connection", "neo"),
                ("cypher_from_field", "Y"),
                ("cypher_field", "a"),
                ("unwind", "Y"),
            ]),
            "from a field is not supported",
        ),
        (
            t(&[
                ("connection", "neo"),
                ("cypher", "x"),
                ("unwind", "Y"),
                ("unwind_map", "r"),
                ("batch_size", "z"),
            ]),
            "is not a number",
        ),
    ] {
        refused("Neo4jCypherOutput", &body, true, part);
    }
}

#[test]
fn neo4j_cypher_builder() {
    let op = |kind: &str, inner: &str| wrap("operation", &(t(&[("operationType", kind)]) + inner));
    let node = t(&[("alias", "n"), ("labels", "A")])
        + &wrap("keys", &t(&[("name", "id"), ("parameter", "p")]))
        + &wrap("properties", &t(&[("name", "x"), ("parameter", "p")]));
    let edge = t(&[
        ("sourceAlias", "n"),
        ("edgeAlias", "e"),
        ("edgeLabel", "L"),
        ("targetAlias", "n"),
    ]);
    let operations = [
        op("MATCH", &node),
        op("MERGE", &node),
        op("CREATE", &t(&[("alias", "c")])),
        op(
            "SET",
            &wrap(
                "properties",
                &t(&[("alias", "n"), ("name", "y"), ("expression", "1")]),
            ),
        ),
        op("DELETE", &t(&[("alias", "c"), ("detach", "Y")])),
        op("EDGE_MERGE", &edge),
        op(
            "RETURN",
            &(wrap(
                "returnValues",
                &t(&[("alias", "n"), ("property", "x"), ("hopType", "BigNumber")]),
            ) + &wrap(
                "returnValues",
                &t(&[("expression", "count(*)"), ("rename", "c")]),
            ) + &wrap(
                "returnValues",
                &t(&[("expression", "1"), ("parameter", "p"), ("rename", "q")]),
            )),
        ),
        op(
            "ORDER_BY",
            &(wrap(
                "properties",
                &t(&[("alias", "n"), ("name", "x"), ("descending", "Y")]),
            ) + &wrap("properties", &t(&[("expression", "n.y")]))),
        ),
    ]
    .concat();
    let parameters = wrap(
        "parameters",
        &(wrap(
            "parameter",
            &t(&[
                ("name", "p"),
                ("inputFieldName", "a"),
                ("neoType", "Integer"),
            ]),
        ) + &wrap(
            "parameter",
            &t(&[("name", "d"), ("inputFieldName", "a"), ("neoType", "Date")]),
        )),
    );
    let body = t(&[
        ("connectionName", "neo"),
        ("unwindAlias", "row"),
        ("batchSize", "3"),
    ]) + &wrap("operations", &operations)
        + &parameters;
    ok(
        "Neo4jCypherBuilder",
        &body,
        true,
        &[
            "UNWIND $rows AS row",
            "DETACH DELETE c",
            "ORDER BY n.x DESC, n.y",
        ],
        &["only the returned values", "sent as text or number"],
    );
    ok(
        "Neo4jCypherBuilder",
        &(t(&[("connectionName", "neo")]) + &wrap("operations", &op("MATCH", &node))),
        true,
        &["MATCH (n:A {id:$p})"],
        &["committed on its own"],
    );
    let with = |ops: String| t(&[("connectionName", "neo")]) + &wrap("operations", &ops);
    for (body, part) in [
        (t(&[]), "no Neo4j connection"),
        (with(String::new()), "no operations"),
        (with(op("UNION", "")), "UNION operation is not supported"),
        (with(op("DELETE", "")), "without its alias"),
        (with(wrap("operation", "")), "without a type"),
        (
            with(op("MATCH", &(t(&[("alias", "n")]) + &wrap("keys", "")))),
            "a key without a name",
        ),
        (
            with(op("SET", &wrap("properties", &t(&[("name", "y")])))),
            "without an alias",
        ),
        (
            with(op(
                "RETURN",
                &wrap("returnValues", &t(&[("expression", "1")])),
            )),
            "rename",
        ),
    ] {
        refused("Neo4jCypherBuilder", &body, true, part);
    }
}

#[test]
fn neo4j_output() {
    let property = |name: &str, ty: &str, primary: &str| {
        wrap(
            "property",
            &t(&[
                ("value", "a"),
                ("name", name),
                ("type", ty),
                ("primary", primary),
            ]),
        )
    };
    let node = |tag: &str, properties: &str| {
        wrap(
            tag,
            &(wrap("labels", "<label>a</label><value>L</value>") + &wrap("properties", properties)),
        )
    };
    let all = [
        ("id", "Integer", "Y"),
        ("tags", "Array", "N"),
        ("v", "Vector", "N"),
        ("d", "Date", "N"),
    ]
    .map(|(n, ty, p)| property(n, ty, p))
    .concat();
    let body = t(&[
        ("connection", "neo"),
        ("relationship", "a"),
        ("relationship_value", "R"),
        ("array_separator", "\\|"),
        ("create_indexes", "Y"),
        ("batch_size", "10"),
    ]) + &node("from", &all)
        + &node("to", &property("id", "String", "Y"))
        + &wrap(
            "relprops",
            &wrap("relprop", &t(&[("value", "a"), ("name", "since")])),
        );
    ok(
        "Neo4JOutput",
        &body,
        true,
        &["UNWIND $props AS pr", "MERGE (f)-[r:", "list:|"],
        &[
            "Hop used the label L",
            "Hop used the type R",
            "indexes on the primary",
            "stored as text",
        ],
    );
    let fixed = |tag: &str| {
        wrap(
            tag,
            &(wrap("labels", "<value>L</value>")
                + &wrap("properties", &property("id", "String", "Y"))),
        )
    };
    ok(
        "Neo4JOutput",
        &(t(&[
            ("connection", "neo"),
            ("use_create", "Y"),
            ("relationship_value", "R"),
            ("read_only_from_node", "N"),
        ]) + &fixed("from")
            + &fixed("to")),
        true,
        &["CREATE (f:`L`", "CREATE (f)-[r:`R`]->(t)"],
        &[],
    );
    let one = fixed("from");
    for (body, part) in [
        (t(&[("returning_graph", "Y")]), "graph value"),
        (t(&[]), "no Neo4j connection"),
        (t(&[("connection", "neo")]), "no node has a label"),
        (
            t(&[("connection", "neo"), ("relationship_value", "R")]) + &one,
            "needs both nodes",
        ),
        (
            t(&[("connection", "neo"), ("relationship_value", "R")])
                + &node("from", &property("x", "String", "N")),
            "needs a primary property",
        ),
        (
            t(&[("connection", "neo"), ("array_enclosure", "\"")])
                + &node("from", &property("x", "Array", "Y")),
            "enclosure",
        ),
        (
            t(&[("connection", "neo"), ("batch_size", "x")]) + &one,
            "is not a number",
        ),
        // AGE has one label per node and no FOREACH.
        (
            t(&[("connection", "age")])
                + &wrap(
                    "from",
                    &(wrap("labels", "<value>L</value><value>M</value>")
                        + &wrap("properties", &property("id", "String", "Y"))),
                ),
            "Apache AGE",
        ),
    ] {
        refused("Neo4JOutput", &body, true, part);
    }
}

#[test]
fn neo4j_graph_output() {
    let mapping = |ty: &str, target: &str, property: &str, hint: &str| {
        wrap(
            "mapping",
            &t(&[
                ("source_field", "a"),
                ("target_type", ty),
                ("target_name", target),
                ("target_property", property),
                ("target_hint", hint),
            ]),
        )
    };
    let node_mapping = |node: &str, kind: &str| {
        wrap(
            "node_mapping",
            &t(&[
                ("node_name", node),
                ("node_mapping_type", kind),
                ("field_name", "a"),
                ("field_value", "x'"),
                ("target_label", "Extra"),
            ]),
        )
    };
    let relationship_mapping = |kind: &str| {
        wrap(
            "relationship_mapping",
            &t(&[
                ("relationship_mapping_type", kind),
                ("relationship_name", "LIVES"),
                ("source_node", "Person"),
                ("target_node", "City"),
                ("field_name", "a"),
                ("field_value", "y"),
            ]),
        )
    };
    let base = t(&[("connection", "neo"), ("model", "model")]);
    let maps = |list: Vec<String>| wrap("mappings", &list.concat());
    let person = || mapping("Node", "Person", "id", "None");
    let city = || mapping("Node", "City", "name", "None");
    let body = base.clone()
        + &t(&[("create_indexes", "Y"), ("validate_against_model", "Y")])
        + &maps(vec![
            person(),
            mapping("Node", "Person", "born", "None"),
            mapping("Node", "Person", "v", "None"),
            city(),
            mapping("Relationship", "LIVES", "since", "None"),
        ])
        + &wrap(
            "node_mappings",
            &(node_mapping("Person", "first")
                + &node_mapping("Person", "add-label")
                + &node_mapping("City", "using-value")),
        )
        + &wrap(
            "relationship_mappings",
            &relationship_mapping("using-value"),
        );
    ok(
        "Neo4jGraphOutput",
        &body,
        true,
        &["MERGE (n0:", "FOREACH", "LIVES_IN", "label of City"],
        &[
            "stored as text",
            "not validated",
            "stops the run",
            "indexes",
        ],
    );
    for kind in ["all", "no-relationship"] {
        ok(
            "Neo4jGraphOutput",
            &(base.clone()
                + &maps(vec![person(), city()])
                + &wrap("relationship_mappings", &relationship_mapping(kind))),
            false,
            &["MERGE (n0:"],
            &[],
        );
    }
    ok(
        "Neo4jGraphOutput",
        &(base.clone() + &maps(vec![person()])),
        true,
        &["WHERE"],
        &[],
    );
    for (body, part) in [
        (t(&[("returning_graph", "Y")]), "graph value"),
        (t(&[]), "no Neo4j connection"),
        (t(&[("connection", "neo")]), "no graph model"),
        (
            t(&[("connection", "neo"), ("model", "none")]),
            "was not found",
        ),
        (base.clone(), "no field is mapped"),
        (
            base.clone() + &maps(vec![mapping("Node", "Nope", "id", "None")]),
            "is not in graph model",
        ),
        (
            base.clone() + &maps(vec![mapping("Node", "Person", "nope", "None")]),
            "has no property",
        ),
        (
            base.clone() + &maps(vec![mapping("Node", "Person", "p", "None")]),
            "Point properties",
        ),
        (
            base.clone() + &maps(vec![mapping("Node", "Person", "born", "None")]),
            "no primary property mapped",
        ),
        (
            base.clone() + &maps(vec![mapping("Node", "Bare", "id", "None")]),
            "no label to match",
        ),
        (
            base.clone()
                + &maps(vec![person()])
                + &wrap("node_mappings", &node_mapping("Person", "from-field")),
            "picks the labels",
        ),
        (
            base.clone() + &t(&[("batch_size", "x")]) + &maps(vec![person()]),
            "is not a number",
        ),
    ] {
        refused("Neo4jGraphOutput", &body, true, part);
    }
}

fn action(connection: &str, type_id: &str, body: &str) -> Result<String, String> {
    let dir = project();
    let xml = format!(
        "<workflow><name>w</name><actions><action><name>Start</name><type>SPECIAL</type></action>\
         <action><name>act</name><type>{type_id}</type><connection>{connection}</connection>{body}</action></actions>\
         <hops><hop><from>Start</from><to>act</to><unconditional>Y</unconditional></hop></hops></workflow>"
    );
    let file = HopFile::parse(xml.as_bytes()).unwrap();
    let out = import_wf::convert(&file, &Project::find(&dir), &dir, &[]);
    let _ = std::fs::remove_dir_all(&dir);
    out.map(|w| w.definition.to_toml())
}

#[test]
fn neo4j_index_and_constraint_actions() {
    let update = |pairs: &[(&str, &str)]| wrap("updates", &wrap("update", &t(pairs)));
    let index = [
        ("object_name", "A"),
        ("object_properties", "x, y"),
        ("index_name", "i"),
    ];
    let vector = |extra: &[(&str, &str)]| {
        let mut all = vec![
            ("index_type", "VECTOR"),
            ("object_name", "A"),
            ("object_properties", "x"),
            ("index_name", "i"),
            ("vector_dimensions", "3"),
        ];
        all.extend_from_slice(extra);
        update(&all)
    };
    let one = |extra: &[(&str, &str)]| {
        let mut all = vec![
            ("object_name", "A"),
            ("object_properties", "x"),
            ("index_name", "c"),
        ];
        all.extend_from_slice(extra);
        update(&all)
    };
    for (connection, type_id, body, expected) in [
        (
            "neo",
            "NEO4J_INDEX",
            update(&index),
            "CREATE INDEX `i` IF NOT EXISTS",
        ),
        (
            "neo",
            "NEO4J_INDEX",
            one(&[("update_type", "DROP")]),
            "DROP INDEX `c`",
        ),
        ("neo", "NEO4J_INDEX", vector(&[]), "CREATE VECTOR INDEX"),
        ("neo", "NEO4J_CONSTRAINT", one(&[]), "IS UNIQUE"),
        (
            "neo",
            "NEO4J_CONSTRAINT",
            one(&[("constraint_type", "NOT_NULL")]),
            "IS NOT NULL",
        ),
        (
            "neo",
            "NEO4J_CONSTRAINT",
            one(&[("constraint_type", "NODE_KEY")]),
            "IS NODE KEY",
        ),
        ("neo", "NEO4J_CONSTRAINT", update(&index), "IS UNIQUE"),
        ("mem", "NEO4J_INDEX", one(&[]), "CREATE INDEX ON :`A`"),
        (
            "mem",
            "NEO4J_INDEX",
            one(&[("object_type", "RELATIONSHIP")]),
            "EDGE INDEX",
        ),
        (
            "mem",
            "NEO4J_INDEX",
            vector(&[("vector_similarity", "EUCLIDEAN")]),
            "l2sq",
        ),
        (
            "mem",
            "NEO4J_INDEX",
            vector(&[("update_type", "DROP")]),
            "DROP VECTOR INDEX",
        ),
        ("mem", "NEO4J_CONSTRAINT", one(&[]), "ASSERT"),
        (
            "mem",
            "NEO4J_CONSTRAINT",
            one(&[("constraint_type", "NOT_NULL")]),
            "EXISTS",
        ),
        ("falkor", "NEO4J_INDEX", one(&[]), "CREATE INDEX FOR"),
        ("falkor", "NEO4J_INDEX", vector(&[]), "similarityFunction"),
        (
            "falkor",
            "NEO4J_INDEX",
            vector(&[("update_type", "DROP")]),
            "DROP VECTOR INDEX FOR",
        ),
        (
            "neo",
            "NEO4J_CYPHER_SCRIPT",
            t(&[("script", "RETURN 1"), ("replace_variables", "Y")]),
            "RETURN 1",
        ),
    ] {
        let out = action(connection, type_id, &body).unwrap_or_else(|e| panic!("{e}\n{body}"));
        assert!(out.contains(expected), "no {expected:?} in {out}");
    }
    for (connection, type_id, body, part) in [
        (
            "neo",
            "NEO4J_INDEX",
            String::new(),
            "no index or constraint",
        ),
        (
            "neo",
            "NEO4J_INDEX",
            one(&[("update_type", "ALTER")]),
            "ALTER of a index",
        ),
        (
            "neo",
            "NEO4J_INDEX",
            update(&[("update_type", "DROP")]),
            "needs its name",
        ),
        ("neo", "NEO4J_INDEX", update(&[]), "without a label"),
        (
            "neo",
            "NEO4J_INDEX",
            update(&[("object_name", "A")]),
            "without properties",
        ),
        (
            "neo",
            "NEO4J_CONSTRAINT",
            update(&[("object_name", "A"), ("object_properties", "x")]),
            "needs a name",
        ),
        (
            "neo",
            "NEO4J_CONSTRAINT",
            one(&[("constraint_type", "OTHER")]),
            "is not supported",
        ),
        (
            "neo",
            "NEO4J_INDEX",
            update(&[
                ("index_type", "VECTOR"),
                ("object_name", "A"),
                ("object_properties", "x"),
            ]),
            "needs a name and one property",
        ),
        ("age", "NEO4J_INDEX", one(&[]), "cannot be written"),
        (
            "mem",
            "NEO4J_INDEX",
            update(&[
                ("index_type", "VECTOR"),
                ("object_name", "A"),
                ("object_properties", "x"),
            ]),
            "needs a name",
        ),
    ] {
        let e = action(connection, type_id, &body).expect_err(part);
        assert!(e.contains(part), "expected {part:?} in {e}");
    }
}

#[test]
fn mongodb() {
    let field = |pairs: &[(&str, &str)]| wrap("mongo_field", &t(pairs));
    let input =
        |connection: &str, rest: &str| t(&[("connection", connection), ("collection", "c")]) + rest;
    let columns = wrap(
        "mongo_fields",
        &(field(&[("field_name", "s"), ("field_path", "$.s")])
            + &field(&[
                ("field_name", "n"),
                ("field_path", "$.n"),
                ("field_type", "Integer"),
            ])),
    );
    ok(
        "MongoDbInput",
        &input("mg", &columns),
        false,
        &["mongodb-input", "tls=true", "cast", "${MONGODB_PASSWORD}"],
        &[
            "password is not written",
            "read preference",
            "connection string",
        ],
    );
    ok(
        "MongoDbInput",
        &input("srv", &t(&[("output_json", "Y")])),
        false,
        &["mongodb+srv://h"],
        &[],
    );
    ok(
        "MongoDbInput",
        &input("gone", &columns),
        false,
        &["${MONGODB_URL}"],
        &["was not found"],
    );
    for (body, part) in [
        (t(&[("execute_for_each_row", "Y")]), "for each row"),
        (t(&[]), "no MongoDB connection"),
        (t(&[("connection", "mg")]), "no collection"),
        (input("nohost", ""), "no host name"),
        (input("x509", ""), "password login"),
        (input("srv", ""), "no field is listed"),
        (
            input(
                "srv",
                &wrap(
                    "mongo_fields",
                    &field(&[("field_name", "a"), ("field_path", "$.a[*]")]),
                ),
            ),
            "per array element",
        ),
        (
            input(
                "srv",
                &wrap(
                    "mongo_fields",
                    &field(&[
                        ("field_name", "a"),
                        ("field_path", "$.a"),
                        ("field_type", "Nope"),
                    ]),
                ),
            ),
            "is a Nope",
        ),
        (
            input(
                "srv",
                &(columns.clone() + &t(&[("json_query", "{\"a\":\"?{a}\"}")])),
            ),
            "from fields of each row",
        ),
    ] {
        refused("MongoDbInput", &body, false, part);
    }

    let output = |rest: &str| t(&[("connection", "srv"), ("mongo_collection", "c")]) + rest;
    let fields = wrap(
        "mongo_fields",
        &(field(&[
            ("incoming_field_name", "a"),
            ("use_incoming_field_name_as_mongo_field_name", "Y"),
            ("mongo_doc_path", "p"),
            ("update_match_field", "Y"),
        ]) + &field(&[
            ("incoming_field_name", "a"),
            ("mongo_doc_path", "q"),
            ("modifier_update_operation", "$set"),
            ("modifier_policy", "Insert"),
        ]) + &field(&[
            ("incoming_field_name", "a"),
            ("mongo_doc_path", "r"),
            ("modifier_update_operation", "$inc"),
            ("modifier_policy", "Update"),
        ]) + &field(&[
            ("incoming_field_name", "a"),
            ("mongo_doc_path", "s"),
            ("modifier_update_operation", "N/A"),
        ])),
    );
    ok(
        "MongoDbOutput",
        &output(
            &(t(&[
                ("update", "Y"),
                ("modifier_update", "Y"),
                ("upsert", "Y"),
                ("batch_insert_size", "7"),
            ]) + &fields
                + &wrap("mongo_indexes", "<mongo_index/>")),
        ),
        true,
        &["mongodb-output", "$inc"],
        &["indexes are not created"],
    );
    for (body, fed, part) in [
        (output(""), false, "no rows to write"),
        (output(""), true, "no field is listed"),
        (
            output(&wrap("mongo_fields", &field(&[]))),
            true,
            "without a column",
        ),
        (
            output(
                &(t(&[("update", "Y"), ("modifier_update", "Y")])
                    + &wrap(
                        "mongo_fields",
                        &field(&[
                            ("incoming_field_name", "a"),
                            ("mongo_doc_path", "x[0]"),
                            ("modifier_update_operation", "$set"),
                        ]),
                    )),
            ),
            true,
            "array elements",
        ),
        (
            output(&(t(&[("batch_insert_size", "z")]) + &fields)),
            true,
            "is not a number",
        ),
    ] {
        refused("MongoDbOutput", &body, fed, part);
    }

    let delete = |rest: &str| t(&[("connection", "srv"), ("collection", "c")]) + rest;
    let condition = |pairs: &[(&str, &str)]| wrap("fields", &wrap("field", &t(pairs)));
    ok(
        "MongoDbDelete",
        &delete(&condition(&[("doc_path", "a"), ("incoming_field_1", "a")])),
        true,
        &["mongodb-delete"],
        &[],
    );
    ok(
        "MongoDbDelete",
        &delete(&t(&[("use_json_query", "Y"), ("json_query", "{}")])),
        true,
        &["mongodb-delete"],
        &[],
    );
    for (body, fed, part) in [
        (delete(""), false, "no rows to delete"),
        (delete(""), true, "no condition"),
        (
            delete(&t(&[("use_json_query", "Y")])),
            true,
            "no query is set",
        ),
        (
            delete(&condition(&[("comparator", "like")])),
            true,
            "comparison is not supported",
        ),
        (delete(&condition(&[])), true, "without a path"),
    ] {
        refused("MongoDbDelete", &body, fed, part);
    }
}

#[test]
fn ldap() {
    let field = |pairs: &[(&str, &str)]| wrap("field", &t(pairs));
    let base = |rest: &str| t(&[("host", "h"), ("searchbase", "dc=x")]) + rest;
    let fields = wrap(
        "fields",
        &(field(&[
            ("attribute", "cn"),
            ("name", "n"),
            ("sorted_key", "Y"),
            ("trim_type", "both"),
        ]) + &field(&[("attribute", "age"), ("type", "Integer"), ("format", "#")])
            + &field(&[("attribute", "guid"), ("type", "Binary")])
            + &field(&[("attribute", "sid"), ("attribute_fetch_as", "binary")])),
    );
    ok(
        "LDAPInput",
        &base(
            &(t(&[
                ("protocol", "LDAP SSL"),
                ("port", "636"),
                ("trustAllCertificates", "Y"),
                ("useauthentication", "Y"),
                ("username", "u"),
                ("password", "secret"),
                ("searchScope", "onelevel"),
                ("usepaging", "Y"),
                ("pagesize", "10"),
                ("limit", "5"),
                ("timelimit", "-1"),
                ("multivaluedseparator", "|"),
            ]) + &fields),
        ),
        false,
        &["ldaps://h:636", "${LDAP_PASSWORD}", "cast"],
        &[
            "certificate",
            "password is not written",
            "as a pattern",
            "not asked to sort",
            "is not trimmed",
            "hexadecimal",
            "format is not used",
        ],
    );
    ok(
        "LDAPInput",
        &base(
            &(t(&[
                ("useauthentication", "Y"),
                ("username", "u"),
                ("password", "${PW}"),
                ("searchScope", "object"),
            ]) + &fields),
        ),
        false,
        &["${PW}"],
        &[],
    );
    for (body, part) in [
        (t(&[("dynamicsearch", "Y")]), "from a field"),
        (t(&[("rownum", "Y")]), "row number"),
        (t(&[]), "no LDAP host"),
        (
            base(&t(&[("protocol", "LDAP TLS")])),
            "protocol is not supported",
        ),
        (base(&t(&[("useauthentication", "Y")])), "no LDAP user"),
        (base(""), "no field is listed"),
        (base(&wrap("fields", &field(&[]))), "without an attribute"),
        (
            base(&wrap(
                "fields",
                &field(&[("attribute", "a"), ("repeat", "Y")]),
            )),
            "repeats the value",
        ),
        (
            base(&wrap(
                "fields",
                &field(&[("attribute", "a"), ("type", "Nope")]),
            )),
            "is a Nope",
        ),
        (t(&[("host", "h")]) + &fields, "no search base"),
        (
            base(&(t(&[("searchScope", "x")]) + &fields)),
            "unknown search scope",
        ),
        (
            base(&(t(&[("usepaging", "Y"), ("pagesize", "x")]) + &fields)),
            "not a number",
        ),
    ] {
        refused("LDAPInput", &body, false, part);
    }

    let out = |rest: &str| {
        t(&[
            ("host", "h"),
            ("dnFieldName", "a"),
            ("oldDnFieldName", "a"),
            ("newDnFieldName", "a"),
        ]) + rest
    };
    let attributes = wrap(
        "fields",
        &field(&[("field", "a"), ("name", "cn"), ("update", "Y")]),
    );
    for operation in ["insert", "upsert", "update", "add"] {
        ok(
            "LDAPOutput",
            &out(&(t(&[("operationType", operation)]) + &attributes)),
            true,
            &["ldap-output"],
            &[],
        );
    }
    for operation in ["delete", "rename"] {
        ok(
            "LDAPOutput",
            &out(&t(&[("operationType", operation), ("deleteRDN", "Y")])),
            true,
            &["ldap-output"],
            &[],
        );
    }
    ok(
        "LDAPOutput",
        &out(&(t(&[("operationType", "remove_attribute")]) + &attributes)),
        true,
        &["ldap-output"],
        &[],
    );
    for (body, fed, part) in [
        (out(""), false, "no rows to write"),
        (
            out(&t(&[("operationType", "nope")])),
            true,
            "unknown operation",
        ),
        (out(""), true, "no field is listed"),
        (out(&wrap("fields", &field(&[]))), true, "without a column"),
        (
            out(&wrap("fields", &field(&[("field", "a")]))),
            true,
            "without an attribute",
        ),
        (
            out(&wrap(
                "fields",
                &(field(&[("field", "a"), ("name", "x")])
                    + &field(&[("field", "a"), ("name", "y")])),
            )),
            true,
            "fills two attributes",
        ),
        (t(&[("host", "h")]) + &attributes, true, "is not set"),
    ] {
        refused("LDAPOutput", &body, fed, part);
    }
}

#[test]
fn graph_vector_search() {
    let body = |connection: &str| {
        t(&[
            ("connection", connection),
            ("index_name", "i"),
            ("label", "Doc"),
            ("vector_property", "embedding"),
            ("embedding_field", "v"),
            ("score_field", "score"),
            ("top_k", "3"),
        ]) + &wrap(
            "return_properties",
            &wrap(
                "return_property",
                &t(&[
                    ("property", "id"),
                    ("field_name", "found"),
                    ("type", "String"),
                ]),
            ),
        )
    };
    for connection in ["neo", "mem", "falkor"] {
        ok(
            "GraphVectorSearch",
            &body(connection),
            true,
            &["neo4j-cypher"],
            &[],
        );
    }
    refused(
        "GraphVectorSearch",
        &body("age"),
        true,
        "vector search is supported",
    );
}

/// `gen -> out (Neo4j Output) -> act (Neo4j Load)`: the graphs go to CSV.
fn graph_csv(output: &str, load: &str) -> Result<Imported, String> {
    let dir = project();
    let xml = format!(
        "<pipeline><info><name>p</name></info>\
         <transform><name>gen</name><type>RowGenerator</type><limit>1</limit><fields><field><name>a</name><type>String</type><nullif>x</nullif></field></fields></transform>\
         <transform><name>out</name><type>Neo4JOutput</type>{output}</transform>\
         <transform><name>act</name><type>Neo4jLoad</type>{load}</transform>\
         <order><hop><from>gen</from><to>out</to><enabled>Y</enabled></hop>\
         <hop><from>out</from><to>act</to><enabled>Y</enabled></hop></order></pipeline>"
    );
    let file = HopFile::parse(xml.as_bytes()).unwrap();
    let out = convert(&file, &Project::find(&dir), &dir, &[]);
    let _ = std::fs::remove_dir_all(&dir);
    out
}

#[test]
fn neo4j_csv_from_graph_values() {
    let node = |tag: &str, label: &str, ty: &str| {
        format!(
            "<{tag}><labels>{label}</labels><properties><property><name>id</name><value>a</value><type>{ty}</type><primary>Y</primary></property></properties></{tag}>"
        )
    };
    let graph = |ty: &str, label: &str, extra: &str| {
        format!(
            "<returning_graph>Y</returning_graph><return_graph_field>g</return_graph_field>{}{}{extra}",
            node("from", label, ty),
            node("to", "<value>B</value>", "String"),
        )
    };
    let load = |extra: &str| {
        format!("<graph_field_name>g</graph_field_name><base_folder>out</base_folder>{extra}")
    };
    let relationship = "<relationship_value>R</relationship_value><relprops><relprop><name>n</name><value>a</value><type>Boolean</type></relprop></relprops>";
    for (ty, header, unique) in [
        ("Integer", "PLAIN", "First"),
        ("Float", "Neo4jAdmin", "Last"),
        ("Boolean", "", ""),
    ] {
        let out = graph_csv(
            &graph(ty, "<value>A</value>", relationship),
            &load(&format!(
                "<header_format>{header}</header_format><uniqueness_strategy>{unique}</uniqueness_strategy>"
            )),
        )
        .unwrap();
        let written = out.definition.to_toml();
        assert!(written.contains("out"), "{written}");
    }
    for (output, load_body, why) in [
        (
            graph("Date", "<value>A</value>", ""),
            load(""),
            "Date property",
        ),
        (
            graph("String", "<label>a</label>", ""),
            load(""),
            "label from a field",
        ),
        (
            graph("String", "<value>A</value>", ""),
            "<graph_field_name>g</graph_field_name>".to_string(),
            "no base folder",
        ),
        (
            graph("String", "<value>A</value>", ""),
            "<graph_field_name>h</graph_field_name>".to_string(),
            "straight from one Neo4j Output",
        ),
    ] {
        let e = match graph_csv(&output, &load_body) {
            Ok(out) => panic!("converted: {}", out.definition.to_toml()),
            Err(e) => e,
        };
        assert!(e.contains(why), "{why:?} not in {e}");
    }
}

#[test]
fn neo4j_check_and_table_exists_actions() {
    let connections = "<connections><connection>neo</connection></connections>";
    let got = action("", "NEO4J_CHECK_CONNECTIONS", connections).unwrap();
    assert!(got.contains("check-db") || got.contains("urls"), "{got}");
    let e = action("", "NEO4J_CHECK_CONNECTIONS", "").unwrap_err();
    assert!(e.contains("no connection to check"), "{e}");
}
