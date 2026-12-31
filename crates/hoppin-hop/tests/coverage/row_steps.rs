//! What Hop's row transforms (sort, group, join, lookup, validate, pivot)
//! become, and why some are refused.

use hoppin_hop::import::{Imported, convert};
use hoppin_hop::model::HopFile;
use hoppin_hop::project::Project;

/// `gen` and `other` feed `act`, both one-row sources.
fn import(type_id: &str, body: &str) -> Result<Imported, String> {
    let source = |name: &str| {
        format!(
            "<transform><name>{name}</name><type>RowGenerator</type><limit>1</limit>\
             <fields><field><name>a</name><type>String</type><nullif>x</nullif></field></fields></transform>"
        )
    };
    let hops = if type_id == "MergeJoin" || type_id == "StreamLookup" || type_id == "MergeRows" {
        "<hop><from>gen</from><to>act</to></hop><hop><from>other</from><to>act</to></hop>"
    } else {
        "<hop><from>gen</from><to>act</to></hop>"
    };
    let other = if hops.contains("other") {
        source("other")
    } else {
        String::new()
    };
    let xml = format!(
        "<pipeline><info><name>p</name></info>{}{other}\
         <transform><name>act</name><type>{type_id}</type>{body}</transform>\
         <order>{hops}</order></pipeline>",
        source("gen")
    );
    let file = HopFile::parse(xml.as_bytes()).unwrap();
    let dir = std::env::temp_dir();
    convert(&file, &Project::find(&dir), &dir, &[])
}

fn tag(k: &str, v: &str) -> String {
    format!("<{k}>{v}</{k}>")
}

fn tags(pairs: &[(&str, &str)]) -> String {
    pairs.iter().map(|(k, v)| tag(k, v)).collect()
}

fn fields(items: &[&[(&str, &str)]]) -> String {
    let inner: String = items.iter().map(|f| tag("field", &tags(f))).collect();
    tag("fields", &inner)
}

#[track_caller]
fn ok(type_id: &str, body: &str, want: &[&str], note: &[&str]) {
    let got = import(type_id, body).unwrap_or_else(|e| panic!("{type_id}: {e}"));
    let def = format!("{:?}", got.definition);
    let notes = got.notes.join("\n");
    for w in want {
        assert!(def.contains(w), "{type_id}: {w:?} not in {def}");
    }
    for n in note {
        assert!(notes.contains(n), "{type_id}: note {n:?} not in {notes}");
    }
}

#[track_caller]
fn refused(type_id: &str, body: &str, why: &str) {
    match import(type_id, body) {
        Err(e) => assert!(e.contains(why), "{type_id}: {why:?} not in {e}"),
        Ok(p) => panic!("{type_id}: imported {:?}", p.definition),
    }
}

#[test]
fn sort_rows() {
    let body = fields(&[&[
        ("name", "a"),
        ("ascending", "N"),
        ("case_sensitive", "N"),
        ("collator_enabled", "Y"),
    ]]);
    ok(
        "SortRows",
        &format!("{body}<unique_rows>Y</unique_rows>"),
        &["a desc ignore-case", "UniqueConsecutive"],
        &["no collator", "ASCII"],
    );
    ok("SortedMerge", &fields(&[&[("name", "a")]]), &["Sort"], &[]);
    refused("SortRows", "", "no sort fields");
    refused(
        "SortRows",
        &fields(&[&[("ascending", "N")]]),
        "without a name",
    );
}

