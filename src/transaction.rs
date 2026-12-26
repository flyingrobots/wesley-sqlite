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
        let mut foreign_keys_off = false;
        for statement in statements(sql) {
            let tokens = control_tokens(statement.trim_end_matches(';'));
            let words: Vec<_> = tokens.iter().map(String::as_str).collect();
            let words = words.as_slice();
            if in_trigger
                || matches!(
                    words,
                    ["CREATE", "TRIGGER", ..] | ["CREATE", "TEMP" | "TEMPORARY", "TRIGGER", ..]
                )
            {
                in_trigger = words != ["END"];
                plan.sql.push_str(statement);
            } else if let Some(enabled) = foreign_key_setting(words).filter(|_| !open) {
                foreign_keys_off = !enabled;
            } else if !open && plan.begin(words) {
                plan.rebuild |= foreign_keys_off;
                open = true;
            } else if open
                && matches!(
                    words,
                    ["COMMIT" | "END"] | ["COMMIT" | "END", "TRANSACTION"]
                )
            {
                open = false;
            } else {
                plan.sql.push_str(statement);
            }
        }
        // Leave malformed transaction pairs intact so SQLite rejects the nested BEGIN.
        if open {
            plan.sql = sql.to_owned();
            plan.rebuild = false;
        }
        plan
    }

    fn begin(&mut self, words: &[&str]) -> bool {
        let mode = match words {
            ["BEGIN"] | ["BEGIN", "TRANSACTION"] => "DEFERRED",
            ["BEGIN", mode] | ["BEGIN", mode, "TRANSACTION"] => *mode,
            _ => return false,
        };
        match mode {
            "EXCLUSIVE" => self.behavior = TransactionBehavior::Exclusive,
            "IMMEDIATE" if !matches!(self.behavior, TransactionBehavior::Exclusive) => {
                self.behavior = TransactionBehavior::Immediate
            }
            "DEFERRED" | "IMMEDIATE" => (),
            _ => return false,
        }
        true
    }
}

fn foreign_key_setting(words: &[&str]) -> Option<bool> {
    let args = match words {
        ["PRAGMA", key, rest @ ..] | ["PRAGMA", _, ".", key, rest @ ..]
            if unquote(key) == "FOREIGN_KEYS" =>
        {
            rest
        }
        _ => return None,
    };
    let (["=", value] | ["(", value, ")"]) = args else {
        return None;
    };
    match unquote(value) {
        "OFF" | "0" | "FALSE" | "NO" => Some(false),
        "ON" | "1" | "TRUE" | "YES" => Some(true),
        _ => None,
    }
}

fn unquote(token: &str) -> &str {
    token.trim_matches(['\'', '"', '`', '[', ']'])
}

// Control statements need at most seven tokens. Keep one extra to reject
// longer statements without copying entire SQL bodies or large literals.
fn control_tokens(mut sql: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    while tokens.len() < 8 {
        sql = skip_comments(sql);
        let Some(first) = sql.chars().next() else {
            break;
        };
        let len = match first {
            '\'' | '"' | '`' | '[' => {
                let close = if first == '[' { ']' } else { first };
                let Some(end) = sql[1..].find(close) else {
                    break;
                };
                end + 2
            }
            c if c.is_ascii_alphanumeric() || c == '_' => sql
                .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .unwrap_or(sql.len()),
            _ => first.len_utf8(),
        };
        let (word, tail) = sql.split_at(len);
        tokens.push(if word.len() > 32 {
            String::new()
        } else {
            word.to_ascii_uppercase()
        });
        sql = tail;
    }
    tokens
}

fn skip_comments(mut sql: &str) -> &str {
    loop {
        sql = sql.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == '\u{feff}');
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
