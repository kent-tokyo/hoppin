use super::*;

#[test]
fn rc4_known_answer() {
    // RFC 6229 is for longer keys; this is the classic "Key"/"Plaintext" vector.
    let mut data = *b"Plaintext";
    Rc4::new(b"Key").apply(&mut data);
    assert_eq!(data, [0xBB, 0xF3, 0x16, 0xE8, 0xD9, 0x40, 0xAF, 0x0A, 0xD3]);
}