#[test]
fn group_by() {
    let group = "<group><field><name>a</name></field></group>";
    let agg = |ty: &str, extra: &str| {
        format!(
            "<field><aggregate>g</aggregate><subject>a</subject><type>{ty}</type>{extra}</field>"
        )
    };
    let body = |a: &str| format!("{group}<fields>{a}</fields>");
    for (ty, ours) in [
        ("SUM", "sum(a)"),
        ("AVERAGE", "avg(a)"),
        ("MEDIAN", "median(a)"),
        ("STD_DEV", "stddev(a)"),
        ("STD_DEV_SAMPLE", "stddev_sample_hop(a)"),
        ("FIRST_INCL_NULL", "first_value(a)"),
        ("LAST_INCL_NULL", "last_value(a)"),
        ("MIN", "min(a)"),
        ("MAX", "max(a)"),
        ("COUNT_ALL", "count(a)"),
        ("COUNT_ANY", "count()"),
        ("COUNT_DISTINCT", "count_distinct(a)"),
        ("FIRST", "first(a)"),
        ("LAST", "last(a)"),
        ("CONCAT_COMMA", "concat(a, ', ')"),
    ] {
        ok("GroupBy", &body(&agg(ty, "")), &[ours], &[]);
    }
    for ty in ["PERCENTILE", "PERCENTILE_NEAREST_RANK"] {
        ok(
            "MemoryGroupBy",
            &body(&agg(ty, "<valuefield>50</valuefield>")),
            &["percentile"],
            &[],
        );
        refused("GroupBy", &body(&agg(ty, "")), "has no percent");
    }
    ok(
        "GroupBy",
        &body(&agg("CONCAT_STRING", "<valuefield>;</valuefield>")),
        &["concat(a, \\\";\\\")"],
        &[],
    );
    ok(
        "GroupBy",
        &body(&agg("CONCAT_STRING_CRLF", "")),
        &["concat"],
        &["line ending"],
    );
    // Without a group, no rows give no result unless Hop is told otherwise.
    ok(
        "GroupBy",
        &format!("<fields>{}</fields>", agg("SUM", "")),
        &["__hop_group_rows > 0"],
        &[],
    );
    ok(
        "GroupBy",
        &format!(
            "<give_back_row>Y</give_back_row><fields>{}</fields>",
            agg("SUM", "")
        ),
        &["GroupBy"],
        &[],
    );
    ok(
        "GroupBy",
        &format!(
            "<all_rows>Y</all_rows><add_linenr>Y</add_linenr><linenr_fieldname>n</linenr_fieldname>{}",
            body(&agg("SUM", ""))
        ),
        &["GroupByAll", "line_number: Some(\"n\")"],
        &[],
    );
    ok(
        "GroupBy",
        &format!(
            "<ignore_aggregate>Y</ignore_aggregate><field_ignore>a</field_ignore>{}",
            body(&agg("SUM", ""))
        ),
        &["ignore_field: Some(\"a\")"],
        &[],
    );
    refused(
        "GroupBy",
        &format!(
            "<ignore_aggregate>Y</ignore_aggregate><field_ignore>a</field_ignore>{}",
            body(&agg("MEDIAN", ""))
        ),
        "with ignored rows",
    );
    refused(
        "GroupBy",
        "<ignore_aggregate>Y</ignore_aggregate>",
        "boolean field",
    );
    refused("GroupBy", "<add_linenr>Y</add_linenr>", "line number");
    refused(
        "GroupBy",
        &body("<field><type>SUM</type></field>"),
        "without a name",
    );
    refused(
        "GroupBy",
        &body("<field><aggregate>g</aggregate><type>SUM</type></field>"),
        "no subject",
    );
    refused("GroupBy", &body(&agg("ODD", "")), "not supported");
}

