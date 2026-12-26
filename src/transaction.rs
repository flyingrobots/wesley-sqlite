//! Plan the SQL executed inside a runner-owned transaction, preserving file bytes for checksums.

use rusqlite::TransactionBehavior;

pub(crate) struct Plan {
    pub sql: String,
    pub rebuild: bool,
    pub behavior: TransactionBehavior,
}

impl Plan {
    pub fn new(sql: &str) -> Self {
        let mut plan = Self {
            sql: String::with_capacity(sql.len()),
            rebuild: false,
            behavior: TransactionBehavior::Deferred,
        };
        let mut open = false;
        let mut in_trigger = false;
        let mut statements = statements(sql).peekable();
        while let Some(statement) = statements.next() {
            let text = skip_comments(statement).trim_end_matches(';').trim();
            if in_trigger || creates_trigger(text) {
                in_trigger = !text.eq_ignore_ascii_case("END");
                plan.sql.push_str(statement);
            } else if !open
                && disables_foreign_keys(text)
                && statements
                    .next_if(|s| plan.begin(skip_comments(s).trim_end_matches(';').trim()))
                    .is_some()
            {
                plan.rebuild = true;
                open = true;
            } else if plan.rebuild && text.eq_ignore_ascii_case("PRAGMA foreign_keys=ON") {
                // Restore the caller's setting after the outer transaction.
            } else if !open && plan.begin(text) {
                open = true;
            } else if open && ends_transaction(text) {
                open = false;
            } else {
                plan.sql.push_str(statement);
            }
        }
        // Leave malformed transaction pairs intact so SQLite rejects the nested BEGIN.
        if open {
            plan.sql = sql.to_owned();
        }
        plan
    }

    fn begin(&mut self, text: &str) -> bool {
        let mut words = text.split_ascii_whitespace();
        if !words
            .next()
            .is_some_and(|word| word.eq_ignore_ascii_case("BEGIN"))
        {
            return false;
        }
        let mode = words.next().unwrap_or_default().to_ascii_uppercase();
        if words
            .next()
            .is_some_and(|word| !word.eq_ignore_ascii_case("TRANSACTION"))
            || words.next().is_some()
        {
            return false;
        }
        match mode.as_str() {
            "EXCLUSIVE" => self.behavior = TransactionBehavior::Exclusive,
            "IMMEDIATE" if !matches!(self.behavior, TransactionBehavior::Exclusive) => {
                self.behavior = TransactionBehavior::Immediate
            }
            "" | "TRANSACTION" | "DEFERRED" | "IMMEDIATE" => (),
            _ => return false,
        }
        true
    }
}

fn disables_foreign_keys(text: &str) -> bool {
    let Some((key, value)) = text.split_once('=') else {
        return false;
    };
    let mut words = key.split_ascii_whitespace();
    words
        .next()
        .is_some_and(|w| w.eq_ignore_ascii_case("PRAGMA"))
        && words
            .next()
            .is_some_and(|w| w.eq_ignore_ascii_case("foreign_keys"))
        && words.next().is_none()
        && ["OFF", "0", "FALSE", "NO"]
            .iter()
            .any(|v| value.trim().eq_ignore_ascii_case(v))
}

fn creates_trigger(text: &str) -> bool {
    let mut words = text.split_ascii_whitespace();
    if !words
        .next()
        .is_some_and(|w| w.eq_ignore_ascii_case("CREATE"))
    {
        return false;
    }
    let mut kind = words.next().unwrap_or_default();
    if kind.eq_ignore_ascii_case("TEMP") || kind.eq_ignore_ascii_case("TEMPORARY") {
        kind = words.next().unwrap_or_default();
    }
    kind.eq_ignore_ascii_case("TRIGGER")
}

fn ends_transaction(text: &str) -> bool {
    let mut words = text.split_ascii_whitespace();
    words
        .next()
        .is_some_and(|w| w.eq_ignore_ascii_case("COMMIT") || w.eq_ignore_ascii_case("END"))
        && words
            .next()
            .is_none_or(|w| w.eq_ignore_ascii_case("TRANSACTION"))
        && words.next().is_none()
}

fn skip_comments(mut sql: &str) -> &str {
    loop {
        sql = sql.trim_start();
        if let Some(comment) = sql.strip_prefix("--") {
            sql = comment.split_once('\n').map_or("", |(_, tail)| tail);
        } else if let Some(comment) = sql.strip_prefix("/*") {
            sql = comment.split_once("*/").map_or("", |(_, tail)| tail);
        } else {
            return sql;
        }
    }
}

// Separate control statements without treating semicolons in literals, quoted
// identifiers or comments as boundaries. Trigger bodies are copied verbatim.
fn statements(mut sql: &str) -> impl Iterator<Item = &str> {
    std::iter::from_fn(move || {
        if sql.is_empty() {
            return None;
        }
        let mut chars = sql.char_indices().peekable();
        while let Some((i, ch)) = chars.next() {
            match ch {
                ';' => {
                    let (head, tail) = sql.split_at(i + 1);
                    sql = tail;
                    return Some(head);
                }
                '-' if chars.next_if(|(_, c)| *c == '-').is_some() => {
                    chars.find(|(_, c)| *c == '\n');
                }
                '/' if chars.next_if(|(_, c)| *c == '*').is_some() => {
                    while chars.find(|(_, c)| *c == '*').is_some() {
                        if chars.next_if(|(_, c)| *c == '/').is_some() {
                            break;
                        }
                    }
                }
                '\'' | '"' | '`' | '[' => {
                    let end = if ch == '[' { ']' } else { ch };
                    chars.find(|(_, c)| *c == end);
                }
                _ => {}
            }
        }
        Some(std::mem::take(&mut sql))
    })
}
