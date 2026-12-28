use super::*;

fn summary(text: &str) -> Vec<(String, usize)> {
    layout(text, None, None)
        .unwrap()
        .into_iter()
        .map(|f| (f.name.unwrap_or_default(), f.width))
        .collect()
}

#[test]
fn groups_occurs_redefines_and_sizes() {
    let got = summary(
        "000100 01  REC.                                                         IGNORED\n\
         000200*    a comment\n\
         000300     05  ID          PIC 9(4).\n\
         000400     05  NAME        PIC X(10) VALUE 'A. B'.\n\
         000500     05  RAW REDEFINES NAME PIC X(10).\n\
         000600     05  LINE OCCURS 2 TIMES.\n\
         000700         10  QTY     PIC S9(5) COMP-3.\n\
         000800         10  PRICE   PIC S9(7)V99 USAGE IS BINARY.\n\
         000900     05  FILLER      PIC XX.\n\
         001000     05  EDITED      PIC ZZ,ZZ9.99-.\n\
         001100         88  EMPTY-ONE  VALUE SPACES.\n",
    );
    let want = [
        ("ID", 4),
        ("NAME", 10),
        ("QTY_1", 3),
        ("PRICE_1", 4),
        ("QTY_2", 3),
        ("PRICE_2", 4),
        ("", 2),
        ("EDITED", 10),
    ];
    assert_eq!(got, want.map(|(n, w)| (n.to_string(), w)).to_vec());
}

#[test]
fn free_layout_and_repeated_names() {
    let got = summary("05 A. 10 CODE PIC X. 05 B. 10 CODE PIC S9(3) SIGN LEADING SEPARATE.");
    assert_eq!(got, [("A.CODE".to_string(), 1), ("B.CODE".to_string(), 4)]);
}

#[test]
fn refusals() {
    for (text, part) in [
        (
            "01 R. 05 A PIC X OCCURS 1 TO 9 DEPENDING ON N.",
            "DEPENDING",
        ),
        ("01 R. 05 A PIC S9(4) SYNC.", "SYNC"),
        ("01 R. 05 A COMP-1.", "floating"),
        ("01 A PIC X. 01 B PIC X.", "choose one"),
        ("01 R. 05 A PIC X", "period"),
    ] {
        let e = layout(text, None, None).unwrap_err();
        assert!(e.contains(part), "{text}: {e}");
    }
}
