//! Writing file inputs and outputs.

use super::*;

pub(super) fn step(o: &mut String, kind: &StepKind) {
    match kind {
        StepKind::CsvInput {
            file,
            encoding,
            delimiter,
            enclosure,
            null_values,
            missing_columns,
            blank_row_columns,
            file_row_number,
            file_name_column,
            refuse_text,
            ignore_extra_fields,
            exclude_files,
            quoted_empty,
            min_file_rows,
            expected_files,
            expected_sha256,
            expected_bytes,
            min_modified_unix,
            header,
            window,
            headers,
            report,
        } => {
            let _ = writeln!(o, "file = {}", q(file));
            if let Some(r) = report {
                let _ = writeln!(o, "structure = {}", q(&r.structure));
                if let Some(join) = &r.header_join {
                    let _ = writeln!(o, "header-join = {}", q(join));
                }
                if r.skip_total_rows {
                    let _ = writeln!(o, "skip-total-rows = true");
                }
            }
            opt(o, "encoding", encoding);
            opt(o, "delimiter", delimiter);
            opt(o, "enclosure", enclosure);
            if let Some(values) = null_values {
                let listed = values.iter().map(|s| q(s)).collect::<Vec<_>>().join(", ");
                let _ = writeln!(o, "null-values = [{listed}]");
            }
            if let Some(columns) = missing_columns {
                let listed = columns.iter().map(|s| q(s)).collect::<Vec<_>>().join(", ");
                let _ = writeln!(o, "missing-columns = [{listed}]");
            }
            if let Some(columns) = blank_row_columns {
                let _ = writeln!(o, "blank-row-columns = {columns}");
            }
            opt(o, "file-row-number", file_row_number);
            opt(o, "file-name-column", file_name_column);
            opt(o, "refuse-text", refuse_text);
            if let Some(mask) = exclude_files {
                let _ = writeln!(o, "exclude-files = {}", q(mask));
            }
            if *ignore_extra_fields {
                let _ = writeln!(o, "ignore-extra-fields = true");
            }
            opt(o, "quoted-empty", quoted_empty);
            opt(o, "min-modified-unix", min_modified_unix);
            if let Some(files) = expected_sha256 {
                let entries = files
                    .iter()
                    .map(|(name, value)| format!("{} = {}", key(name), q(value)))
                    .collect::<Vec<_>>()
                    .join(", ");
                let _ = writeln!(o, "expected-sha256 = {{ {entries} }}");
            }
            if let Some(files) = expected_bytes {
                let entries = files
                    .iter()
                    .map(|(name, value)| format!("{} = {value}", key(name)))
                    .collect::<Vec<_>>()
                    .join(", ");
                let _ = writeln!(o, "expected-bytes = {{ {entries} }}");
            }
            if let Some(files) = expected_files {
                let entries = files
                    .iter()
                    .map(|(name, count)| format!("{} = {}", key(name), count))
                    .collect::<Vec<_>>()
                    .join(", ");
                let _ = writeln!(o, "expected-files = {{ {entries} }}");
            }
            if *min_file_rows > 0 {
                let _ = writeln!(o, "min-file-rows = {min_file_rows}");
            }
            if let Some(h) = header {
                let _ = writeln!(o, "header = {h}");
            }
            if window.skip_leading != 0 {
                let _ = writeln!(o, "skip-leading = {}", window.skip_leading);
            }
            if window.skip_trailing != 0 {
                let _ = writeln!(o, "skip-trailing = {}", window.skip_trailing);
            }
            hdrs(o, headers);
        }
        StepKind::ExcelInput {
            file,
            xlsx_calamine,
            sheet,
            header_row,
            range,
            headers,
            columns,
            text_columns,
        } => {
            let _ = writeln!(o, "file = {}", q(file));
            if !columns.is_empty() {
                super::arr(o, columns);
            }
            if !text_columns.is_empty() {
                let names: Vec<_> = text_columns.iter().map(|c| q(c)).collect();
                let _ = writeln!(o, "text-columns = [{}]", names.join(", "));
            }
            if *xlsx_calamine {
                let _ = writeln!(o, "xlsx-reader = \"calamine\"");
            }
            opt(o, "sheet", sheet);
            if let Some(h) = header_row {
                let _ = writeln!(o, "header-row = {h}");
            }
            opt(o, "range", range);
            hdrs(o, headers);
        }
        StepKind::CsvOutput {
            file,
            header,
            footer,
            line_ending,
            ending_line,
            enclosure,
            trim_columns,
            null_tokens,
            hop_compat,
            hop_enclosure_fix_disabled,
            header_when_empty,
            validate_csv,
            quote_all,
            min_rows,
            null_token,
            encoding,
            delimiter,
            file_column,
        } => {
            let _ = writeln!(o, "file = {}", q(file));
            opt(o, "file-column", file_column);
            opt(o, "encoding", encoding);
            opt(o, "delimiter", delimiter);
            if !header {
                let _ = writeln!(o, "header = false");
            }
            if *footer {
                let _ = writeln!(o, "footer = true");
            }
            opt(o, "line-ending", line_ending);
            opt(o, "ending-line", ending_line);
            opt(o, "enclosure", enclosure);
            if !trim_columns.is_empty() {
                let items: Vec<String> = trim_columns
                    .iter()
                    .map(|(column, mode)| format!("{} = {}", key(column), q(mode)))
                    .collect();
                let _ = writeln!(o, "trim-columns = {{ {} }}", items.join(", "));
            }
            if !null_tokens.is_empty() {
                let items: Vec<String> = null_tokens
                    .iter()
                    .map(|(column, token)| format!("{} = {}", key(column), q(token)))
                    .collect();
                let _ = writeln!(o, "null-tokens = {{ {} }}", items.join(", "));
            }
            if *hop_compat {
                let _ = writeln!(o, "hop-compat = true");
            }
            if *hop_enclosure_fix_disabled {
                let _ = writeln!(o, "hop-enclosure-fix-disabled = true");
            }
            if *header_when_empty {
                let _ = writeln!(o, "header-when-empty = true");
            }
            if *validate_csv {
                let _ = writeln!(o, "validate-csv = true");
            }
            opt(o, "null-token", null_token);
            if *min_rows > 0 {
                let _ = writeln!(o, "min-rows = {min_rows}");
            }
            if *quote_all {
                let _ = writeln!(o, "quote-all = true");
            }
        }
        StepKind::ExcelOutput { file } => {
            let _ = writeln!(o, "file = {}", q(file));
        }
        StepKind::JsonInput {
            file,
            format,
            path,
            columns,
            explode,
            headers,
        } => {
            let _ = writeln!(o, "file = {}", q(file));
            opt(o, "format", format);
            opt(o, "path", path);
            if !columns.is_empty() {
                arr(o, columns);
            }
            write_explode(o, explode);
            hdrs(o, headers);
        }
        StepKind::JsonOutput { file, format } => {
            let _ = writeln!(o, "file = {}", q(file));
            opt(o, "format", format);
        }
        StepKind::XmlOutput {
            file,
            template,
            compact,
            empty_elements,
        } => {
            let _ = writeln!(o, "file = {}", q(file));
            let _ = writeln!(o, "template = {}", multiline(template));
            if *compact {
                o.push_str("compact = true\n");
            }
            if !*empty_elements {
                o.push_str("empty-elements = false\n");
            }
        }
        StepKind::XmlInput {
            file,
            r#loop,
            fields,
            headers,
        } => {
            let _ = writeln!(o, "file = {}", q(file));
            let _ = writeln!(o, "loop = {}", q(r#loop));
            let items: Vec<String> = fields
                .iter()
                .map(|(a, b)| format!("{} = {}", key(a), q(b)))
                .collect();
            let _ = writeln!(o, "fields = {{ {} }}", items.join(", "));
            hdrs(o, headers);
        }
        StepKind::ParquetInput {
            file,
            columns,
            headers,
            range,
        } => {
            let _ = writeln!(o, "file = {}", q(file));
            if !columns.is_empty() {
                arr(o, columns);
            }
            hdrs(o, headers);
            if let Some(r) = range {
                let mut parts = vec![format!("column = {}", q(&r.column))];
                if let Some(v) = &r.from {
                    parts.push(format!("from = {}", q(v)));
                }
                if let Some(v) = &r.to {
                    parts.push(format!("to = {}", q(v)));
                }
                let _ = writeln!(o, "range = {{ {} }}", parts.join(", "));
            }
        }
        StepKind::ParquetOutput {
            file,
            compression,
            rows_per_file,
        } => {
            let _ = writeln!(o, "file = {}", q(file));
            opt(o, "compression", compression);
            if let Some(rows) = rows_per_file {
                let _ = writeln!(o, "rows-per-file = {rows}");
            }
        }
        StepKind::DataGrid {
            columns,
            rows,
            repeat,
        } => {
            let line =
                |v: &[String]| -> String { v.iter().map(|a| q(a)).collect::<Vec<_>>().join(", ") };
            let _ = writeln!(o, "columns = [{}]", line(columns));
            let _ = writeln!(o, "rows = [");
            for r in rows {
                let _ = writeln!(o, "  [{}],", line(r));
            }
            let _ = writeln!(o, "]");
            if *repeat != 1 {
                let _ = writeln!(o, "repeat = {repeat}");
            }
        }
        StepKind::PropertiesInput { file, required } => {
            let _ = writeln!(o, "file = {}", q(file));
            if !*required {
                o.push_str("required = false\n");
            }
        }
        StepKind::FileList {
            folder,
            pattern,
            regex,
            exclude_regex,
            subfolders,
            types,
            fail_if_none,
            content,
            hop_columns,
        } => {
            let _ = writeln!(o, "folder = {}", q(folder));
            if pattern != "*" {
                let _ = writeln!(o, "pattern = {}", q(pattern));
            }
            if let Some(r) = regex {
                let _ = writeln!(o, "regex = {}", q(r));
            }
            if let Some(r) = exclude_regex {
                let _ = writeln!(o, "exclude-regex = {}", q(r));
            }
            if *subfolders {
                let _ = writeln!(o, "subfolders = true");
            }
            if *types != crate::flow::ListTypes::Files {
                let _ = writeln!(o, "types = {}", q(types.name()));
            }
            if *fail_if_none {
                let _ = writeln!(o, "fail-if-none = true");
            }
            if *content {
                let _ = writeln!(o, "content = true");
            }
            if *hop_columns {
                let _ = writeln!(o, "hop-columns = true");
            }
        }
        _ => unreachable!("written elsewhere"),
    }
}
