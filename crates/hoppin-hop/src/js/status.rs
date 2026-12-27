//! Scripts that set the row status (skip, error or continue).

use super::*;

/// A restricted row-status script. Unknown operations are never discarded.
#[derive(Debug, PartialEq, Eq)]
pub struct RowStatus {
    pub cases: Vec<(String, String)>,
    pub otherwise: String,
    pub string_fields: Vec<String>,
}

/// Parse a complete rowMeta lookup and conditional status script. Predicates
/// intentionally cover only null checks so JavaScript coercion cannot change
/// the meaning of mixed-type business data.
pub fn row_status(script: &str) -> Result<Option<RowStatus>, String> {
    let tokens = lex(script)?;
    if !tokens
        .iter()
        .any(|(t, _)| matches!(t, Tok::Word(w) if w == "pipeline_Status"))
    {
        return Ok(None);
    }
    // The general lexer has not decoded every JavaScript escape or validated
    // block comments. Reject them here rather than infer a different column or
    // hide additional code after an unterminated comment.
    if script.contains('\\') || script.contains("/*") {
        return Err("row status: escapes and block comments are not supported".into());
    }
    let mut p = Parser {
        t: tokens,
        i: 0,
        vars: Vec::new(),
        texts: Default::default(),
        notes: Vec::new(),
        depth: 0,
        ops: 0,
    };
    let mut fields: Vec<(String, String)> = Vec::new();
    p.skip_separators();
    while p.eat_word("var") || p.eat_word("let") || p.eat_word("const") {
        let Some(Tok::Word(variable)) = p.next() else {
            return Err("row status: expected a lookup variable".into());
        };
        if !is_name(&variable)
            || matches!(
                variable.as_str(),
                "row"
                    | "rowMeta"
                    | "pipeline_Status"
                    | "CONTINUE_PIPELINE"
                    | "SKIP_PIPELINE"
                    | "ERROR_PIPELINE"
            )
            || variable.starts_with("__hoppin_row_field_")
            || fields.iter().any(|(name, _)| name == &variable)
            || !p.eat_op("=")
            || !p.eat_word("rowMeta")
            || !p.eat_op(".")
            || !p.eat_word("indexOfValue")
            || !p.eat_op("(")
        {
            return Err("row status: expected a distinct rowMeta.indexOfValue lookup".into());
        }
        let Some(Tok::Str(field)) = p.next() else {
            return Err("row status: column name must be a fixed string".into());
        };
        if field.is_empty()
            || field.contains('`')
            || field.contains("${")
            || !p.eat_op(")")
            || !p.at_separator()
        {
            return Err("row status: invalid or unsupported column name".into());
        }
        fields.push((variable, field));
        p.skip_separators();
    }
    if fields.is_empty() || !p.eat_word("if") || !p.eat_op("(") {
        return Err("row status: expected rowMeta lookups followed by if".into());
    }
    // Map row[lookup] to a column token before parsing the boolean expression.
    let mut rewritten = Vec::new();
    while let Some((tok, line)) = p.t.get(p.i).cloned() {
        if tok == Tok::Word("row".into()) {
            let slice =
                p.t.get(p.i..p.i + 4)
                    .ok_or("row status: incomplete row reference")?;
            let [
                (_, _),
                (Tok::Op(open), _),
                (Tok::Word(index), _),
                (Tok::Op(close), _),
            ] = slice
            else {
                return Err("row status: expected row[lookup]".into());
            };
            let field_index = fields
                .iter()
                .position(|(name, _)| name == index)
                .ok_or("row status: unknown row lookup")?;
            if open != "[" || close != "]" {
                return Err("row status: expected row[lookup]".into());
            }
            rewritten.push((Tok::Word(format!("__hoppin_row_field_{field_index}")), line));
            p.i += 4;
        } else {
            if matches!(&tok, Tok::Word(name) if name.starts_with("__hoppin_row_field_")) {
                return Err("row status: reserved internal variable name".into());
            }
            rewritten.push((tok, line));
            p.i += 1;
        }
    }
    p.t = rewritten;
    p.i = 0;
    if p.t
        .iter()
        .any(|(t, _)| matches!(t, Tok::Word(w) if w == "undefined"))
    {
        return Err("row status: undefined comparisons are not supported".into());
    }
    fn condition(
        e: &E,
        fields: &[(String, String)],
        string_fields: &mut Vec<String>,
    ) -> Result<String, String> {
        match e {
            E::Bin(op, a, b) if op == "&&" || op == "||" => Ok(format!(
                "({}) {} ({})",
                condition(a, fields, string_fields)?,
                if op == "&&" { "and" } else { "or" },
                condition(b, fields, string_fields)?
            )),
            E::Not(value) => Ok(format!(
                "not ({})",
                condition(value, fields, string_fields)?
            )),
            E::Bin(op, a, b) if matches!(op.as_str(), "==" | "!=" | "===" | "!==") => {
                let (field, constant) = match (&**a, &**b) {
                    (E::Word(field), value @ (E::Lit("null") | E::Str(_))) => (field, value),
                    (value @ (E::Lit("null") | E::Str(_)), E::Word(field)) => (field, value),
                    _ => return Err(
                        "row status: only column/null or column/string comparisons are supported"
                            .into(),
                    ),
                };
                let field_index = field
                    .strip_prefix("__hoppin_row_field_")
                    .and_then(|value| value.parse::<usize>().ok())
                    .filter(|index| *index < fields.len())
                    .ok_or("row status: condition must use row[lookup]")?;
                let field = &fields[field_index].1;
                // Column names were checked for backticks above. Always quote
                // them, including numeric or keyword-only names.
                let col = format!("`{field}`");
                let negative = op == "!=" || op == "!==";
                match constant {
                    E::Lit("null") => Ok(format!(
                        "{col} is {}null",
                        if negative { "not " } else { "" }
                    )),
                    E::Str(value) => {
                        if value.contains("${") {
                            return Err(
                                "row status: variables inside text literals are not supported"
                                    .into(),
                            );
                        }
                        if !string_fields.contains(field) {
                            string_fields.push(field.clone());
                        }
                        let eq = format!("({col} is not null and {col} = {})", quote(value)?);
                        if negative {
                            Ok(format!("not {eq}"))
                        } else {
                            Ok(eq)
                        }
                    }
                    _ => unreachable!(),
                }
            }
            _ => Err("row status: unsupported condition".into()),
        }
    }
    fn status(p: &mut Parser) -> Result<String, String> {
        p.skip_separators();
        let braced = p.eat_op("{");
        p.skip_separators();
        if !p.eat_word("pipeline_Status") || !p.eat_op("=") {
            return Err("row status: expected a status assignment".into());
        }
        let value = match p.next() {
            Some(Tok::Word(value)) => match value.as_str() {
                "CONTINUE_PIPELINE" => "continue",
                "SKIP_PIPELINE" => "skip",
                "ERROR_PIPELINE" => "error",
                _ => return Err("row status: unsupported status".into()),
            },
            _ => return Err("row status: expected a status value".into()),
        };
        p.skip_separators();
        if braced && !p.eat_op("}") {
            return Err("row status: expected the end of the status block".into());
        }
        p.skip_separators();
        Ok(value.into())
    }
    let mut cases = Vec::new();
    let mut string_fields = Vec::new();
    let otherwise = loop {
        let expression = p.expr().map_err(|_| "row status: unsupported condition")?;
        if !p.eat_op(")") {
            return Err("row status: condition is not closed".into());
        }
        let condition = condition(&expression, &fields, &mut string_fields)?;
        cases.push((condition, status(&mut p)?));
        if cases.len() > 64 {
            return Err("row status: at most 64 conditions are supported".into());
        }
        if !p.eat_word("else") {
            break "continue".to_string();
        }
        p.skip_separators();
        if p.eat_word("if") {
            if !p.eat_op("(") {
                return Err("row status: expected ( after else if".into());
            }
        } else {
            break status(&mut p)?;
        }
    };
    if p.peek().is_some() {
        return Err("row status: additional script statements are not translated".into());
    }
    Ok(Some(RowStatus {
        cases,
        otherwise,
        string_fields,
    }))
}
