//! What Hop's file list, properties, web, JSON, masking and data set
//! transforms become, and why some are refused.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use hoppin_hop::import::{Imported, convert};
use hoppin_hop::model::HopFile;
use hoppin_hop::project::Project;

fn project() -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "hoppin-io-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let write = |rel: &str, text: &str| {
        let p = dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    };
    write(
        "project-config.json",
        r#"{"dataSetsCsvFolder":"${PROJECT_HOME}/sets"}"#,
    );
    let pattern = |name: &str, body: &str| {
        write(&format!("metadata/masking-pattern/{name}.json"), body);
    };
    pattern(
        "seq",
        r#"{"prefix":"p","suffix":"s","sequenceStart":"5","token":"SEQUENCE","storage":"MEMORY","trimKey":true,"ignoreCase":true}"#,
    );
    pattern("uuid", r#"{"token":"UUID","valueSource":"SYNTHETIC"}"#);
    pattern("null", r#"{"valueSource":"SET_NULL"}"#);
    pattern("empty", r#"{"valueSource":"SET_EMPTY","storage":"NONE"}"#);
    pattern("json", "nope");
    pattern("start", r#"{"sequenceStart":"x"}"#);
    pattern("source", r#"{"valueSource":"OTHER"}"#);
    pattern("token", r#"{"token":"OTHER"}"#);
    pattern("db", r#"{"storage":"DATABASE"}"#);
    pattern("store", r#"{"storage":"OTHER"}"#);
    let set = |name: &str, body: &str| write(&format!("metadata/dataset/{name}.json"), body);
    set(
        "good",
        r#"{"base_filename":"g.csv","dataset_fields":[{"field_name":"a","field_type":2},{"field_name":"d","field_type":3,"field_format":"yyyy"}]}"#,
    );
    set(
        "folder",
        r#"{"base_filename":"g.csv","folder_name":"${PROJECT_HOME}/x","dataset_fields":[{"field_name":"a"}]}"#,
    );
    set("json", "nope");
    set("nofile", "{}");
    set("nofields", r#"{"base_filename":"g.csv"}"#);
    set(
        "var",
        r#"{"base_filename":"g.csv","folder_name":"${NOPE}","dataset_fields":[{"field_name":"a"}]}"#,
    );
    dir
}

fn import(type_id: &str, body: &str, fed: bool) -> Result<Imported, String> {
    let dir = project();
    let (source, hop) = if fed {
        (
            "<transform><name>gen</name><type>RowGenerator</type><limit>1</limit>\
             <fields><field><name>a</name><type>String</type><nullif>x</nullif></field></fields></transform>",
            "<order><hop><from>gen</from><to>act</to></hop></order>",
        )
    } else {
        ("", "")
    };
    let xml = format!(
        "<pipeline><info><name>p</name></info>{source}\
         <transform><name>act</name><type>{type_id}</type>{body}</transform>{hop}</pipeline>"
    );
    let file = HopFile::parse(xml.as_bytes()).unwrap();
    let out = convert(&file, &Project::find(&dir), &dir, &[]);
    let _ = std::fs::remove_dir_all(&dir);
    out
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
fn check(got: Result<Imported, String>, type_id: &str, want: &[&str], note: &[&str]) {
    let got = got.unwrap_or_else(|e| panic!("{type_id}: {e}"));
    let def = format!("{:?}", got.definition);
    let notes = got.notes.join("\n");
    for w in want {
        assert!(def.contains(w), "{type_id}: {w:?} not in {def}");
    }
    for n in note {
        assert!(notes.contains(n), "{type_id}: note {n:?} not in {notes}");
    }
}

/// Imports a source transform (nothing feeds it).
#[track_caller]
fn ok(type_id: &str, body: &str, want: &[&str], note: &[&str]) {
    check(import(type_id, body, false), type_id, want, note);
}

/// Imports a transform that reads rows.
#[track_caller]
fn ok_fed(type_id: &str, body: &str, want: &[&str], note: &[&str]) {
    check(import(type_id, body, true), type_id, want, note);
}

#[track_caller]
fn refused_fed(type_id: &str, body: &str, why: &str, fed: bool) {
    match import(type_id, body, fed) {
        Err(e) => assert!(e.contains(why), "{type_id}: {why:?} not in {e}"),
        Ok(p) => panic!("{type_id}: imported {:?}", p.definition),
    }
}

#[track_caller]
fn refused(type_id: &str, body: &str, why: &str) {
    refused_fed(type_id, body, why, false);
}

#[test]
fn properties_input() {
    let file = "<files><file><name>a.properties</name></file></files>";
    let body = |f: &str| format!("{file}{f}");
    ok(
        "PropertyInput",
        &body(&fields(&[
            &[("name", "k"), ("column", "key")],
            &[("name", "v"), ("column", "value")],
        ])),
        &["PropertiesInput", "Rename"],
        &[],
    );
    ok(
        "PropertyInput",
        &body(&fields(&[&[("name", "key"), ("type", "String")]])),
        &["Select"],
        &[],
    );
    let one = fields(&[&[("name", "key")]]);
    refused(
        "PropertyInput",
        &body(&format!("{one}<file_type>ini</file_type>")),
        ".ini",
    );
    refused(
        "PropertyInput",
        &body("<filefield>Y</filefield>"),
        "incoming field",
    );
    for k in ["include", "rownum", "resolvevaluevariable"] {
        refused(
            "PropertyInput",
            &body(&format!("<{k}>Y</{k}>")),
            "not supported",
        );
    }
    refused("PropertyInput", &one, "0 file entries");
    refused(
        "PropertyInput",
        "<files><file><name>a</name><filemask>x</filemask></file></files>",
        "by a mask",
    );
    refused("PropertyInput", "<file><name/></file>", "no file");
    refused(
        "PropertyInput",
        &body(&fields(&[&[("column", "key")]])),
        "without a name",
    );
    refused(
        "PropertyInput",
        &body(&fields(&[&[("name", "x"), ("column", "other")]])),
        "only key and value",
    );
    refused(
        "PropertyInput",
        &body(&fields(&[&[("name", "x")], &[("name", "y")]])),
        "two fields read",
    );
    refused(
        "PropertyInput",
        &body(&fields(&[&[("name", "x"), ("type", "Integer")]])),
        "not a String",
    );
    refused("PropertyInput", &body(""), "no fields are read");
}

#[test]
fn load_file_input() {
    let file = "<file><name>d/a.txt</name></file>";
    let content = fields(&[
        &[("name", "c"), ("element_type", "content")],
        &[("name", "n"), ("element_type", "size")],
    ]);
    ok(
        "LoadFileInput",
        &format!(
            "{file}{content}{}",
            tags(&[
                ("include", "Y"),
                ("include_field", "f"),
                ("shortFileFieldName", "s"),
                ("extensionFieldName", "e"),
                ("pathFieldName", "p"),
                ("lastModificationTimeFieldName", "m"),
                ("hiddenFieldName", "h"),
            ])
        ),
        &["FileList", "content: true", "Rename"],
        &["is not added"],
    );
    let c = fields(&[&[("name", "content")]]);
    ok(
        "LoadFileInput",
        &format!("<file><name>d</name><filemask>.*</filemask></file>{c}"),
        &["FileList"],
        &[],
    );
    ok(
        "LoadFileInput",
        &format!("<file><name>a.txt</name></file>{c}"),
        &["folder: \".\""],
        &[],
    );
    refused(
        "LoadFileInput",
        "<IsInFields>Y</IsInFields>",
        "incoming field",
    );
    refused("LoadFileInput", "<rownum>Y</rownum>", "row number");
    refused("LoadFileInput", "<encoding>MS932</encoding>", "UTF-8 only");
    refused("LoadFileInput", "", "0 file entries");
    refused("LoadFileInput", "<file><name/></file>", "no file");
    refused(
        "LoadFileInput",
        "<file><name>zip:x</name></file>",
        "archives",
    );
    refused(
        "LoadFileInput",
        "<file><name>a</name><exclude_filemask>x</exclude_filemask></file>",
        "exclude mask",
    );
    refused(
        "LoadFileInput",
        &format!("{file}{}", fields(&[&[("element_type", "content")]])),
        "without a name",
    );
    refused(
        "LoadFileInput",
        &format!("{file}{}", fields(&[&[("name", "x"), ("type", "Binary")]])),
        "binary",
    );
    refused("LoadFileInput", file, "no fields are read");
    refused(
        "LoadFileInput",
        &format!("{file}{}", fields(&[&[("name", "x")], &[("name", "y")]])),
        "same content",
    );
}

#[test]
fn get_file_names() {
    let body = |file: &str, extra: &str| format!("<file>{file}</file>{extra}");
    let folder = "<name>d</name>";
    for (ty, ours) in [
        ("only_folders", "Folders"),
        ("all_files", "All"),
        ("only_files", "Files"),
    ] {
        ok(
            "GetFileNames",
            &body(
                folder,
                &format!("<filter><filterfiletype>{ty}</filterfiletype></filter>"),
            ),
            &[&format!("types: {ours}"), "hop_columns: true"],
            &[],
        );
    }
    ok(
        "GetFileNames",
        &body(
            "<name>d</name><filemask>.*</filemask><exclude_filemask>x.*</exclude_filemask><include_subfolders>Y</include_subfolders><file_required>Y</file_required>",
            &tags(&[("rownum", "Y"), ("limit", "5")]),
        ),
        &["fail_if_none: true", "subfolders: true"],
        &["row number", "row limit"],
    );
    ok(
        "GetFileNames",
        &body(
            "<name>d</name><exclude_filemask>${X}</exclude_filemask>",
            "",
        ),
        &["${X}"],
        &[],
    );
    refused("GetFileNames", "<filefield>Y</filefield>", "incoming field");
    refused("GetFileNames", "", "no folder");
    refused("GetFileNames", "<file/><file/>", "no folder");
    let two = "<file><name>a</name></file><file><name>b</name></file>";
    ok("GetFileNames", two, &["Append", "Sort"], &[]);
    refused(
        "GetFileNames",
        &format!("{two}<raiseAnExceptionIfNoFile>Y</raiseAnExceptionIfNoFile>"),
        "only when all are empty",
    );
    refused("GetFileNames", "<file/>", "no folder");
    refused(
        "GetFileNames",
        &body("<name>d</name><exclude_filemask>(</exclude_filemask>", ""),
        "exclude mask",
    );
}

#[test]
fn rest_client() {
    let url = tag("url", "http://h/");
    ok_fed(
        "Rest",
        &format!(
            "{url}<method>POST</method><bodyField>a</bodyField><headers><header><name>A</name><field>a</field></header></headers>\
             <parameters><parameter><name>p</name><field>a</field></parameter><parameter/></parameters>\
             <result><name>out</name><code>c</code><response_time>t</response_time><response_header>h</response_header><binary>Y</binary></result>\
             <httpLogin>u</httpLogin><proxyHost>p</proxyHost><ignoreSsl>Y</ignoreSsl><connectionTimeout>5</connectionTimeout>"
        ),
        &["Http", "POST", "connect_timeout_ms: Some(5)"],
        &["not binary", "login", "proxy", "certificates"],
    );
    ok_fed(
        "Rest",
        "<urlInField>Y</urlInField><urlField>a</urlField><dynamicMethod>Y</dynamicMethod><methodFieldName>a</methodFieldName>",
        &["url_column: Some(\"a\")"],
        &[],
    );
    for (ty, ours) in [
        ("JSON", "content_type: None"),
        ("TEXT PLAIN", "text/plain"),
        ("XML", "application/xml"),
        ("TEXT XML", "text/xml"),
        ("XHTML", "xhtml"),
        ("FORM URLENCODED", "urlencoded"),
        ("OCTET STREAM", "octet"),
        ("ATOM XML", "atom"),
        ("SVG XML", "svg"),
        ("TEXT HTML", "text/html"),
    ] {
        ok_fed(
            "Rest",
            &format!("{url}<applicationType>{ty}</applicationType>"),
            &[ours],
            &[],
        );
    }
    ok_fed(
        "Rest",
        &format!("{url}<applicationType>X</applicationType>"),
        &[],
        &["sent as application/json"],
    );
    refused_fed(
        "Rest",
        &format!(
            "{url}<matrixParameters><matrixParameter><name>n</name><field>f</field></matrixParameter></matrixParameters>"
        ),
        "matrix",
        true,
    );
    refused_fed("Rest", "", "no URL", true);
    refused_fed(
        "Rest",
        "<urlInField>Y</urlInField>",
        "no field is set",
        true,
    );
    refused_fed(
        "Rest",
        &format!("{url}<dynamicMethod>Y</dynamicMethod>"),
        "method comes from",
        true,
    );
    refused_fed(
        "Rest",
        &format!("{url}<method>bad method</method>"),
        "not a valid HTTP method",
        true,
    );
    refused_fed(
        "Rest",
        &format!("{url}<readTimeout>-1</readTimeout>"),
        "millisecond",
        true,
    );
}

#[test]
fn http_client_and_post() {
    let url = tag("url", "http://h/");
    let lookup = "<lookup><arg><name>a</name><parameter>p</parameter></arg>\
        <arg><name>a</name><parameter>H</parameter><header>Y</header></arg><arg/>\
        <query><name>a</name><parameter>q</parameter></query></lookup>";
    let tail = "<result><name>x</name></result><httpLogin>u</httpLogin><proxyHost>p</proxyHost><ignoreSsl>Y</ignoreSsl>";
    ok_fed(
        "Http",
        &format!("{url}{lookup}{tail}"),
        &["Http"],
        &["login", "proxy", "ignore-SSL"],
    );
    ok_fed(
        "HttpPost",
        &format!("{url}{lookup}"),
        &["form_columns", "POST"],
        &[],
    );
    ok_fed(
        "HttpPost",
        &format!("{url}{lookup}<requestEntity>a</requestEntity>"),
        &["body_column: Some(\"a\")"],
        &["not sent"],
    );
    ok_fed(
        "Http",
        "<urlInField>Y</urlInField><urlField>a</urlField>",
        &["url_column"],
        &[],
    );
    refused_fed("Http", "", "no URL", true);
    refused_fed(
        "Http",
        "<urlInField>Y</urlInField>",
        "no field is set",
        true,
    );
    refused_fed(
        "HttpPost",
        &format!("{url}<postafile>Y</postafile>"),
        "posts a file",
        true,
    );
}

#[test]
fn set_variables() {
    ok_fed(
        "SetVariable",
        &fields(&[&[
            ("field_name", "a"),
            ("variable_name", "V"),
            ("default_value", "d"),
            ("variable_type", "ROOT_WORKFLOW"),
        ]]),
        &["SetVariables", "\"d\""],
        &["scope ROOT_WORKFLOW"],
    );
    refused_fed("SetVariable", "", "no variables", true);
    refused_fed(
        "SetVariable",
        &fields(&[&[("variable_name", "V")]]),
        "without a field",
        true,
    );
    refused_fed(
        "SetVariable",
        &fields(&[&[("field_name", "a")]]),
        "no variable name",
        true,
    );
}

#[test]
fn enhanced_json_output() {
    let out = "<operation_type>outputvalue</operation_type><outputValue>j</outputValue>";
    let key = "<key_fields><key_field><key_field_name>a</key_field_name></key_field></key_fields>";
    let col = |extra: &str| format!("<fields><field><name>a</name>{extra}</field></fields>");
    ok_fed(
        "EnhancedJsonOutput",
        &format!(
            "{out}{key}{}<jsonBloc>b</jsonBloc><use_arrays_with_single_instance>Y</use_arrays_with_single_instance><additional_fields><json_size_field>n</json_size_field></additional_fields>",
            col("<element>e</element>")
        ),
        &["JsonGroup", "array_single: true"],
        &[],
    );
    ok_fed(
        "EnhancedJsonOutput",
        &format!(
            "{out}<use_single_item_per_group>Y</use_single_item_per_group>{}",
            col("")
        ),
        &["single_item: true"],
        &[],
    );
    let bad = |body: &str, why: &str| refused_fed("EnhancedJsonOutput", body, why, true);
    bad(
        &format!("{out}<json_prittified>Y</json_prittified>"),
        "pretty",
    );
    bad(
        "<operation_type>outputvalue</operation_type>",
        "output value name",
    );
    bad("<outputValue>j</outputValue>", "combined output");
    bad(
        &format!("{out}<key_fields><key_field/></key_fields>"),
        "key has no name",
    );
    bad(
        &format!("{out}<fields><field/></fields>"),
        "field has no name",
    );
    bad(
        &format!("<operation_type>outputvalue</operation_type><outputValue>a</outputValue>{key}"),
        "differ from group keys",
    );
    bad(
        &format!(
            "{out}<use_single_item_per_group>Y</use_single_item_per_group><fields><field><name>a</name></field><field><name>a</name></field></fields>"
        ),
        "duplicate JSON elements",
    );
    bad(
        &format!(
            "{out}{}",
            col("<is_without_enclosing>Y</is_without_enclosing>")
        ),
        "must be fragments",
    );
    bad(
        &format!(
            "{out}<use_single_item_per_group>Y</use_single_item_per_group>{}",
            col("<is_without_enclosing>Y</is_without_enclosing><json_fragment>Y</json_fragment>")
        ),
        "single group item",
    );

    let file = |extra: &str, top: &str| {
        format!(
            "<operation_type>writetofile</operation_type><outputValue>j</outputValue>{top}<file><name>o</name><extention>json</extention>{extra}</file>"
        )
    };
    ok_fed(
        "EnhancedJsonOutput",
        &file("", ""),
        &["JsonGroupFile"],
        &["creates the output folder"],
    );
    ok_fed(
        "EnhancedJsonOutput",
        &format!(
            "{}{key}",
            file(
                "<create_parent_folder>Y</create_parent_folder>",
                "<newline_delimited>Y</newline_delimited><encoding>UTF-8</encoding>"
            )
        ),
        &["newline: true", "key_elements: [\"a\"]"],
        &[],
    );
    bad(&file("", "<addtoresult>Y</addtoresult>"), "to the result");
    bad(&file("", "<encoding>MS932</encoding>"), "UTF-8 only");
    bad(
        &file("", "<newline_delimited>Y</newline_delimited>"),
        "explicit UTF-8",
    );
    for flag in ["append", "split", "haspartno", "add_date", "add_time"] {
        bad(
            &file(&format!("<{flag}>Y</{flag}>"), ""),
            "not supported yet",
        );
    }
    bad(
        &file("<split_output_after>5</split_output_after>", ""),
        "splitting",
    );
    bad(
        "<operation_type>writetofile</operation_type><outputValue>j</outputValue>",
        "no JSON file settings",
    );
}

#[test]
fn mask_fields() {
    let mask = |p: &str| fields(&[&[("name", "a"), ("pattern", p)]]);
    ok_fed("MaskFields", &mask("seq"), &["Mask", "start: 5"], &[]);
    ok_fed("MaskFields", &mask("uuid"), &["uuid: true"], &[]);
    ok_fed("MaskFields", &mask("null"), &["Null"], &[]);
    ok_fed("MaskFields", &mask("empty"), &["Empty"], &[]);
    let bad = |p: &str, why: &str| refused_fed("MaskFields", &mask(p), why, true);
    bad("none", "was not found");
    bad("json", "not valid JSON");
    bad("start", "sequence start");
    bad("source", "value source");
    bad("token", "token OTHER");
    bad("db", "database table");
    bad("store", "storage OTHER");
    refused_fed(
        "MaskFields",
        &fields(&[&[("name", "a")]]),
        "no field has a masking pattern",
        true,
    );
}

#[test]
fn data_sets() {
    let named = |n: &str| tag("dataSetName", n);
    ok(
        "DataSetInput",
        &named("good"),
        &["CsvInput", "sets/g.csv"],
        &[],
    );
    ok("DataSetInput", &named("folder"), &["x/g.csv"], &[]);
    ok_fed(
        "DataSetOutput",
        &named("good"),
        &["CsvOutput", "Select"],
        &[],
    );
    refused("DataSetInput", "", "no data set");
    refused("DataSetInput", &named("none"), "was not found");
    refused("DataSetInput", &named("json"), "not valid JSON");
    refused("DataSetInput", &named("nofile"), "no CSV file name");
    refused("DataSetInput", &named("nofields"), "has no fields");
    refused("DataSetInput", &named("var"), "without a value");
}

#[test]
fn json_and_normalize_options() {
    let file = "<files><file><name>a.json</name></file></files>";
    let one = |name: &str, path: &str| fields(&[&[("name", name), ("path", path)]]);
    let body = |rest: &str| format!("{file}{rest}");
    for (flag, why) in [("IsInFields", "IsAFile"), ("readurl", "readurl")] {
        let extra = if why == "IsAFile" {
            "<IsAFile>Y</IsAFile>"
        } else {
            ""
        };
        refused(
            "JsonInput",
            &body(&format!("<{flag}>Y</{flag}>{extra}")),
            "only files",
        );
        refused(
            "JsonNormalizeInput",
            &body(&format!("<{flag}>Y</{flag}>")),
            "only files",
        );
    }
    ok(
        "JsonInput",
        &format!(
            "<files><file><name>d/**/a.json</name></file></files>{}<limit>5</limit>",
            one("n", "$.items[*].name")
        ),
        &["JsonInput"],
        &["row limit"],
    );
    refused("YamlInput", &body(&one("n", "a[0]")), "is not supported");
    ok("YamlInput", &body(&one("n", "k")), &["JsonInput"], &[]);
    refused("JsonInput", &body(&one("n", "nope")), "only paths like");
    refused("JsonInput", &body(""), "no fields are set");
    for (paths, why) in [
        (["$.a[*].x", "$.b[*].y"], "two arrays"),
        (["$.a[*].b[*].x", "$.a[*].c[*].y"], "two arrays inside"),
    ] {
        let two = fields(&[
            &[("name", "x"), ("path", paths[0])],
            &[("name", "y"), ("path", paths[1])],
        ]);
        refused("JsonInput", &body(&two), why);
    }

    let normalize = |rest: &str| body(rest);
    for (option, why) in [
        ("<fieldSeparator>/</fieldSeparator>", "field separator"),
        ("<maxFlattenDepth>2</maxFlattenDepth>", "depth limit"),
        ("<arrayHandling>EXPLODE</arrayHandling>", "array handling"),
        ("<recordPath>items</recordPath>", "record path"),
    ] {
        refused("JsonNormalizeInput", &normalize(option), why);
    }
    for (field, why) in [
        (one("", "a"), "without a name or path"),
        (one("n", "a[0]"), "not a dotted key"),
        (String::new(), "no fields are set"),
    ] {
        refused("JsonNormalizeInput", &normalize(&field), why);
    }
    let typed = fields(&[&[("name", "n"), ("path", "a.b"), ("type", "Integer")]]);
    ok(
        "JsonNormalizeInput",
        &format!(
            "<files><file><name>d/**/a.json</name></file></files>{typed}<recordPath>$.a.b[*]</recordPath>"
        ),
        &["a.b", "Rename"],
        &["cast step"],
    );
    ok(
        "JsonNormalizeInput",
        &normalize(&format!("{typed}<recordPath>$</recordPath>")),
        &["JsonInput"],
        &[],
    );
}

#[test]
fn parquet_output_options() {
    let body = |extra: &str| format!("<filename_base>out</filename_base>{extra}");
    for (codec, ext) in [
        ("SNAPPY", ".snappy"),
        ("GZIP", ".gz"),
        ("LZO", ".lzo"),
        ("BROTLI", ".br"),
        ("LZ4", ".lz4hadoop"),
        ("ZSTD", ".zstd"),
        ("LZ4_RAW", ".lz4raw"),
        ("UNCOMPRESSED", "parquet"),
    ] {
        let codec = tag("compression_codec", codec);
        ok_fed("ParquetFileOutput", &body(&codec), &[ext], &[]);
    }
    ok_fed(
        "ParquetFileOutput",
        &body(
            "<compression_codec>ZSTD</compression_codec><filename_compression_before_extension>Y</filename_compression_before_extension>",
        ),
        &["out.zstd.parquet"],
        &[],
    );
    for flag in [
        "filename_include_date",
        "filename_include_time",
        "filename_include_datetime",
    ] {
        let flag = tag(flag, "Y");
        refused_fed("ParquetFileOutput", &body(&flag), "not supported", true);
    }
    let numbered = format!(
        "{}{}{}",
        tag("filename_include_copy", "Y"),
        tag("filename_include_split", "Y"),
        tag("filename_split_size", "10")
    );
    ok_fed(
        "ParquetFileOutput",
        &body(&numbered),
        &["out-00-{split}.parquet", "rows_per_file: Some(10)"],
        &[],
    );
    refused_fed(
        "ParquetFileOutput",
        &body(&format!(
            "{}<copies>2</copies>",
            tag("filename_include_copy", "Y")
        )),
        "several copies",
        true,
    );
    refused_fed(
        "ParquetFileOutput",
        &body("<partition_fields><partition_field/></partition_fields>"),
        "partitioned",
        true,
    );
    let renamed = fields(&[
        &[("source_field", "a"), ("target_field", "b")],
        &[("source_field", "")],
    ]);
    ok_fed(
        "ParquetFileOutput",
        &body(&renamed),
        &["Select", "Rename"],
        &["add a cast step"],
    );
}

#[test]
fn parquet_and_excel_files() {
    refused(
        "ParquetFileInput",
        "<filename_field>f</filename_field>",
        "list the fields",
    );
    let renamed = fields(&[
        &[("source_field", "a"), ("target_field", "b")],
        &[("source_field", "")],
    ]);
    ok(
        "ParquetFileInput",
        &format!("<hoppin_file>a.parquet</hoppin_file>{renamed}"),
        &["ParquetInput", "Rename"],
        &["keeps the file's types"],
    );
    refused_fed(
        "TypeExitExcelWriterTransform",
        "<file><name>a</name><extention>xls</extention></file>",
        ".xlsx",
        true,
    );
    ok_fed(
        "TypeExitExcelWriterTransform",
        "<file><name>a</name><extention>xlsx</extention></file>",
        &["ExcelOutput"],
        &["not applied"],
    );
}

#[test]
fn select_values_type_changes() {
    let fields = |inner: &str| tag("fields", inner);
    let meta = |pairs: &[(&str, &str)]| fields(&tag("meta", &tags(pairs)));
    let change = |ty: &str, mask: &str, want: &str| {
        let body = meta(&[("name", "a"), ("type", ty), ("conversion_mask", mask)]);
        ok_fed("SelectValues", &body, &[want], &[]);
    };
    change("Number", "#,##0.0", "to_float(to_number");
    change("Integer", "#,##0", "to_integer(to_number");
    change("BigNumber", "#,##0", "to_number");
    change("Date", "yyyy-MM-dd", "hop_to_date");
    change("Date", "yyyy-MM-dd HH:mm", "hop_to_datetime");
    change("Timestamp", "yyyy-MM-dd", "hop_to_timestamp");
    change("String", "#,##0.00", "hop_to_string");
    change("String", "yyyy/MM/dd", "hop_to_string");
    for (rounding, func) in [
        ("half_up", "round("),
        ("up", "round_up("),
        ("down", "round_down("),
    ] {
        let body = meta(&[
            ("name", "a"),
            ("type", "String"),
            ("conversion_mask", "0.00"),
            ("roundingType", rounding),
        ]);
        ok_fed("SelectValues", &body, &[func], &[]);
    }
    ok_fed(
        "SelectValues",
        &meta(&[("name", "a"), ("type", "Vector")]),
        &["vector_text"],
        &[],
    );
    ok_fed(
        "SelectValues",
        &meta(&[("name", "a"), ("type", "Integer")]),
        &["hop_to_integer"],
        &[],
    );
    ok_fed(
        "SelectValues",
        &meta(&[
            ("name", "a"),
            ("rename", "b"),
            ("type", "Boolean"),
            ("conversion_mask", "x"),
        ]),
        &["Rename", "hop_to_boolean"],
        &[],
    );
    refused_fed(
        "SelectValues",
        &meta(&[("type", "String")]),
        "without a name",
        true,
    );
    refused_fed(
        "SelectValues",
        &meta(&[("name", "a"), ("type", "Serializable")]),
        "not supported",
        true,
    );

    let field = |pairs: &[(&str, &str)]| tag("field", &tags(pairs));
    let remove = tag("remove", &tag("name", "a"));
    ok_fed("SelectValues", &fields(&remove), &["Remove"], &[]);
    ok_fed("SelectValues", "", &["Pass"], &[]);
    let copies = [
        field(&[("name", "a"), ("length", "5")]),
        field(&[("name", "a"), ("rename", "b")]),
    ]
    .concat();
    ok_fed(
        "SelectValues",
        &fields(&copies),
        &["Calc"],
        &["field lengths"],
    );
    for (second, third, why) in [("b", "b", "multiple fields"), ("a", "z", "overwrite")] {
        let many = [
            field(&[("name", "c")]),
            field(&[("name", "c"), ("rename", second)]),
            field(&[("name", "a"), ("rename", third)]),
        ]
        .concat();
        refused_fed("SelectValues", &fields(&many), why, true);
    }
}

#[test]
fn avro_input_and_decode() {
    refused(
        "AvroFileInput",
        "<data_filename_field>f</data_filename_field>",
        "from field `f`",
    );
    refused(
        "AvroFileInput",
        "<hoppin_file>a.avro</hoppin_file><rows_limit>3</rows_limit>",
        "row limit",
    );
    ok(
        "AvroFileInput",
        "<hoppin_file>a.avro</hoppin_file><rows_limit>0</rows_limit>",
        &["Avro"],
        &[],
    );

    let field = |pairs: &[(&str, &str)]| tag("field", &tags(pairs));
    let list = |items: &[String]| tag("fields", &items.concat());
    let body = list(&[
        field(&[
            ("source_field", "a"),
            ("target_field_name", "b"),
            ("target_type", "Integer"),
            ("source_avro_type", "String"),
        ]),
        field(&[
            ("source_field", "when"),
            ("target_type", "Date"),
            ("target_format", "yyyy-MM-dd"),
            ("source_avro_type", "String"),
        ]),
        field(&[("source_field", "n"), ("target_type", "Number")]),
        field(&[("source_field", "ip"), ("target_type", "Internet Address")]),
    ]);
    ok_fed(
        "AvroDecode",
        &body,
        &["Cast", "Select", "Rename"],
        &["stays text", "whole record is not kept"],
    );
    for (items, why) in [
        (vec![field(&[("source_field", "a.b")])], "nested field"),
        (
            vec![field(&[("source_field", "a"), ("target_type", "Vector9")])],
            "is not supported",
        ),
        (vec![], "no fields to decode"),
    ] {
        refused_fed("AvroDecode", &list(&items), why, true);
    }
}

#[test]
fn avro_output_options() {
    let field = |pairs: &[(&str, &str)]| tag("field", &tags(pairs));
    let body = |extra: &str, items: &[String]| format!("{extra}{}", tag("fields", &items.concat()));
    let one = [field(&[("name", "a")])];
    for (avrotype, cast) in [
        ("Int", "Integer"),
        ("Double", "Decimal"),
        ("String", "String"),
        ("Boolean", "Boolean"),
    ] {
        let items = [field(&[
            ("name", "a"),
            ("avroname", "$.z"),
            ("avrotype", avrotype),
        ])];
        ok_fed(
            "AvroOutput",
            &body(
                "<filename>o</filename><compressiontype>snappy</compressiontype>",
                &items,
            ),
            &["o.avro", "snappy", cast],
            &["schema follows the columns"],
        );
    }
    ok_fed(
        "AvroOutput",
        &body("<filename>o.avro</filename>", &one),
        &["o.avro"],
        &[],
    );
    for (extra, why) in [
        ("<output_type>Field</output_type>", "to a file"),
        ("<split>Y</split>", "`split`"),
        ("", "no file name"),
        (
            "<filename>o</filename><compressiontype>bzip2</compressiontype>",
            "compression `bzip2`",
        ),
    ] {
        refused_fed("AvroOutput", &body(extra, &one), why, true);
    }
    for (items, why) in [
        (vec![field(&[("avroname", "x")])], "without a name"),
        (
            vec![field(&[("name", "a"), ("avroname", "x.y")])],
            "nested field",
        ),
        (
            vec![field(&[("name", "a"), ("avrotype", "Map")])],
            "Avro type `Map`",
        ),
        (vec![], "no fields to write"),
    ] {
        refused_fed(
            "AvroOutput",
            &body("<filename>o</filename>", &items),
            why,
            true,
        );
    }
}

#[test]
fn csv_input_field_types_and_what_is_said_about_them() {
    let field = |pairs: &[(&str, &str)]| tag("field", &tags(pairs));
    let body = format!(
        "<filename>a.csv</filename>{}",
        tag(
            "fields",
            &[
                field(&[("name", "i"), ("type", "Integer")]),
                field(&[("name", "n"), ("type", "Number")]),
                field(&[("name", "d"), ("type", "Date"), ("format", "yyyy-MM-dd")]),
                field(&[("name", "b"), ("type", "Binary")]),
                field(&[("name", "s")]),
            ]
            .concat()
        )
    );
    ok(
        "CSVInput",
        &body,
        &["Cast", "Calc"],
        &["for b are not applied", "may differ from Hop"],
    );
    ok(
        "CSVInput",
        "<filename>a.csv</filename>",
        &["CsvInput"],
        &["may differ from Hop"],
    );
    refused(
        "CSVInput",
        "<filename>a.csv</filename><filename_field>f</filename_field>",
        "file names from a field",
    );
    refused("CSVInput", "", "no file name");
}
