use super::*;

fn base() -> LoadFingerprint {
    LoadFingerprint {
        table: "DB.S.売上".into(),
        strategy: "period-replace".into(),
        period_column: "month-text:対象月".into(),
        columns: vec!["対象月".into(), "金額".into()],
        sum_columns: vec!["金額".into()],
        loaded: vec!["202611".into()],
        deleted: vec!["202611".into()],
        files: vec![("売上_202611.csv".into(), "sha256:ab".into())],
        read_options: "header=yes".into(),
    }
}

#[test]
fn every_field_changes_the_digest() {
    let d = base().digest();
    assert!(d.starts_with("sha256:") && d.len() == 7 + 64);
    assert_eq!(base().digest(), d);
    type Change = Box<dyn Fn(&mut LoadFingerprint)>;
    let variants: Vec<Change> = vec![
        Box::new(|f| f.table.push('2')),
        Box::new(|f| f.strategy = "append".into()),
        Box::new(|f| f.period_column = "date:対象月".into()),
        Box::new(|f| f.columns.reverse()),
        Box::new(|f| f.sum_columns.clear()),
        Box::new(|f| f.loaded.push("202610".into())),
        // Same files, but October is now deleted too (--on-missing delete).
        Box::new(|f| f.deleted.insert(0, "202610".into())),
        Box::new(|f| f.files[0].1 = "sha256:cd".into()),
        Box::new(|f| f.files[0].0 = "other/売上_202611.csv".into()),
        Box::new(|f| f.read_options = "header=no".into()),
    ];
    for (i, change) in variants.iter().enumerate() {
        let mut f = base();
        change(&mut f);
        assert_ne!(f.digest(), d, "variant {i}");
    }
}

#[test]
fn incremental_matches_one_shot() {
    let mut h = Sha256Hasher::new();
    h.update("年月,金額\n".as_bytes());
    h.update(b"202611,100\n");
    assert_eq!(h.finish(), sha256_hex("年月,金額\n202611,100\n".as_bytes()));
}
