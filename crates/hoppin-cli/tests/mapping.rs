//! Hop Simple mapping: the sub-pipeline placed inline.

use std::process::Command;

fn hoppin(args: &[&str]) -> (Option<i32>, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .args(args)
        .output()
        .unwrap();
    (
        out.status.code(),
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

#[test]
fn import_hop_simple_mapping_inline() {
    let dir = std::env::temp_dir().join(format!("hoppin-mapping-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("child.hpl"),
        r#"<pipeline><info><name>child</name></info>
<order>
<hop><from>in</from><to>add</to><enabled>Y</enabled></hop>
<hop><from>add</from><to>out</to><enabled>Y</enabled></hop>
</order>
<transform><name>in</name><type>MappingInput</type></transform>
<transform><name>add</name><type>Constant</type><fields><field><name>c</name><type>String</type><nullif>x</nullif></field></fields></transform>
<transform><name>out</name><type>MappingOutput</type></transform>
</pipeline>"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("parent.hpl"),
        r#"<pipeline><info><name>parent</name></info>
<order>
<hop><from>grid</from><to>map</to><enabled>Y</enabled></hop>
<hop><from>map</from><to>csv</to><enabled>Y</enabled></hop>
</order>
<transform><name>grid</name><type>DataGrid</type><fields><field><name>first</name><type>String</type></field></fields>
<data><line><item>a</item></line><line><item>b</item></line></data></transform>
<transform><name>map</name><type>SimpleMapping</type><filename>${Internal.Entry.Current.Folder}/child.hpl</filename>
<mappings>
<input><mapping><connector><child>name</child><parent>first</parent></connector><main_path>Y</main_path><rename_on_output>Y</rename_on_output></mapping></input>
<output><mapping><connector><child>c</child><parent>added</parent></connector><main_path>Y</main_path></mapping></output>
<parameters><inherit_all_vars>Y</inherit_all_vars></parameters>
</mappings></transform>
<transform><name>csv</name><type>TextFileOutput</type><format>Unix</format><separator>,</separator><enclosure>"</enclosure><header>Y</header><file><name>${Internal.Entry.Current.Folder}/out</name><extention>csv</extention></file><fields/></transform>
</pipeline>"#,
    )
    .unwrap();
    let (code, out, err) = hoppin(&["hop", "import", dir.join("parent.hpl").to_str().unwrap()]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(out.contains("placed inline"), "{out}{err}");
    let (code, out, err) = hoppin(&["run", dir.join("parent.hoppin.toml").to_str().unwrap()]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(
        std::fs::read_to_string(dir.join("out.csv")).unwrap(),
        "first,added\na,x\nb,x\n"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
