use super::*;
use std::io::Cursor;

#[test]
fn validates_bytes_across_chunks_and_never_swallows_a_mismatch() {
    let input = b"code\n00123\n";
    let digest: [u8; 32] = Sha256::digest(input).into();
    let mut reader = VerifiedReader::new(Cursor::new(input), digest, Some(input.len() as u64));
    assert_eq!(reader.read(&mut []).unwrap(), 0);
    let mut data = Vec::new();
    reader.read_to_end(&mut data).unwrap();
    assert_eq!(data, input);
    assert_eq!(reader.read(&mut [0; 1]).unwrap(), 0);
    for (expected, size) in [([0u8; 32], None), (digest, Some(1)), (digest, Some(99))] {
        let mut reader = VerifiedReader::new(Cursor::new(input), expected, size);
        assert!(reader.read_to_end(&mut Vec::new()).is_err());
        assert!(reader.read(&mut [0; 1]).is_err());
    }
}
