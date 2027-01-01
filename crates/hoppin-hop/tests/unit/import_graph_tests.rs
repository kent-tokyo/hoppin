use super::*;

#[test]
fn other_graph_databases_are_not_neo4j() {
    let dir = std::env::temp_dir().join(format!("hoppin-graphdb-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("metadata/graph-database-connection")).unwrap();
    for (file, kind) in [("a", "NEO4J"), ("b", "GREMLIN")] {
        std::fs::write(
            dir.join(format!("metadata/graph-database-connection/{file}.json")),
            format!(r#"{{"name":"{file}","graphDatabase":{{"{kind}":{{"server":"h"}}}}}}"#),
        )
        .unwrap();
    }
    let project = crate::project::Project::load(&dir);
    let mut ctx = DbCtx {
        project: &project,
        folder: std::path::Path::new(""),
        urls: vec![],
        connection_variables: Vec::new(),
        fed: Default::default(),
        once_triggers: Default::default(),
        incoming: Default::default(),
        integer_fields: Default::default(),
        graph_feeds: Default::default(),
        pipeline_name: Default::default(),
        bignumber_fields: Default::default(),
        typed_fields: Default::default(),
        declared: Default::default(),
        formats: Default::default(),
        lengths: Default::default(),
        mapping_paths: Vec::new(),
    };
    ctx.neo4j_url("a", &mut vec![]).unwrap();
    assert_eq!(ctx.urls[0].1, "neo4j+http://h:7474");
    let err = ctx.neo4j_url("b", &mut vec![]).unwrap_err();
    assert!(err.contains("GREMLIN"), "{err}");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn neo4j_output_writes_the_batch_statement() {
    let project = crate::project::Project::default();
    let mut db = DbCtx {
        project: &project,
        folder: std::path::Path::new(""),
        urls: vec![],
        connection_variables: Vec::new(),
        fed: ["out".to_string()].into(),
        once_triggers: Default::default(),
        incoming: Default::default(),
        integer_fields: Default::default(),
        graph_feeds: Default::default(),
        pipeline_name: Default::default(),
        bignumber_fields: Default::default(),
        typed_fields: Default::default(),
        declared: Default::default(),
        formats: Default::default(),
        lengths: Default::default(),
        mapping_paths: Vec::new(),
    };
    let step = Step {
            name: "out".into(),
            type_id: "Neo4JOutput".into(),
            connection: None,
            runs: Vec::new(),
            variables: Default::default(),
            sets_variables: Default::default(),
            element: crate::xml::parse(
                "<transform><connection>g</connection><batch_size>2</batch_size><from><labels><label/><value>P</value></labels><properties><property><name>id</name><value>ID</value><type>Integer</type><primary>Y</primary></property><property><name>name</name><value>NAME</value><type>String</type><primary>N</primary></property></properties></from><to><labels/></to></transform>".as_bytes(),
            )
            .unwrap(),
        };
    let steps = output(&step, &mut Vec::new(), &mut db).unwrap();
    let StepKind::Cypher(c) = &steps[0].kind else {
        panic!()
    };
    assert_eq!(
        c.query,
        "UNWIND $props AS pr\nMERGE (f:`P` { `id`: pr.p0 })\nSET f.`name` = pr.p1"
    );
    assert_eq!(c.params[1], ("p1".to_string(), "NAME".to_string()));
    assert!(c.keep_input);
}

#[test]
fn builder_operations_become_cypher() {
    let e = crate::xml::parse(
            "<transform><operations><operation><operationType>MERGE</operationType><labels>P</labels><alias>n</alias><keys><name>id</name><parameter>pId</parameter></keys><properties><name>name</name><parameter>pName</parameter></properties></operation><operation><operationType>EDGE_CREATE</operationType><sourceAlias>a</sourceAlias><edgeAlias>r</edgeAlias><edgeLabel>NEXT</edgeLabel><targetAlias>b</targetAlias></operation><operation><operationType>RETURN</operationType><returnValues><alias>n</alias><property>id</property><hopType>Integer</hopType></returnValues></operation></operations></transform>".as_bytes(),
        )
        .unwrap();
    let (cypher, returns) = built_cypher(&e, "row").unwrap();
    assert_eq!(
        cypher,
        "UNWIND $rows AS row\nMERGE (n:P {id:row.pId}) SET n.name=row.pName\nCREATE (a)-[r:NEXT]->(b)\nRETURN n.id AS id"
    );
    assert_eq!(returns, [("id".to_string(), "Integer".to_string())]);
}

#[test]
fn indexes_and_constraints_become_cypher() {
    let action = |xml: &str| crate::xml::parse(xml.as_bytes()).unwrap();
    let index = action(
        "<action><updates><update><index_name>i</index_name><object_name>Person</object_name><object_properties>id, name</object_properties><object_type>NODE</object_type><update_type>CREATE</update_type></update><update><index_name>old</index_name><update_type>DROP</update_type></update></updates></action>",
    );
    assert_eq!(
        schema_script(&index, false, "${NEO4J_A}").unwrap(),
        "CREATE INDEX `i` IF NOT EXISTS FOR (n:`Person`) ON (n.`id`, n.`name`)\n;\nDROP INDEX `old` IF EXISTS"
    );
    let unique = action(
        "<action><updates><update><index_name>u</index_name><object_name>KNOWS</object_name><object_properties>since</object_properties><object_type>RELATIONSHIP</object_type><constraint_type>UNIQUE</constraint_type><update_type>CREATE</update_type></update></updates></action>",
    );
    assert_eq!(
        schema_script(&unique, true, "${NEO4J_A}").unwrap(),
        "CREATE CONSTRAINT `u` IF NOT EXISTS FOR ()-[r:`KNOWS`]-() REQUIRE r.`since` IS UNIQUE"
    );
    let vector = action(
        "<action><updates><update><index_name>v</index_name><object_name>Doc</object_name><object_properties>embedding</object_properties><index_type>VECTOR</index_type><vector_dimensions>3</vector_dimensions><vector_similarity>EUCLIDEAN</vector_similarity><update_type>CREATE</update_type></update></updates></action>",
    );
    assert_eq!(
        schema_script(&vector, false, "${NEO4J_A}").unwrap(),
        "CREATE VECTOR INDEX `v` IF NOT EXISTS FOR (n:`Doc`) ON (n.`embedding`) OPTIONS {indexConfig: {`vector.dimensions`: 3, `vector.similarity_function`: 'euclidean'}}"
    );
}

#[test]
fn neo4j_graph_output_maps_the_model() {
    let dir = std::env::temp_dir().join(format!("hoppin-graphmodel-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("metadata/neo4j-graph-model")).unwrap();
    std::fs::write(
            dir.join("metadata/neo4j-graph-model/m.json"),
            r#"{"name":"m",
            "nodes":[
              {"name":"A","labels":["A"],"properties":[{"name":"id","type":"Integer","primary":true},{"name":"n","type":"String","primary":false}]},
              {"name":"B","labels":["B"],"properties":[{"name":"id","type":"Integer","primary":true}]}],
            "relationships":[{"name":"ab","label":"HAS","nodeSource":"A","nodeTarget":"B","properties":[]}]}"#,
        )
        .unwrap();
    let project = crate::project::Project::load(&dir);
    let mut db = DbCtx {
        project: &project,
        folder: std::path::Path::new(""),
        urls: vec![("NEO4J_C".into(), "neo4j+http://h".into())],
        connection_variables: Vec::new(),
        fed: ["g".to_string()].into_iter().collect(),
        once_triggers: Default::default(),
        incoming: Default::default(),
        integer_fields: Default::default(),
        graph_feeds: Default::default(),
        pipeline_name: Default::default(),
        bignumber_fields: Default::default(),
        typed_fields: Default::default(),
        declared: Default::default(),
        formats: Default::default(),
        lengths: Default::default(),
        mapping_paths: Vec::new(),
    };
    let mapping = |field: &str, node: &str, property: &str| {
        format!(
            "<mapping><source_field>{field}</source_field><target_hint>None</target_hint><target_name>{node}</target_name><target_property>{property}</target_property><target_type>Node</target_type></mapping>"
        )
    };
    let xml = format!(
        "<transform><name>g</name><type>Neo4jGraphOutput</type><connection>c</connection><model>m</model><batch_size>10</batch_size><mappings>{}{}{}</mappings><relationship_mappings><relationship_mapping><field_name>t</field_name><field_value>it's</field_value><relationship_name>ab</relationship_name><relationship_mapping_type>using-value</relationship_mapping_type></relationship_mapping></relationship_mappings></transform>",
        mapping("aid", "A", "id"),
        mapping("name", "A", "n"),
        mapping("bid", "B", "id"),
    );
    let step = Step {
        name: "g".into(),
        type_id: "Neo4jGraphOutput".into(),
        element: crate::xml::parse(xml.as_bytes()).unwrap(),
        connection: None,
        runs: Vec::new(),
        variables: Default::default(),
        sets_variables: Default::default(),
    };
    let mut notes = Vec::new();
    let steps = graph_output(&step, &mut notes, &mut db).unwrap();
    let StepKind::Cypher(c) = &steps[0].kind else {
        panic!("not a Cypher step")
    };
    assert_eq!(
        c.query,
        "UNWIND $props AS pr\nMERGE (n0:`A` { `id`: pr.p0 })\nSET n0.`n` = pr.p1\nMERGE (n1:`B` { `id`: pr.p2 })\nFOREACH (_ IN CASE WHEN pr.p3 = 'it\\'s' THEN [1] ELSE [] END | MERGE (n0)-[r0:`HAS`]->(n1))"
    );
    assert_eq!(c.params.len(), 4);

    // FalkorDB indexes only the vectors `vecf32` stored.
    std::fs::create_dir_all(dir.join("metadata/graph-database-connection")).unwrap();
    std::fs::write(
        dir.join("metadata/graph-database-connection/f.json"),
        r#"{"name":"f","graphDatabase":{"FALKORDB":{"hostname":"h","graphName":"g"}}}"#,
    )
    .unwrap();
    let model = dir.join("metadata/neo4j-graph-model/m.json");
    let text = std::fs::read_to_string(&model).unwrap().replace(
        r#""name":"n","type":"String""#,
        r#""name":"n","type":"Vector""#,
    );
    std::fs::write(&model, text).unwrap();
    let xml = xml.replace("<connection>c</connection>", "<connection>f</connection>");
    let mut step = step;
    step.element = crate::xml::parse(xml.as_bytes()).unwrap();
    let steps = graph_output(&step, &mut notes, &mut db).unwrap();
    let StepKind::Cypher(c) = &steps[0].kind else {
        panic!("not a Cypher step")
    };
    assert!(
        c.query.contains("SET n0.`n` = vecf32(pr.p1)"),
        "{}",
        c.query
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn graph_addresses_by_type() {
    let url = |kind: &str, settings: &str| {
        let json: Value = serde_json::from_str(settings).unwrap();
        graph_url("g", kind, &json, "P", &mut Vec::new()).unwrap()
    };
    assert_eq!(
        url(
            "MEMGRAPH",
            r#"{"server":"h","boltPort":"${PORT}","username":"u","password":"${PW}"}"#
        ),
        "bolt://u:${PW}@h:${PORT}"
    );
    assert_eq!(
        url(
            "FALKORDB",
            r#"{"hostname":"h","graphName":"g1","password":"secret"}"#
        ),
        "falkordb://h:6379/g1"
    );
    assert_eq!(
        url(
            "AGE",
            r#"{"hostname":"h","port":5433,"databaseName":"d","graphName":"g1","creatingGraph":true}"#
        ),
        "age://h:5433/d/g1?create=true"
    );
}
