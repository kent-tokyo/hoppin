use super::*;

const SHEET: &str = concat!(
    "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n",
    "<worksheet xmlns=\"urn:x\" xmlns:x14ac=\"urn:y\"><cols>",
    "<col min=\"2\" max=\"3\" hidden=\"1\"/></cols><sheetData>",
    "<row r=\"1\" x14ac:dyDescent=\"0.2\"><c r=\"A1\" t=\"s\"><v>0</v></c>",
    "<c r=\"B1\"><f>A1&amp;\"x\"</f></c><c r=\"C1\"><f>1</f><v></v></c></row>",
    "<row r='3' hidden='true'><c r=\"A3\" t=\"inlineStr\"><is><t>売上 &lt; 1</t></is></c>",
    "<c r=\"B3\"/></row><x:row hidden=\"1\"></x:row></sheetData>",
    "<mergeCells count=\"1\"><mergeCell ref=\"A1:B2\"/></mergeCells></worksheet>"
);

/// Reads a few bytes at a time, so tokens are split between reads.
struct Slow<'a>(&'a [u8], usize);

impl Read for Slow<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.1.min(buf.len()).min(self.0.len());
        buf[..n].copy_from_slice(&self.0[..n]);
        self.0 = &self.0[n..];
        Ok(n)
    }
}

/// Whether the fast scan answered; it must then agree with the parser.
fn agrees(xml: &[u8], step: usize) -> bool {
    let Some(fast) = crate::layout_fast::scan(Slow(xml, step)) else {
        return false;
    };
    let full = parse_sheet(xml);
    // The hidden rows are a set, so their order says nothing.
    let parts = |l: Layout| {
        let mut rows: Vec<u32> = l.hidden_rows.into_iter().collect();
        rows.sort_unstable();
        (
            format!("{:?}", l.merged),
            rows,
            l.hidden_cols,
            l.formulas_without_value,
        )
    };
    assert_eq!(
        Some(parts(fast)),
        full.map(parts),
        "{}",
        String::from_utf8_lossy(xml)
    );
    true
}

#[test]
fn fast_scan_reads_a_plain_sheet() {
    for step in [1, 2, 3, 7, 4096] {
        assert!(agrees(SHEET.as_bytes(), step));
    }
    let layout = crate::layout_fast::scan(SHEET.as_bytes()).unwrap();
    assert_eq!(layout.formulas_without_value, 2);
    assert_eq!(layout.hidden_cols, [1, 2]);
    assert_eq!(layout.merged.len(), 1);
}

#[test]
fn fast_scan_never_disagrees_on_damaged_sheets() {
    const PIECES: [&[u8]; 24] = [
        b"<",
        b">",
        b"/",
        b"&",
        b";",
        b"\"",
        b"'",
        b"=",
        b" ",
        b"\t",
        b"!",
        b"?",
        b":",
        b"a",
        b"1",
        b"<!--",
        b"-->",
        b"<![CDATA[",
        b"</c>",
        b"<v>",
        b"</v>",
        b"<f/>",
        b"&amp;",
        b"\xff",
    ];
    // A fixed pseudo-random sequence, the same on every run.
    let mut state = 0x2545_f491_4f6c_dd1du64;
    let mut next = move |n: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % n as u64) as usize
    };
    let mut answered = 0;
    for _ in 0..60_000 {
        let mut xml = SHEET.as_bytes().to_vec();
        for _ in 0..1 + next(4) {
            let at = next(xml.len());
            match next(3) {
                0 => {
                    xml.remove(at);
                }
                1 => {
                    let piece = PIECES[next(PIECES.len())];
                    xml.splice(at..at, piece.iter().copied());
                }
                _ => {
                    let piece = PIECES[next(PIECES.len())];
                    xml.splice(at..at + 1, piece.iter().copied());
                }
            }
        }
        answered += usize::from(agrees(&xml, 1 + next(64)));
    }
    assert!(answered > 1_000, "{answered}");
}

#[test]
fn refs() {
    assert_eq!(parse_ref("A1"), Some((0, 0)));
    assert_eq!(parse_ref("$AB$12"), Some((11, 27)));
    assert_eq!(
        parse_range("B2:C4"),
        Some(Merge {
            first_row: 1,
            last_row: 3,
            first_col: 1,
            last_col: 2
        })
    );
    assert_eq!(
        resolve("xl", "worksheets/sheet1.xml"),
        "xl/worksheets/sheet1.xml"
    );
    assert_eq!(resolve("xl", "/xl/worksheets/s.xml"), "xl/worksheets/s.xml");
    assert_eq!(resolve("xl/a", "../b.xml"), "xl/b.xml");
}

#[test]
fn fill_and_drop() {
    let mut f = MergeFill::new(vec![Merge {
        first_row: 0,
        last_row: 1,
        first_col: 0,
        last_col: 1,
    }]);
    let mut r0 = vec![Cell::Text("a".into()), Cell::Null, Cell::Int(1)];
    f.apply(0, &mut r0);
    assert_eq!(r0[1], Cell::Text("a".into()));
    let mut r1 = vec![Cell::Null, Cell::Null, Cell::Int(2)];
    f.apply(1, &mut r1);
    assert_eq!(r1[0], Cell::Text("a".into()));
    let mut r2 = vec![Cell::Null];
    f.apply(2, &mut r2);
    assert!(r2[0].is_null());
    let mut cells = vec![Cell::Int(1), Cell::Int(2), Cell::Int(3)];
    drop_columns(&mut cells, &[1]);
    assert_eq!(cells, vec![Cell::Int(1), Cell::Int(3)]);
}