#[test]
fn unique() {
    let body = fields(&[&[("name", "a"), ("case_insensitive", "Y")]]);
    ok(
        "Unique",
        &format!("{body}<count_rows>Y</count_rows><count_field>n</count_field>"),
        &["UniqueConsecutive", "Some(\"n\")"],
        &["ASCII"],
    );
    ok(
        "UniqueRowsByHashSet",
        &body,
        &["Unique"],
        &["case-sensitively"],
    );
    ok(
        "Unique",
        &fields(&[&[("name", "a")]]),
        &["count: None"],
        &[],
    );
    refused(
        "UniqueRowsByHashSet",
        "<count_rows>Y</count_rows>",
        "not supported for this",
    );
    ok(
        "Unique",
        &format!(
            "<reject_duplicate_row>Y</reject_duplicate_row>{}",
            fields(&[&[("name", "a")]])
        ),
        &["Sequence", "__hop_repeat = 1"],
        &[],
    );
    refused(
        "Unique",
        "<reject_duplicate_row>Y</reject_duplicate_row>",
        "compared fields",
    );
    refused(
        "UniqueRowsByHashSet",
        "<reject_duplicate_row>Y</reject_duplicate_row>",
        "error handling",
    );
    refused(
        "Unique",
        &fields(&[&[("case_insensitive", "N")]]),
        "without a name",
    );
    refused("Unique", "<count_rows>Y</count_rows>", "count field");
}

#[test]
fn merge_join() {
    let keys = |k1: &str, k2: &str| {
        format!(
            "<transform1>gen</transform1><transform2>other</transform2><keys_1>{k1}</keys_1><keys_2>{k2}</keys_2>"
        )
    };
    let key = |n: &str| format!("<key>{n}</key>");
    for (hop, how) in [
        ("INNER", "inner"),
        ("LEFT OUTER", "left"),
        ("RIGHT OUTER", "right"),
        ("FULL OUTER", "full"),
    ] {
        ok(
            "MergeJoin",
            &format!("{}<join_type>{hop}</join_type>", keys(&key("a"), &key("b"))),
            &[&format!("how: \"{how}\""), "right_keys: [\"b\"]"],
            &["sorts both inputs"],
        );
    }
    ok(
        "MergeJoin",
        &keys(&key("a"), &key("a")),
        &["right_keys: []"],
        &[],
    );
    ok("MergeJoin", &keys("", ""), &["cross"], &[]);
    refused("MergeJoin", &keys(&key("a"), ""), "same number");
    refused(
        "MergeJoin",
        &format!("{}<join_type>X</join_type>", keys(&key("a"), &key("a"))),
        "not supported",
    );
    refused("MergeJoin", "", "no first transform");
    refused(
        "MergeJoin",
        "<transform1>gen</transform1>",
        "no second transform",
    );
}

#[test]
fn stream_lookup() {
    let lookup = |k: &str, v: &str| format!("<from>other</from><lookup>{k}{v}</lookup>");
    let key = "<key><name>a</name><field>b</field></key>";
    let value =
        "<value><name>v</name><rename>w</rename><default>0</default><type>Integer</type></value>";
    ok(
        "StreamLookup",
        &lookup(key, value),
        &["Lookup", "\"w\""],
        &["keeps the lookup column's type"],
    );
    refused("StreamLookup", "", "lookup transform");
    refused("StreamLookup", "<from>other</from>", "no lookup keys");
    refused("StreamLookup", &lookup("<key/>", value), "without a field");
    refused("StreamLookup", &lookup(key, "<value/>"), "without a field");
    refused("StreamLookup", &lookup("", value), "at least one");
}

#[test]
fn switch_case() {
    let case = |v: &str, t: &str| {
        format!("<case><value>{v}</value><target_transform>{t}</target_transform></case>")
    };
    let body = |c: &str| format!("<fieldname>a</fieldname><cases>{c}</cases>");
    refused(
        "SwitchCase",
        &body(&(case("1", "x") + &case("1", "y"))),
        "several targets",
    );
    refused(
        "SwitchCase",
        &body("<case><value>1</value></case>"),
        "without a target",
    );
    refused("SwitchCase", &body(""), "no cases");
    refused("SwitchCase", "", "no field to switch");
}

