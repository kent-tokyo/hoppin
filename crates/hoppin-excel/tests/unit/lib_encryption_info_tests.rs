use std::io::Write as _;

#[test]
fn an_oversized_encryption_header_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    for (size, ok) in [(2 * 1024, true), (100 * 1024, false)] {
        let path = dir.path().join(format!("{size}.xlsx"));
        let mut file = cfb::create(&path).unwrap();
        let mut stream = file.create_stream("/EncryptionInfo").unwrap();
        stream.write_all(&vec![0; size]).unwrap();
        drop(stream);
        file.flush().unwrap();
        assert_eq!(super::check_encryption_info(&path).is_ok(), ok);
    }
}
