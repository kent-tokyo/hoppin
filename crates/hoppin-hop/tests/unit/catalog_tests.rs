use super::*;

#[test]
fn lookups() {
    assert_eq!(transform("CSVInput").ready_after(), Some(1));
    assert_eq!(transform("MultiwayMergeJoin"), Planned { phase: 3 });
    assert_eq!(transform("ScriptValueMod").ready_after(), None);
    assert_eq!(transform("SomethingNew"), NotPlanned);
    assert_eq!(action("PIPELINE"), Equivalent { hoppin: "pipeline" });
    assert_eq!(action("ZIP_FILE"), Planned { phase: 4 });
    assert_eq!(database("snowflake").ready_after(), Some(1));
    assert_eq!(database("DB2"), NotPlanned);
}
