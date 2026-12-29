use super::*;

#[test]
fn a_separator_inside_a_text_moves_no_border() {
    let text = |s: &str| Value::Text(s.into());
    let (a, b) = (text("a\u{1f}tb"), text("c"));
    let (c, d) = (text("a"), text("b\u{1f}tc"));
    assert_ne!(key_text(&[&a, &b]), key_text(&[&c, &d]));
}

/// What the Lean model of `formal/keys/` is compared with.
#[test]
fn key_cases() {
    use std::fmt::Write as _;
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    let mut below = move |n: u64| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state % n
    };
    let letters = ['a', 'b', 't', 'n', '\u{1f}', '\0', ' ', '名', '😀'];
    let codes = |s: &str| {
        s.chars()
            .map(|c| (c as u32).to_string())
            .collect::<Vec<_>>()
            .join(",")
    };
    let mut cases = String::new();
    for _ in 0..12000 {
        let mut values = Vec::new();
        let mut items = Vec::new();
        for _ in 0..below(4) {
            let (value, tag, body) = match below(4) {
                0 => (Value::Null, '\0', String::new()),
                1 => {
                    let n = below(1000) as i64 - 500;
                    (Value::Int(n), 'n', n.to_string())
                }
                _ => {
                    let s: String = (0..below(5))
                        .map(|_| letters[below(letters.len() as u64) as usize])
                        .collect();
                    (Value::Text(s.clone()), 't', s)
                }
            };
            values.push(value);
            items.push(codes(&format!("{tag}{body}")));
        }
        let key = key_text(&values.iter().collect::<Vec<_>>());
        writeln!(cases, "{}\t{}", items.join(";"), codes(&key)).unwrap();
    }
    if let Ok(file) = std::env::var("HOPPIN_KEY_CASES") {
        std::fs::write(file, cases).unwrap();
    }
}