#[test]
fn validator() {
    let v = |inner: &str| format!("<validator_field><name>a</name>{inner}</validator_field>");
    ok(
        "Validator",
        &format!(
            "<validate_all>Y</validate_all>{}{}",
            v(
                "<data_type_verified>Y</data_type_verified><data_type>Integer</data_type><min_value>1</min_value><max_value>9</max_value><min_length>1</min_length><max_length>3</max_length><null_allowed>N</null_allowed><conversion_mask>#</conversion_mask>"
            ),
            v(
                "<regular_expression>x.*</regular_expression><error_description>bad</error_description><allowed_value><value>a</value><value/></allowed_value>"
            )
        ),
        &["Validate", "all: true", "bad"],
        &["conversion mask", "one row with the reasons"],
    );
    ok(
        "Validator",
        &format!(
            "<concat_errors>Y</concat_errors>{}",
            v("<only_numeric_allowed>Y</only_numeric_allowed><start_string>(</start_string>")
        ),
        &["\\\\(.*"],
        &["joined with"],
    );
    ok(
        "Validator",
        &v(
            "<end_string>.</end_string><start_string_not_allowed>a</start_string_not_allowed><end_string_not_allowed>b</end_string_not_allowed><regular_expression_not_allowed>c</regular_expression_not_allowed><only_null_allowed>Y</only_null_allowed>",
        ),
        &["Validate"],
        &[],
    );
    ok("Validator", &v(""), &["Pass"], &[]);
    refused("Validator", "<validator_field/>", "without a field");
    refused(
        "Validator",
        &v("<is_sourcing_values>Y</is_sourcing_values>"),
        "sourcing",
    );
    refused(
        "Validator",
        &v("<start_string>a</start_string><end_string>b</end_string>"),
        "together",
    );
    refused(
        "Validator",
        &v("<data_type_verified>Y</data_type_verified><data_type>Binary</data_type>"),
        "not supported",
    );
}

#[test]
fn normaliser_and_denormaliser() {
    ok(
        "Normaliser",
        &format!(
            "<typefield>t</typefield>{}",
            fields(&[&[("name", "a"), ("value", "L"), ("norm", "v")]])
        ),
        &["Unpivot", "\"L\""],
        &[],
    );
    refused("Normaliser", "", "no type field");
    refused(
        "Normaliser",
        "<typefield>t</typefield>",
        "no fields to normalise",
    );
    refused(
        "Normaliser",
        &format!("<typefield>t</typefield>{}", fields(&[&[("name", "a")]])),
        "no new field",
    );
    refused(
        "Normaliser",
        &format!("<typefield>t</typefield>{}", fields(&[&[("norm", "v")]])),
        "without a name",
    );

    let group = "<group><field><name>a</name></field></group>";
    let target = |agg: &str, extra: &[(&str, &str)]| {
        let mut f = vec![
            ("target_name", "x"),
            ("field_name", "a"),
            ("key_value", "k"),
            ("target_aggregation_type", agg),
        ];
        f.extend_from_slice(extra);
        format!("<key_field>a</key_field>{group}{}", fields(&[&f]))
    };
    for (agg, ours) in [
        ("-", "last"),
        ("SUM", "sum"),
        ("AVERAGE", "avg"),
        ("MIN", "min"),
        ("MAX", "max"),
        ("COUNT_ALL", "count"),
        ("CONCAT_COMMA", "concat"),
    ] {
        ok(
            "Denormaliser",
            &target(agg, &[]),
            &[&format!("aggregate: \"{ours}\"")],
            &[],
        );
    }
    ok(
        "Denormaliser",
        &target("SUM", &[("target_type", "Integer")]),
        &["HopPivot"],
        &["conversion formats", "null-behavior"],
    );
    ok(
        "Denormaliser",
        &target("CONCAT_COMMA", &[]),
        &[],
        &["concatenation of null"],
    );
    refused("Denormaliser", &target("ODD", &[]), "not supported");
    refused("Denormaliser", "", "no key field");
    refused(
        "Denormaliser",
        "<key_field>a</key_field>",
        "no target fields",
    );
    refused(
        "Denormaliser",
        &format!(
            "<key_field>a</key_field>{}",
            fields(&[&[("field_name", "a")]])
        ),
        "without a name",
    );
    refused(
        "Denormaliser",
        &format!(
            "<key_field>a</key_field>{}",
            fields(&[&[("target_name", "x")]])
        ),
        "no value field",
    );
}

