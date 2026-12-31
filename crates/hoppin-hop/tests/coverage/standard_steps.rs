//! What Hop's value and field transforms become, and why some are refused.

use hoppin_hop::import::{Imported, convert};
use hoppin_hop::model::HopFile;
use hoppin_hop::project::Project;

/// `gen -> act`, with `gen` a one-row source.
fn import(type_id: &str, body: &str) -> Result<Imported, String> {
    let xml = format!(
        "<pipeline><info><name>p</name></info>\
         <transform><name>gen</name><type>RowGenerator</type><limit>1</limit>\
         <fields><field><name>a</name><type>String</type><nullif>x</nullif></field></fields></transform>\
         <transform><name>act</name><type>{type_id}</type>{body}</transform>\
         <order><hop><from>gen</from><to>act</to><enabled>Y</enabled></hop></order></pipeline>"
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
fn checksum() {
    let list = fields(&[&[("name", "a")]]);
    let body = |kind: &str, extra: &str| {
        format!(
            "{}{list}{extra}",
            tags(&[("checksumtype", kind), ("resultfieldName", "h")])
        )
    };
    for (hop, ours) in [
        ("CRC32", "crc32"),
        ("ADLER32", "adler32"),
        ("MD5", "md5"),
        ("SHA-1", "sha1"),
        ("SHA-256", "sha256"),
        ("SHA-384", "sha384"),
        ("SHA-512", "sha512"),
    ] {
        ok("CheckSum", &body(hop, ""), &[&format!("{ours}(")], &[]);
    }
    ok(
        "CheckSum",
        &body("MD5", &tag("resultType", "string")),
        &["hex_bytes"],
        &[],
    );
    ok(
        "CheckSum",
        &body("MD5", &tag("resultType", "binary")),
        &[],
        &["hexadecimal text"],
    );
    ok(
        "CheckSum",
        &format!("{list}{}", tag("resultFieldName", "h")),
        &["crc32"],
        &[],
    );
    refused("CheckSum", &body("XXX", ""), "not supported");
    refused("CheckSum", &list, "no result field");
    refused("CheckSum", &tag("resultfieldName", "h"), "no fields listed");
}

#[test]
fn coalesce() {
    let two = fields(&[&[
        ("name", "c"),
        ("input", "a, b"),
        ("type", "Integer"),
        ("remove", "Y"),
    ]]);
    ok("Coalesce", &two, &["coalesce(", "Cast", "Remove"], &[]);
    ok(
        "Coalesce",
        &format!(
            "{}{}",
            fields(&[&[("name", "c"), ("input", "a"), ("type", "None")]]),
            tag("empty_is_null", "Y")
        ),
        &["hop_empty_to_null"],
        &[],
    );
    refused("Coalesce", "", "no fields");
    refused("Coalesce", &fields(&[&[("name", "c")]]), "no input fields");
    refused("Coalesce", &fields(&[&[("input", "a")]]), "without a name");
    refused(
        "Coalesce",
        &fields(&[&[("name", "c"), ("input", "a"), ("type", "Binary")]]),
        "not supported",
    );
}

#[test]
fn concat_fields() {
    let cf = |extra: &str| {
        format!("<ConcatFields><targetFieldName>t</targetFieldName>{extra}</ConcatFields>")
    };
    let list = "<fields><field><name>n</name><type>Number</type></field>\
        <field><name>i</name><type>Integer</type><format>000</format></field>\
        <field><name>d</name><type>Date</type><format>yyyy</format></field>\
        <field><name>s</name><nullif>-</nullif><trim_type>both</trim_type></field></fields>";
    ok(
        "ConcatFields",
        &format!("{}{list}<separator> </separator>", cf("")),
        &["csv_line", "hop_to_string", "coalesce"],
        &["not applied"],
    );
    ok(
        "ConcatFields",
        &format!(
            "{}{list}<separator>;</separator><enclosure>\"</enclosure><enclosure_forced>Y</enclosure_forced>",
            cf("<removeSelectedFields>Y</removeSelectedFields>")
        ),
        &["concat(", "Remove"],
        &[],
    );
    ok(
        "ConcatFields",
        &format!(
            "{}{list}<enclosure>'</enclosure><force_enclosure>Y</force_enclosure><enclosure_fix_disabled>Y</enclosure_fix_disabled>",
            cf("")
        ),
        &["replace(to_text"],
        &[],
    );
    refused("ConcatFields", list, "no target field");
    refused("ConcatFields", &cf(""), "no fields to join");
}

#[test]
fn repeat_fields() {
    let repeats = |items: &str| format!("<repeats>{items}</repeats>");
    let f = |kind: &str, extra: &str| {
        format!(
            "<field><source_field>a</source_field><target_field>t</target_field><type>{kind}</type>{extra}</field>"
        )
    };
    let group = "<group_fields><group_field> a </group_field><group_field/></group_fields>";
    ok(
        "RepeatFields",
        &format!(
            "{group}{}",
            repeats(&(f("previous", "") + &f("previous_when_null", "")))
        ),
        &["Repeat", "NotNull", "First"],
        &[],
    );
    ok(
        "RepeatFields",
        &repeats(&f(
            "current_when_indicated",
            "<indicator_field_name>a</indicator_field_name><indicator_value>x</indicator_value>",
        )),
        &["HopWhen"],
        &["text indicator"],
    );
    refused(
        "RepeatFields",
        &repeats(&f("current_when_indicated", "")),
        "no indicator field",
    );
    refused("RepeatFields", &repeats(&f("other", "")), "not supported");
    refused("RepeatFields", "", "no fields to repeat");
    refused("RepeatFields", &repeats("<field/>"), "without a source");
}

#[test]
fn random_value() {
    for (kind, expr) in [
        ("random number", "random()"),
        ("random integer", "random_int()"),
        ("random string", "random_text()"),
        ("random uuid", "uuid()"),
        ("random uuid4", "uuid()"),
    ] {
        ok(
            "RandomValue",
            &format!(
                "<seed>1</seed>{}",
                fields(&[&[("name", "r"), ("type", kind)]])
            ),
            &[expr],
            &["seed is not carried over"],
        );
    }
    ok("RandomValue", "", &["Pass"], &[]);
    refused(
        "RandomValue",
        &fields(&[&[("name", "r"), ("type", "other")]]),
        "not supported",
    );
    refused(
        "RandomValue",
        &fields(&[&[("type", "random number")]]),
        "without a name",
    );
}

#[test]
fn value_mapper() {
    let map = fields(&[&[("source_value", "a"), ("target_value", "")]]);
    let body = |extra: &str| format!("<field_to_use>a</field_to_use>{map}{extra}");
    ok("ValueMapper", &body(""), &["Map", "null_if"], &[]);
    ok(
        "ValueMapper",
        &body("<target_field>t</target_field><non_match_default>z</non_match_default>"),
        &["__hop_mapped", "Remove"],
        &[],
    );
    ok(
        "ValueMapper",
        &body(
            "<target_field>t</target_field><keep_original_value_on_non_match>Y</keep_original_value_on_non_match>",
        ),
        &["Map"],
        &[],
    );
    refused("ValueMapper", &map, "no field to map");
    refused("ValueMapper", "<field_to_use>a</field_to_use>", "no values");
}

#[test]
fn if_null() {
    ok(
        "IfNull",
        "<replaceAllByValue>0</replaceAllByValue><replaceAllMask>#</replaceAllMask>",
        &["IfNull"],
        &["masks are not used"],
    );
    ok(
        "IfNull",
        "<setEmptyStringAll>Y</setEmptyStringAll>",
        &["IfNull"],
        &[],
    );
    ok(
        "IfNull",
        &format!(
            "<selectFields>Y</selectFields>{}",
            fields(&[
                &[("name", "a"), ("value", "1")],
                &[("name", "b"), ("set_empty_string", "Y"), ("mask", "m")]
            ])
        ),
        &["IfNull"],
        &["masks"],
    );
    refused(
        "IfNull",
        &format!(
            "<selectFields>Y</selectFields>{}",
            fields(&[&[("value", "1")]])
        ),
        "without a name",
    );
}

#[test]
fn sequences() {
    ok(
        "Sequence",
        &tags(&[
            ("valuename", "n"),
            ("start_at", "2"),
            ("increment_by", "3"),
            ("max_value", "9"),
        ]),
        &["start: 2", "increment: 3", "max: Some(9)"],
        &[],
    );
    refused(
        "Sequence",
        &tags(&[("valuename", "n"), ("use_database", "Y")]),
        "no database connection",
    );
    refused(
        "Sequence",
        &tags(&[("valuename", "n"), ("configuration_transform", "x")]),
        "another transform",
    );
    refused(
        "Sequence",
        &tags(&[("valuename", "n"), ("increment_by", "0")]),
        "increment is 0",
    );
    refused(
        "Sequence",
        &tags(&[("valuename", "n"), ("start_at", "${S}")]),
        "not a whole number",
    );
    refused("Sequence", "", "no field name");
    ok(
        "FieldsChangeSequence",
        &format!(
            "<resultfieldName>n</resultfieldName>{}",
            fields(&[&[("name", "a")]])
        ),
        &["reset: [\"a\"]"],
        &[],
    );
    refused("FieldsChangeSequence", "", "no result field");
}

#[test]
fn field_splitter() {
    let head = "<splitfield>a</splitfield><delimiter>,</delimiter>";
    let with = |f: &str| format!("{head}{f}");
    ok(
        "FieldSplitter",
        &with(&fields(&[
            &[
                ("name", "x"),
                ("trimtype", "left"),
                ("nullif", "-"),
                ("ifnull", "0"),
            ],
            &[("name", "y"), ("trimtype", "right")],
            &[("name", "z"), ("trimtype", "both"), ("type", "Integer")],
            &[("name", "w"), ("type", "Binary")],
        ])),
        &["ltrim", "rtrim", "trim", "Cast"],
        &["is text; add a cast step"],
    );
    ok(
        "FieldSplitter",
        &with(&format!(
            "<enclosure>\"</enclosure><keep_split_field>Y</keep_split_field>{}",
            fields(&[&[("name", "x")]])
        )),
        &["HopFieldSplit"],
        &["enclosure is retained"],
    );
    ok(
        "FieldSplitter",
        &with(&format!(
            "<escape_string>\\</escape_string>{}",
            fields(&[&[("name", "x")]])
        )),
        &["HopFieldSplit"],
        &[],
    );
    refused("FieldSplitter", "<splitfield>a</splitfield>", "by position");
    refused(
        "FieldSplitter",
        "<delimiter>,</delimiter>",
        "no field to split",
    );
    refused("FieldSplitter", head, "no fields to split into");
    let enc = |f: &str| with(&format!("<enclosure>'</enclosure>{f}"));
    refused("FieldSplitter", &enc(""), "no fields to split into");
    refused(
        "FieldSplitter",
        &enc(&fields(&[&[("name", "x"), ("id", "a=")]])),
        "field IDs",
    );
    refused(
        "FieldSplitter",
        &enc(&fields(&[&[("name", "x"), ("type", "Integer")]])),
        "non-string",
    );
    refused(
        "FieldSplitter",
        &enc(&fields(&[&[("name", "x"), ("format", "#")]])),
        "trimming options",
    );
    refused(
        "FieldSplitter",
        &enc(&fields(&[&[("id", "a=")]])),
        "not supported",
    );
}

#[test]
fn split_by_id() {
    let head = "<splitfield>a</splitfield><delimiter>;</delimiter>";
    ok(
        "FieldSplitter",
        &format!(
            "{head}{}",
            fields(&[
                &[("name", "x"), ("id", "x="), ("idrem", "Y")],
                &[("name", "y"), ("id", "y="), ("type", "Integer")]
            ])
        ),
        &["regex_extract", "Cast", "Remove"],
        &[],
    );
    ok(
        "FieldSplitter",
        &format!(
            "{head}<keep_split_field>Y</keep_split_field>{}",
            fields(&[&[("name", "x"), ("id", "x.")]])
        ),
        &["regex_extract"],
        &[],
    );
    refused(
        "FieldSplitter",
        &format!(
            "{head}{}",
            fields(&[&[("name", "x"), ("id", "x=")], &[("name", "y")]])
        ),
        "has no ID",
    );
    refused(
        "FieldSplitter",
        &format!(
            "{head}{}",
            fields(&[&[("name", "x"), ("id", "x="), ("type", "Binary")]])
        ),
        "not supported",
    );
}

#[test]
fn small_transforms() {
    ok(
        "NullIf",
        &fields(&[&[("name", "a"), ("value", "-")]]),
        &["null_if"],
        &[],
    );
    refused("NullIf", &fields(&[&[("value", "-")]]), "without a name");
    ok("StringOperations", "", &["Pass"], &[]);
    ok("RowsToResult", "", &["ToResult"], &[]);
    ok("MappingOutput", "", &["ToResult"], &[]);
    for t in ["RowsFromResult", "Injector", "MappingInput"] {
        let xml = format!(
            "<pipeline><info><name>p</name></info><transform><name>act</name><type>{t}</type>\
             <fields><field><name>a</name><type>String</type></field></fields></transform></pipeline>"
        );
        let file = HopFile::parse(xml.as_bytes()).unwrap();
        let dir = std::env::temp_dir();
        let got = convert(&file, &Project::find(&dir), &dir, &[]).unwrap();
        assert!(
            format!("{:?}", got.definition).contains("FromResult"),
            "{t}"
        );
    }
    ok("DetectEmptyStream", "", &["DetectEmpty"], &[]);
    ok("BlockingTransform", "", &["Pass"], &["pass-through"]);
    ok(
        "DetectLastRow",
        &tag("resultfieldname", "last"),
        &["last"],
        &[],
    );
    ok(
        "WriteToLog",
        &format!(
            "{}{}",
            tags(&[
                ("limitRows", "Y"),
                ("limitRowsNumber", "5"),
                ("logmessage", "m")
            ]),
            fields(&[&[("name", "a")]])
        ),
        &["limit: Some(5)"],
        &[],
    );
    ok(
        "Abort",
        &tags(&[
            ("abort_option", "ABORT"),
            ("row_threshold", "2"),
            ("message", "m"),
        ]),
        &["threshold: 2"],
        &["without an error"],
    );
    ok("Abort", "", &["threshold: 0"], &[]);
    refused("Abort", &tag("row_threshold", "x"), "not a whole number");
    ok(
        "Append",
        &tags(&[("head_name", "gen"), ("tail_name", "gen")]),
        &["Append"],
        &[],
    );
    refused("Append", "", "no head transform");
    refused("Append", &tag("head_name", "gen"), "no tail transform");
}

#[test]
fn file_exists_and_clone_rows() {
    let base = tags(&[("filenamefield", "a"), ("resultfieldname", "r")]);
    ok(
        "FileExists",
        &format!(
            "{base}{}",
            tags(&[("includefiletype", "Y"), ("filetypefieldname", "t")])
        ),
        &["FileExists", "Some(\"t\")"],
        &["local file paths"],
    );
    ok("FileExists", &base, &["file_type: None"], &[]);
    refused(
        "FileExists",
        &format!("{base}{}", tag("addresultfilenames", "Y")),
        "result filenames",
    );
    refused(
        "FileExists",
        &tag("resultfieldname", "r"),
        "no filename field",
    );
    refused("FileExists", &tag("filenamefield", "a"), "no result field");
    ok(
        "CloneRow",
        &tags(&[
            ("nrclones", "2"),
            ("addcloneflag", "Y"),
            ("cloneflagfield", "f"),
            ("addclonenum", "Y"),
            ("clonenumfield", "n"),
        ]),
        &["CloneRows", "count: 2"],
        &[],
    );
    ok(
        "CloneRow",
        &tags(&[("nrcloneinfield", "Y"), ("nrclonefield", "a")]),
        &["count_column: Some(\"a\")"],
        &[],
    );
    refused(
        "CloneRow",
        &tag("nrcloneinfield", "Y"),
        "no clone count field",
    );
    refused("CloneRow", &tag("nrclones", "x"), "must be an integer");
    refused("CloneRow", &tag("addcloneflag", "Y"), "no clone flag field");
    refused(
        "CloneRow",
        &tag("addclonenum", "Y"),
        "no clone number field",
    );
}
