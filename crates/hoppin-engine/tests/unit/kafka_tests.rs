use super::*;

#[test]
fn servers_are_listed() {
    assert_eq!(
        servers(" a:9092, b:9093 ,").unwrap(),
        vec!["a:9092".to_string(), "b:9093".to_string()]
    );
    assert!(servers(" , ").unwrap_err().contains("servers"));
}

#[test]
fn unreachable_server_is_reported() {
    let e = KafkaSource::open(
        "k",
        KafkaInputOptions {
            servers: "127.0.0.1:1".into(),
            topic: "t".into(),
            ..Default::default()
        },
    )
    .err()
    .unwrap();
    assert!(e.contains("Kafka at 127.0.0.1:1"), "{e}");
}
