use super::*;

/// A size reads back as written.
#[kani::proof]
#[kani::unwind(6)]
fn a_varint_reads_back() {
    let v: u32 = kani::any();
    kani::assume(v < 1 << 28);
    let mut out = Vec::new();
    push_varint(&mut out, v);
    let mut pos = 0;
    assert!(varint(&out, &mut pos, 4) == Some(v));
    assert!(pos == out.len());
}
