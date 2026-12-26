use super::*;

#[test]
fn strict_reports_offset_and_line() {
    // "あ\nい" in CP932 followed by a lone lead byte 0x82 and ASCII.
    let mut bytes = b"\x82\xA0\n\x82\xA2".to_vec();
    bytes.extend_from_slice(b"\n\x82");
    let err = decode_strict(&bytes, TextEncoding::ShiftJis).unwrap_err();
    assert_eq!(err.line, 3);
    assert_eq!(err.offset, 6);
    assert!(err.to_string().contains("line 3"), "{err}");
}

#[test]
fn invalid_utf8_mid_file() {
    let bytes = b"a,b\n1,\xFF\xFE\n".to_vec();
    let err = decode_strict(&bytes, TextEncoding::Utf8).unwrap_err();
    assert_eq!(err.offset, 6);
    assert_eq!(err.line, 2);
    assert_eq!(err.bytes, vec![0xFF]);
}

#[test]
fn replace_mode_counts_errors() {
    let bytes = b"ok\n\xFF\nok\n\xFE\n".to_vec();
    let mut r = DecodeReader::new(&bytes[..], TextEncoding::Utf8, ErrorMode::Replace);
    let mut s = String::new();
    r.read_to_string(&mut s).unwrap();
    assert_eq!(s, "ok\n\u{FFFD}\nok\n\u{FFFD}\n");
    assert_eq!(r.error_count(), 2);
    assert_eq!(r.errors()[0].line, 2);
    assert_eq!(r.errors()[1].line, 4);
}

#[test]
fn bom_is_removed() {
    let s = decode_strict(b"\xEF\xBB\xBF\xE5\xA3\xB2", TextEncoding::Utf8Bom).unwrap();
    assert_eq!(s, "売");
    let s = decode_strict(b"\xEF\xBB\xBF\xE5\xA3\xB2", TextEncoding::Utf8).unwrap();
    assert_eq!(s, "売");
    let s = decode_strict(b"\xFF\xFE\xF2\x58", TextEncoding::Utf16Le).unwrap();
    assert_eq!(s, "売");
}

#[test]
fn streaming_across_buffer_boundaries() {
    // A multi-byte character split across reads must decode correctly.
    let text = "売上明細表,金額\n".repeat(20_000);
    let (bytes, _, _) = encoding_rs::SHIFT_JIS.encode(&text);
    struct Trickle<'a>(&'a [u8]);
    impl Read for Trickle<'_> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let n = buf.len().min(7).min(self.0.len());
            buf[..n].copy_from_slice(&self.0[..n]);
            self.0 = &self.0[n..];
            Ok(n)
        }
    }
    let mut r = DecodeReader::new(Trickle(&bytes), TextEncoding::ShiftJis, ErrorMode::Strict);
    let mut out = String::new();
    r.read_to_string(&mut out).unwrap();
    assert_eq!(out, text);
    assert_eq!(r.bytes_read(), bytes.len() as u64);
}

#[test]
fn truncated_tail_is_an_error() {
    let err = decode_strict(b"abc\x82", TextEncoding::ShiftJis).unwrap_err();
    assert_eq!(err.offset, 3);
}
