//! Writing rows as JSON.

use super::*;

/// Writes rows as JSON objects.
pub struct JsonWriter {
    pub(super) file: Option<OutputFile>,
    pub(super) format: JsonFormat,
    pub(super) names: Vec<String>,
    pub(super) rows: u64,
}

impl JsonWriter {
    pub fn new(file: OutputFile, format: JsonFormat) -> JsonWriter {
        JsonWriter {
            file: Some(file),
            format,
            names: Vec::new(),
            rows: 0,
        }
    }

    pub fn begin(&mut self, schema: &Schema) -> std::io::Result<()> {
        self.names = schema
            .fields
            .iter()
            .map(|f| serde_json::to_string(&f.name).expect("a string"))
            .collect();
        if self.format == JsonFormat::Array {
            self.file.as_mut().expect("open").write_all(b"[")?;
        }
        Ok(())
    }

    pub fn write(&mut self, row: &Row) -> std::io::Result<()> {
        let mut s = String::with_capacity(64);
        if self.format == JsonFormat::Array {
            s.push_str(if self.rows == 0 { "\n  " } else { ",\n  " });
        }
        s.push('{');
        for (i, (k, v)) in self.names.iter().zip(&row.values).enumerate() {
            if i > 0 {
                s.push(',');
            }
            s.push_str(k);
            s.push(':');
            json_value(v, &mut s, self.format == JsonFormat::TestLines);
        }
        s.push('}');
        if matches!(self.format, JsonFormat::Lines | JsonFormat::TestLines) {
            s.push('\n');
        }
        self.rows += 1;
        self.file.as_mut().expect("open").write_all(s.as_bytes())
    }

    pub fn finish(&mut self) -> std::io::Result<()> {
        let f = self.file.as_mut().expect("open");
        if self.format == JsonFormat::Array {
            f.write_all(if self.rows == 0 { b"]\n" } else { b"\n]\n" })?;
        }
        f.flush()
    }

    pub fn into_file(&mut self) -> Option<OutputFile> {
        self.file.take()
    }
}

pub(super) fn json_value(v: &Value, s: &mut String, test_capture: bool) {
    match v {
        Value::Null => s.push_str("null"),
        Value::Bool(b) => s.push_str(if *b { "true" } else { "false" }),
        Value::Int(i) => s.push_str(&i.to_string()),
        Value::Decimal(d) => s.push_str(d),
        Value::Float(f) if f.is_finite() => s.push_str(&f.to_string()),
        Value::Float(f) if test_capture => {
            s.push_str(&serde_json::to_string(&f.to_string()).expect("a string"))
        }
        Value::Float(_) => s.push_str("null"),
        Value::Text(t) => s.push_str(&serde_json::to_string(t).expect("a string")),
        Value::Date(_) | Value::Timestamp(_) => {
            s.push_str(&serde_json::to_string(&v.to_string()).expect("a string"))
        }
    }
}
