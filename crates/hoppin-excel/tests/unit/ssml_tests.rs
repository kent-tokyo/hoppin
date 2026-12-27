use super::*;

#[test]
fn workbook() {
    let xml = r#"<?xml version="1.0"?>
<?mso-application progid="Excel.Sheet"?>
<Workbook xmlns="urn:schemas-microsoft-com:office:spreadsheet" xmlns:ss="urn:schemas-microsoft-com:office:spreadsheet">
 <Worksheet ss:Name="売上"><Table>
  <Row><Cell><Data ss:Type="String">日付</Data></Cell><Cell><Data ss:Type="String">金額 &amp; 税</Data></Cell></Row>
  <Row><Cell><Data ss:Type="DateTime">2026-11-01T00:00:00.000</Data></Cell><Cell><Data ss:Type="Number">1000.5</Data></Cell></Row>
  <Row ss:Index="5"><Cell ss:Index="2"><Data ss:Type="Number">7</Data></Cell></Row>
 </Table></Worksheet>
 <Worksheet ss:Name="空"/>
</Workbook>"#;
    let sheets = parse(xml).unwrap();
    assert_eq!(sheets.len(), 2);
    assert_eq!(sheets[0].name, "売上");
    let rows = &sheets[0].rows;
    assert_eq!(
        rows[0].1,
        vec![Cell::Text("日付".into()), Cell::Text("金額 & 税".into())]
    );
    assert_eq!(rows[1].1[0].to_text(), "2026-11-01");
    assert_eq!(rows[1].1[1], Cell::Float(1000.5));
    assert_eq!(rows[2].0, 4);
    assert_eq!(rows[2].1, vec![Cell::Null, Cell::Int(7)]);
}
