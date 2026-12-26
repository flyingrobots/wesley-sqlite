//! Classify SQLite defaults before moving them into ADD COLUMN or SELECT.

use crate::sql::skip_comments;

const CLOCK: [&str; 3] = ["CURRENT_TIME", "CURRENT_DATE", "CURRENT_TIMESTAMP"];

pub(super) fn requires_rebuild(expr: &str) -> bool {
    let expr = skip_comments(expr);
    expr.starts_with('(')
        || literal(expr).is_some_and(|s| CLOCK.iter().any(|c| s.eq_ignore_ascii_case(c)))
}

// DEFAULT treats these tokens as literals. SELECT may resolve them to columns.
pub(super) fn backfill(expr: &str) -> Option<String> {
    if skip_comments(expr).is_empty() {
        return None;
    }
    let Some(token) = literal(expr) else {
        return Some(expr.to_owned());
    };
    if token.eq_ignore_ascii_case("NULL") {
        None
    } else if token.eq_ignore_ascii_case("TRUE") {
        Some("1".into())
    } else if token.eq_ignore_ascii_case("FALSE") {
        Some("0".into())
    } else if token.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && !CLOCK.iter().any(|clock| token.eq_ignore_ascii_case(clock))
        && !skip_comments(expr).starts_with('(')
    {
        // SQLite also permits an unquoted name as a text DEFAULT.
        Some(format!("'{token}'"))
    } else if let Some(value) = token.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
        Some(format!(
            "'{}'",
            value.replace("\"\"", "\"").replace('\'', "''")
        ))
    } else {
        Some(expr.to_owned())
    }
}

// Accept a single token surrounded by balanced parentheses and SQL comments.
// Never strip whitespace or comment markers inside a quoted value.
fn literal(expr: &str) -> Option<&str> {
    let mut sql = skip_comments(expr);
    let mut depth = 0;
    while let Some(rest) = sql.strip_prefix('(') {
        sql = skip_comments(rest);
        depth += 1;
    }
    let end = if let Some(mut rest) = sql.strip_prefix('"') {
        loop {
            let (_, after) = rest.split_once('"')?;
            match after.strip_prefix('"') {
                Some(next) => rest = next,
                None => break sql.len() - after.len(),
            }
        }
    } else {
        sql.find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .unwrap_or(sql.len())
    };
    let (token, tail) = sql.split_at(end);
    let mut tail = skip_comments(tail);
    for _ in 0..depth {
        tail = skip_comments(tail.strip_prefix(')')?);
    }
    (tail.is_empty() && !token.is_empty()).then_some(token)
}
