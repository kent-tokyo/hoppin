//! `kafka-input` / `kafka-output` and the Hop Kafka import.
//!
//! The round trip runs against a real broker only when
//! `HOPPIN_TEST_KAFKA_SERVERS` is set (`localhost:9092`); it creates a topic
//! named `hoppin-test-<pid>-<time>`.

use std::path::PathBuf;
use std::process::Command;

fn hoppin(dir: &PathBuf, args: &[&str]) -> (Option<i32>, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_hoppin"))
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap();
    (
        out.status.code(),
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hoppin-kafka-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn settings_are_checked() {
    let dir = temp("check");
    std::fs::write(
        dir.join("p.toml"),
        r#"
[[steps]]
name = "g"
type = "data-grid"
columns = ["t", "m"]
rows = [["a", "1"]]
[[steps]]
name = "k"
type = "kafka-output"
servers = "localhost:9092"
topic = "x"
topic-column = "t"
message = "m"
"#,
    )
    .unwrap();
    let (code, out, err) = hoppin(&dir, &["run", "p.toml"]);
    assert_ne!(code, Some(0));
    assert!(
        err.contains("give `topic` or `topic-column`, not both"),
        "{out}{err}"
    );
    std::fs::write(
        dir.join("p.toml"),
        "[[steps]]\nname = \"k\"\ntype = \"kafka-input\"\nservers = \"localhost:9092\"\ntopic = \"x\"\nfrom = \"start\"\n[[steps]]\nname = \"o\"\ntype = \"csv-output\"\nfile = \"o.csv\"\n",
    )
    .unwrap();
    let (code, out, err) = hoppin(&dir, &["run", "p.toml"]);
    assert_ne!(code, Some(0));
    assert!(
        err.contains("`from` is \"earliest\" or \"latest\""),
        "{out}{err}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A Kafka consumer whose sub-pipeline only passes the records on becomes
/// a `kafka-input` with Hop's field names; the producer a `kafka-output`.
#[test]
fn import_hop_consumer_and_producer() {
    let dir = temp("import");
    std::fs::write(
        dir.join("sub.hpl"),
        r#"<pipeline><info><name>sub</name></info><order>
<hop><from>Get records</from><to>Out</to><enabled>Y</enabled></hop></order>
<transform><name>Get records</name><type>Injector</type><fields>
<field><name>key</name><type>String</type></field>
<field><name>message</name><type>String</type></field>
<field><name>offset</name><type>Integer</type></field>
</fields></transform>
<transform><name>Out</name><type>Dummy</type></transform>
</pipeline>"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("read.hpl"),
        r#"<pipeline><info><name>read</name></info><order>
<hop><from>Kafka Consumer</from><to>out</to><enabled>Y</enabled></hop></order>
<transform><name>Kafka Consumer</name><type>KafkaConsumer</type>
<topic>orders</topic><consumerGroup>g1</consumerGroup>
<pipelinePath>${Internal.Entry.Current.Folder}/sub.hpl</pipelinePath>
<subTransform>Out</subTransform><stopWhenIdle>Y</stopWhenIdle><maxIdleTimeMs>2000</maxIdleTimeMs>
<directBootstrapServers>${BOOTSTRAP_SERVERS}</directBootstrapServers>
<OutputField kafkaName="key" type="String">Key</OutputField>
<OutputField kafkaName="message" type="String">Message</OutputField>
<advancedConfig><option property="auto.offset.reset" value="latest"/><option property="ssl.key.password" value=""/></advancedConfig>
</transform>
<transform><name>out</name><type>TextFileOutput</type><separator>,</separator><header>Y</header>
<file><name>${Internal.Entry.Current.Folder}/got</name><extention>csv</extention></file>
<fields><field><name>Key</name></field><field><name>Message</name></field></fields></transform>
</pipeline>"#,
    )
    .unwrap();
    let (code, out, err) = hoppin(&dir, &["hop", "import", "read.hpl"]);
    assert_eq!(code, Some(0), "{out}{err}");
    let toml = std::fs::read_to_string(dir.join("read.hoppin.toml")).unwrap();
    for want in [
        "type = \"kafka-input\"",
        "topic = \"orders\"",
        "from = \"latest\"",
        "idle-ms = 2000",
        "columns = [\"topic\", \"partition\", \"offset\", \"timestamp\"]",
        "columns = { key = \"Key\", message = \"Message\" }",
    ] {
        assert!(toml.contains(want), "{want}\n{toml}");
    }
    assert!(out.contains("no consumer group"), "{out}");
    // The sub-pipeline itself: its rows come as result rows.
    let (code, out, err) = hoppin(&dir, &["hop", "import", "sub.hpl"]);
    assert_eq!(code, Some(0), "{out}{err}");
    let toml = std::fs::read_to_string(dir.join("sub.hoppin.toml")).unwrap();
    assert!(toml.contains("type = \"from-result\""), "{toml}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn round_trip_on_a_broker() {
    let Ok(servers) = std::env::var("HOPPIN_TEST_KAFKA_SERVERS") else {
        eprintln!("skipping: set HOPPIN_TEST_KAFKA_SERVERS=localhost:9092 to run against a broker");
        return;
    };
    let topic = format!(
        "hoppin-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()
    );
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let client = rskafka::client::ClientBuilder::new(vec![servers.clone()])
            .build()
            .await
            .unwrap();
        client
            .controller_client()
            .unwrap()
            .create_topic(&topic, 2, 1, 10_000)
            .await
            .unwrap();
    });
    let dir = temp("broker");
    std::fs::write(
        dir.join("send.toml"),
        format!(
            r#"
[[steps]]
name = "g"
type = "data-grid"
columns = ["k", "v"]
rows = [["a", "東京"], ["b", "2"], ["", "3"]]
[[steps]]
name = "send"
type = "kafka-output"
servers = "{servers}"
topic = "{topic}"
key = "k"
message = "v"
"#
        ),
    )
    .unwrap();
    std::fs::write(
        dir.join("read.toml"),
        format!(
            r#"
[[steps]]
name = "read"
type = "kafka-input"
servers = "{servers}"
topic = "{topic}"
idle-ms = 1500
[[steps]]
name = "sort"
type = "sort"
columns = ["message"]
[[steps]]
name = "pick"
type = "select"
columns = ["key", "message"]
[[steps]]
name = "out"
type = "csv-output"
file = "got.csv"
"#
        ),
    )
    .unwrap();
    let (code, out, err) = hoppin(&dir, &["run", "send.toml"]);
    assert_eq!(code, Some(0), "{out}{err}");
    let (code, out, err) = hoppin(&dir, &["run", "read.toml"]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert_eq!(
        std::fs::read_to_string(dir.join("got.csv")).unwrap(),
        "key,message\nb,2\n,3\na,東京\n"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