#[test]
fn analytic_query() {
    let f = |ty: &str, n: &str, subject: &str| {
        format!(
            "<group><field><name>a</name></field></group><fields><field><aggregate>n</aggregate><subject>{subject}</subject><valuefield>{n}</valuefield><type>{ty}</type></field></fields>"
        )
    };
    ok("AnalyticQuery", &f("LAG", "1", "a"), &["lag(a)"], &[]);
    ok(
        "AnalyticQuery",
        &f("LEAD", "2", "a,b"),
        &["lead(`a,b`, 2)"],
        &[],
    );
    refused("AnalyticQuery", &f("SUM", "1", "a"), "not supported");
    refused("AnalyticQuery", &f("LAG", "0", "a"), "whole number");
    refused("AnalyticQuery", "", "no fields");
    refused(
        "AnalyticQuery",
        &fields(&[&[("subject", "a")]]),
        "new field name",
    );
    refused(
        "AnalyticQuery",
        &fields(&[&[("aggregate", "n")]]),
        "no subject",
    );
}

#[test]
fn merge_rows() {
    let body = "<reference>gen</reference><compare>other</compare><keys><key>a</key><key/></keys>\
        <values><value>a</value></values><flag_field>f</flag_field><diff-field>d</diff-field>\
        <align_input_layouts>Y</align_input_layouts><passthrough-fields>\
        <passthrough-field><sourceField>a</sourceField><referenceField>Y</referenceField><renameTo>r</renameTo></passthrough-field>\
        <passthrough-field><sourceField>a</sourceField></passthrough-field><passthrough-field/></passthrough-fields>";
    ok(
        "MergeRows",
        body,
        &["Diff", "reference.a", "compare.a", "align: true"],
        &[],
    );
    refused("MergeRows", "", "no key fields");
    refused("MergeRows", "<keys><key>a</key></keys>", "no reference");
    refused(
        "MergeRows",
        "<keys><key>a</key></keys><reference>gen</reference>",
        "no compare",
    );
}

#[test]
fn split_field_to_rows() {
    let head = "<splitfield>a</splitfield><delimiter>,</delimiter><newfield>n</newfield>";
    ok("SplitFieldToRows3", head, &["SplitRows"], &[]);
    ok(
        "SplitFieldToRows3",
        &format!(
            "{head}<rownum>Y</rownum><rownum_field>r</rownum_field><resetrownumber>N</resetrownumber><exclude_split_field>Y</exclude_split_field>"
        ),
        &["coalesce", "Remove", "Sequence"],
        &[],
    );
    ok(
        "SplitFieldToRows3",
        &format!("{head}<enclosure>'</enclosure><delimiter_is_regex>Y</delimiter_is_regex>"),
        &["regex: true", "enclosure: None"],
        &[],
    );
    refused("SplitFieldToRows3", "", "no field to split");
    refused(
        "SplitFieldToRows3",
        "<splitfield>a</splitfield>",
        "no delimiter",
    );
    refused(
        "SplitFieldToRows3",
        "<splitfield>a</splitfield><delimiter>,</delimiter>",
        "no new field",
    );
    refused(
        "SplitFieldToRows3",
        &format!("{head}<rownum>Y</rownum>"),
        "row number field",
    );
}

