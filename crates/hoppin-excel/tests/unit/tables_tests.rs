use super::*;

fn grid(rows: &[(u32, &[&str])]) -> Grid {
    rows.iter()
        .map(|(r, cells)| {
            let cells = (0u32..)
                .zip(cells.iter())
                .filter(|(_, v)| !v.is_empty())
                .map(|(c, v)| {
                    let cell = v
                        .parse::<i64>()
                        .map_or_else(|_| Cell::Text((*v).into()), |n| Cell::Int(n));
                    (c, cell)
                })
                .collect();
            (*r, cells)
        })
        .collect()
}

#[test]
fn two_tables_side_by_side_under_a_title() {
    let (tables, notes) = find(&grid(&[
        (1, &["12月営業報告"]),
        (3, &["商品", "数量", "売上", "", "支店", "売上"]),
        (4, &["商品A", "10", "1000", "", "東京", "3000"]),
        (5, &["商品B", "20", "2000", "", "大阪", "5000"]),
        (6, &["合計", "30", "3000"]),
    ]));
    let ranges: Vec<&str> = tables.iter().map(|t| t.range.as_str()).collect();
    assert_eq!(ranges, ["A3:C6", "E3:F5"]);
    assert_eq!(tables[0].possible_totals, ["A6:C6"]);
    assert_eq!(tables[1].header, ["支店", "売上"]);
    assert_eq!(notes[0].cell, "A1");
}

#[test]
fn title_touching_the_table_and_a_gap_inside_it() {
    let (tables, notes) = find(&grid(&[
        (1, &["売上一覧"]),
        (2, &["id", "amount"]),
        (3, &["1", "10"]),
        (5, &["2", "20"]),
    ]));
    assert_eq!(tables.len(), 1);
    assert_eq!(tables[0].range, "A2:B5");
    assert_eq!(notes.len(), 1);
}
