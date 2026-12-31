use super::*;

/// Where [`crate::parse::Parser`] stands after each byte, written on its own:
/// whether a quoted value is open after `line`, and how many of its values
/// are exactly `""`.
fn as_parsed(line: &[u8], delimiter: u8, quote: u8, open: bool) -> (bool, usize) {
    #[derive(Clone, Copy, PartialEq)]
    enum At {
        Start,
        Unquoted,
        /// Inside quotes; whether nothing was read yet since a start here.
        Quoted(bool),
        Quote(bool),
    }
    let mut at = if open { At::Quoted(false) } else { At::Start };
    let mut empty = 0;
    for &b in line {
        let ends = b == delimiter || b == b'\r' || b == b'\n';
        at = match at {
            At::Start if b == quote => At::Quoted(true),
            At::Start | At::Unquoted if ends => At::Start,
            At::Start | At::Unquoted => At::Unquoted,
            At::Quoted(fresh) if b == quote => At::Quote(fresh),
            At::Quoted(_) => At::Quoted(false),
            At::Quote(_) if b == quote => At::Quoted(false),
            At::Quote(fresh) if ends => {
                empty += usize::from(fresh);
                At::Start
            }
            At::Quote(_) => At::Unquoted,
        };
    }
    if at == At::Quote(true) {
        empty += 1;
    }
    (matches!(at, At::Quoted(_)), empty)
}

const LINE: usize = 6;

/// One line as `read_until(b'\n')` gives it.
fn any_line(bytes: &[u8; LINE]) -> &[u8] {
    let len: usize = kani::any();
    kani::assume(len >= 1 && len <= LINE);
    for &b in &bytes[..len - 1] {
        kani::assume(b != b'\n');
    }
    &bytes[..len]
}

/// The line rewriter and the CSV parser agree on which quotes open a value.
#[kani::proof]
#[kani::unwind(8)]
fn open_quotes_are_the_parsers() {
    let bytes: [u8; LINE] = kani::any();
    let line = any_line(&bytes);
    let open: bool = kani::any();
    assert!(open_after(line, b',', b'"', open) == as_parsed(line, b',', b'"', open).0);
}

/// Exactly the values written `""` are marked.
#[kani::proof]
#[kani::unwind(8)]
fn every_quoted_empty_value_is_marked() {
    let bytes: [u8; LINE] = kani::any();
    let line = any_line(&bytes);
    let open: bool = kani::any();
    let marked = mark(line, b"\"Q\"", b',', b'"', open);
    assert!(marked.len() == line.len() + as_parsed(line, b',', b'"', open).1);
}