/// `gen -> act (Simple mapping)` with the sub-pipeline written beside it.
fn mapping(child: &str, settings: &str) -> Result<Imported, String> {
    let dir = std::env::temp_dir().join(format!(
        "hoppin-mapping-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("child.hpl"), child).unwrap();
    let xml = format!(
        "<pipeline><info><name>p</name></info>\
         <transform><name>gen</name><type>RowGenerator</type><limit>1</limit><fields><field><name>a</name><type>String</type><nullif>x</nullif></field></fields></transform>\
         <transform><name>act</name><type>SimpleMapping</type>{settings}</transform>\
         <order><hop><from>gen</from><to>act</to><enabled>Y</enabled></hop></order></pipeline>"
    );
    let file = HopFile::parse(xml.as_bytes()).unwrap();
    let out = convert(&file, &Project::find(&dir), &dir, &[]);
    let _ = std::fs::remove_dir_all(&dir);
    out
}

#[test]
fn simple_mapping_places_a_straight_line_inline() {
    let child = |parameters: &str, steps: &[(&str, &str, &str)], hops: &[(&str, &str)]| {
        let steps: String = steps
            .iter()
            .map(|(n, t, body)| {
                format!("<transform><name>{n}</name><type>{t}</type>{body}</transform>")
            })
            .collect();
        let hops: String = hops
            .iter()
            .map(|(f, t)| format!("<hop><from>{f}</from><to>{t}</to><enabled>Y</enabled></hop>"))
            .collect();
        format!(
            "<pipeline><info><name>c</name><parameters>{parameters}</parameters></info>{steps}<order>{hops}</order></pipeline>"
        )
    };
    let ends = [("in", "MappingInput", ""), ("out", "MappingOutput", "")];
    let file = "<filename>${Internal.Entry.Current.Folder}/child.hpl</filename>";
    let connector =
        |p: &str, c: &str| format!("<connector><parent>{p}</parent><child>{c}</child></connector>");
    let renamed = format!(
        "{file}<mappings><input><mapping>{}<rename_on_output>Y</rename_on_output></mapping></input><output><mapping>{}</mapping></output></mappings>",
        connector("a", "b"),
        connector("z", "y"),
    );
    let parameter = "<parameter><name>MONTH</name><default_value>1</default_value></parameter>";
    let straight = child(parameter, &ends, &[("in", "out")]);
    let got = mapping(&straight, &renamed).unwrap();
    let def = format!("{:?}", got.definition);
    assert!(
        def.contains("input names") && def.contains("output names"),
        "{def}"
    );
    let notes = got.notes.join("\n");
    assert!(
        notes.contains("placed inline") && notes.contains("MONTH"),
        "{notes}"
    );
    let got = mapping(&child("", &ends, &[("in", "out")]), file).unwrap();
    assert!(format!("{:?}", got.definition).contains("Pass"));

    let two = [
        ("in", "MappingInput", ""),
        ("x", "Dummy", ""),
        ("y", "Dummy", ""),
        ("out", "MappingOutput", ""),
    ];
    for (child_xml, settings, why) in [
        (straight.clone(), String::new(), "no sub-pipeline file"),
        (
            straight.clone(),
            "<filename>${NOPE}/child.hpl</filename>".to_string(),
            "without a value",
        ),
        (
            straight.clone(),
            "<filename>missing.hpl</filename>".to_string(),
            "sub-pipeline",
        ),
        (
            straight.clone(),
            format!("{file}<mappings><input><mapping/><mapping/></input></mappings>"),
            "one of each",
        ),
        (
            straight.clone(),
            format!("{file}<mappings><parameters><variablemapping/></parameters></mappings>"),
            "passes parameters",
        ),
        (
            child("", &[("out", "MappingOutput", "")], &[]),
            file.to_string(),
            "one Mapping input",
        ),
        (
            child("", &two, &[("in", "x"), ("in", "y")]),
            file.to_string(),
            "straight line",
        ),
        (
            child("", &two, &[("in", "x"), ("y", "x"), ("x", "out")]),
            file.to_string(),
            "reads from several",
        ),
        (
            child(
                "",
                &[
                    ("in", "MappingInput", ""),
                    ("x", "NoSuchTransform", ""),
                    ("out", "MappingOutput", ""),
                ],
                &[("in", "x"), ("x", "out")],
            ),
            file.to_string(),
            "in sub-pipeline",
        ),
    ] {
        match mapping(&child_xml, &settings) {
            Ok(got) => panic!("{why}: {:?}", got.definition),
            Err(e) => assert!(e.contains(why), "{why:?} not in {e}"),
        }
    }
}
