use super::*;

fn wide(s: &str) -> Vec<u8> {
    let mut v = (s.encode_utf16().count() as u32).to_le_bytes().to_vec();
    v.extend(s.encode_utf16().flat_map(u16::to_le_bytes));
    v
}

#[test]
fn extra_field_is_dropped() {
    let mut body = vec![0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0];
    body.extend(wide("rId1"));
    body.extend(wide("Sheet1"));
    let mut rec = Vec::new();
    push_varint(&mut rec, BRT_BUNDLE_SH);
    push_varint(&mut rec, body.len() as u32);
    rec.extend(&body);
    let fixed = fix_workbook(&rec).unwrap();
    let mut pos = 0;
    assert_eq!(varint(&fixed, &mut pos, 2), Some(BRT_BUNDLE_SH));
    let len = varint(&fixed, &mut pos, 4).unwrap() as usize;
    assert!(standard(&fixed[pos..pos + len]));
    assert_eq!(len, body.len() - 4);
    // A standard record is left alone.
    assert_eq!(fix_workbook(&fixed), None);
}
