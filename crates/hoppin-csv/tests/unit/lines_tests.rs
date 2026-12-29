use super::*;

#[test]
fn a_long_separator_is_not_split_inside_quotes() {
    let read = |input: &str| {
        let mut out = String::new();
        Lines::new(input.as_bytes(), Some("||".into()), None, None, b',', b'"')
            .read_to_string(&mut out)
            .unwrap();
        out.replace('\u{1f}', "^")
    };
    assert_eq!(read("a||\"b||c\"||d\n"), "a^\"b||c\"^d\n");
    // Doubled quotes, a value over two lines, and a quote inside a value.
    assert_eq!(read("\"x\"\"||\"||y\n"), "\"x\"\"||\"^y\n");
    assert_eq!(read("\"a\n||\"||b\n"), "\"a\n||\"^b\n");
    assert_eq!(read("5\" pipe||1\n"), "5\" pipe^1\n");
}

/// A quote inside a value that is not quoted is an ordinary character, so
/// the lines after it are still rows of their own.
#[test]
fn a_quote_inside_a_value_opens_no_quoted_field() {
    let read = |input: &str| {
        let mut out = String::new();
        Lines::new(
            input.as_bytes(),
            None,
            Some(2),
            Some("Q".into()),
            b',',
            b'"',
        )
        .read_to_string(&mut out)
        .unwrap();
        out
    };
    assert_eq!(read("5\" pipe,1\n\n\"\",2\n"), "5\" pipe,1\n,\n\"Q\",2\n");
    assert_eq!(read("a,6\"\n\nb,\"\"\n"), "a,6\"\n,\nb,\"Q\"\n");
    // Inside a quoted value nothing is rewritten.
    assert_eq!(read("\"a\n\n\"\",\"\"\",1\n"), "\"a\n\n\"\",\"\"\",1\n");
}

/// Whatever the input, rewriting for `quoted-empty` and `blank-row-columns`
/// changes no value: parsed again, only the marks and the empty rows differ.
#[test]
fn rewriting_changes_no_value() {
    let parse = |input: &[u8]| -> Vec<Vec<String>> {
        csv::ReaderBuilder::new()
            .has_headers(false)
            .flexible(true)
            .from_reader(input)
            .records()
            .map(|r| r.unwrap().iter().map(str::to_string).collect::<Vec<_>>())
            .filter(|r| r.iter().any(|f| !f.is_empty() && f != "Q"))
            .map(|r| {
                r.into_iter()
                    .map(|f| if f == "Q" { String::new() } else { f })
                    .collect()
            })
            .collect()
    };
    const PIECES: [&str; 8] = [",", "\"", "\"\"", "\n", "\r\n", "a", " ", "名"];
    let mut state = 0x2545_f491_4f6c_dd1du64;
    let mut below = move |n: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % n as u64) as usize
    };
    for _ in 0..30_000 {
        let input: String = (0..below(16))
            .map(|_| PIECES[below(PIECES.len())])
            .collect();
        let mut out = Vec::new();
        Lines::new(
            input.as_bytes(),
            None,
            Some(2),
            Some("Q".into()),
            b',',
            b'"',
        )
        .read_to_end(&mut out)
        .unwrap();
        assert_eq!(parse(&out), parse(input.as_bytes()), "{input:?}");
    }
}
