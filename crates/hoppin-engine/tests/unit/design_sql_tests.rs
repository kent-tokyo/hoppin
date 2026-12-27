use super::*;

fn of(sql: &str) -> Vec<(Does, String)> {
    tables(sql)
        .into_iter()
        .flatten()
        .map(|(d, t, _)| (d, t))
        .collect()
}

#[test]
fn names_the_tables_a_script_changes() {
    let one = |d, t: &str| (d, t.to_string());
    assert_eq!(
        of(
            "-- DELETE FROM x\nDELETE FROM \"売上\".\"明細\" WHERE ym = '2026;11';\n\
                INSERT INTO 売上.明細 SELECT * FROM stg_${YM} s JOIN [m] ON 1 = 1"
        ),
        [
            one(Does::Delete, "売上.明細"),
            one(Does::Append, "売上.明細"),
            one(Does::Read, "stg_${YM}"),
            one(Does::Read, "m"),
        ]
    );
    assert_eq!(
        of("truncate table a; delete from b"),
        [one(Does::Wipe, "a"), one(Does::Wipe, "b")]
    );
    assert_eq!(
        of("INSERT INTO a VALUES (1) ON CONFLICT DO NOTHING"),
        [one(Does::Change, "a")]
    );
    assert_eq!(
        of("INSERT IGNORE INTO a SELECT 1"),
        [one(Does::Change, "a")]
    );
    // Temporary tables and names of a WITH are not shared.
    assert_eq!(
        of("CREATE TEMP TABLE t AS SELECT 1; INSERT INTO t SELECT 2"),
        []
    );
    assert_eq!(
        of("WITH n AS (SELECT * FROM a) UPDATE b SET x = 1 FROM n"),
        [one(Does::Read, "a"), one(Does::Change, "b")]
    );
    assert_eq!(of("CALL refresh_all()"), []);
}
