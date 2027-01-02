use apache_avro::Reader;
#[derive(serde::Deserialize)]
struct Row {
    id: i32,
}
fn main() {
    let raw = std::fs::read(std::env::args().nth(1).unwrap()).unwrap();
    let head = raw.len() - 18 - 19;
    let (header, blocks) = raw.split_at(head);
    assert_eq!(&blocks[..2], &[0, 0]);
    let mut many = header.to_vec();
    for _ in 0..10000 {
        many.extend(&blocks[..18]);
    }
    many.extend(&blocks[18..]);
    let ids = Reader::new(many.as_slice())
        .unwrap()
        .into_deser_iter::<Row>()
        .map(|r| r.unwrap().id)
        .collect::<Vec<_>>();
    assert_eq!(ids, vec![42]);
    assert_eq!(
        Reader::new(many.as_slice())
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
            .len(),
        1
    );
    println!("10000 empty blocks then 42: ok");
    for index in [head + 2, head + 21] {
        let mut bad = raw.clone();
        bad[index] ^= 1;
        let err = Reader::new(bad.as_slice())
            .unwrap()
            .next()
            .unwrap()
            .unwrap_err();
        assert!(
            Reader::new(bad.as_slice())
                .unwrap()
                .into_deser_iter::<Row>()
                .next()
                .unwrap()
                .is_err()
        );
        println!("bad marker at {index}: {err}");
    }
}
