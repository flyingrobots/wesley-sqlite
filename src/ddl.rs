//! Deterministic `STRICT` SQLite DDL emitter.

use std::fmt::Write;

use crate::ir::{Column, Index, Schema, Table};

/// Emit SQLite `CREATE TABLE` and `CREATE INDEX` statements for `schema`.
pub fn emit(schema: &Schema) -> String {
    let mut out = String::new();
    for (idx, table) in schema.tables.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        emit_table(&mut out, table);
        if !table.indexes.is_empty() {
            out.push('\n');
            for index in &table.indexes {
                emit_index(&mut out, &table.name, index);
            }
        }
    }
    out
}

pub(crate) fn emit_table(out: &mut String, table: &Table) {
    emit_table_with_name(out, &table.name, table, true);
}

pub(crate) fn emit_table_with_name(
    out: &mut String,
    table_name: &str,
    table: &Table,
    if_not_exists: bool,
) {
    let ine = if if_not_exists { "IF NOT EXISTS " } else { "" };
    let _ = writeln!(out, "CREATE TABLE {ine}{} (", ident(table_name));
    let has_pk = !table.primary_key.is_empty();
    let total_items = table.columns.len() + usize::from(has_pk);

    for (i, col) in table.columns.iter().enumerate() {
        let comma = if i + 1 < total_items { "," } else { "" };
        emit_column(out, col, comma);
    }

    if has_pk {
        let pk_cols: Vec<String> = table.primary_key.iter().map(|c| ident(c)).collect();
        let _ = writeln!(out, "  PRIMARY KEY ({})", pk_cols.join(", "));
    }

    if table.strict {
        let _ = writeln!(out, ") STRICT;");
    } else {
        let _ = writeln!(out, ");");
    }
}

fn emit_column(out: &mut String, col: &Column, comma: &str) {
    out.push_str("  ");
    emit_column_def(out, col);
    let _ = writeln!(out, "{comma}");
}

pub(crate) fn emit_column_def(out: &mut String, col: &Column) {
    let _ = write!(out, "{} {}", ident(&col.name), col.sqlite_type.as_sql());
    if !col.nullable {
        out.push_str(" NOT NULL");
    }
    if let Some(default) = &col.default {
        let _ = write!(out, " DEFAULT {default}");
    }
}

pub(crate) fn emit_index(out: &mut String, table_name: &str, index: &Index) {
    let unique = if index.unique { "UNIQUE " } else { "" };
    let cols: Vec<String> = index.columns.iter().map(|c| ident(c)).collect();
    let _ = writeln!(
        out,
        "CREATE {unique}INDEX IF NOT EXISTS {} ON {} ({});",
        ident(&index.name),
        ident(table_name),
        cols.join(", ")
    );
}

/// Official SQLite keywords (https://www.sqlite.org/lang_keywords.html), sorted uppercase.
const SQLITE_KEYWORDS: &[&str] = &[
    "ABORT",
    "ACTION",
    "ADD",
    "AFTER",
    "ALL",
    "ALTER",
    "ALWAYS",
    "ANALYZE",
    "AND",
    "AS",
    "ASC",
    "ATTACH",
    "AUTOINCREMENT",
    "BEFORE",
    "BEGIN",
    "BETWEEN",
    "BY",
    "CASCADE",
    "CASE",
    "CAST",
    "CHECK",
    "COLLATE",
    "COLUMN",
    "COMMIT",
    "CONFLICT",
    "CONSTRAINT",
    "CREATE",
    "CROSS",
    "CURRENT",
    "CURRENT_DATE",
    "CURRENT_TIME",
    "CURRENT_TIMESTAMP",
    "DATABASE",
    "DEFAULT",
    "DEFERRABLE",
    "DEFERRED",
    "DELETE",
    "DESC",
    "DETACH",
    "DISTINCT",
    "DO",
    "DROP",
    "EACH",
    "ELSE",
    "END",
    "ESCAPE",
    "EXCEPT",
    "EXCLUDE",
    "EXCLUSIVE",
    "EXISTS",
    "EXPLAIN",
    "FAIL",
    "FILTER",
    "FIRST",
    "FOLLOWING",
    "FOR",
    "FOREIGN",
    "FROM",
    "FULL",
    "GENERATED",
    "GLOB",
    "GROUP",
    "GROUPS",
    "HAVING",
    "IF",
    "IGNORE",
    "IMMEDIATE",
    "IN",
    "INDEX",
    "INDEXED",
    "INITIALLY",
    "INNER",
    "INSERT",
    "INSTEAD",
    "INTERSECT",
    "INTO",
    "IS",
    "ISNULL",
    "JOIN",
    "KEY",
    "LEFT",
    "LIKE",
    "LIMIT",
    "MATCH",
    "MATERIALIZED",
    "NATURAL",
    "NO",
    "NOT",
    "NOTHING",
    "NOTNULL",
    "NULL",
    "NULLS",
    "OF",
    "OFFSET",
    "ON",
    "OR",
    "ORDER",
    "OTHERS",
    "OUTER",
    "OVER",
    "PARTITION",
    "PLAN",
    "PRAGMA",
    "PRECEDING",
    "PRIMARY",
    "QUERY",
    "RAISE",
    "RANGE",
    "RECURSIVE",
    "REFERENCES",
    "REGEXP",
    "REINDEX",
    "RELEASE",
    "RENAME",
    "REPLACE",
    "RESTRICT",
    "RETURNING",
    "RIGHT",
    "ROLLBACK",
    "ROW",
    "ROWS",
    "SAVEPOINT",
    "SELECT",
    "SET",
    "TABLE",
    "TEMP",
    "TEMPORARY",
    "THEN",
    "TIES",
    "TO",
    "TRANSACTION",
    "TRIGGER",
    "UNBOUNDED",
    "UNION",
    "UNIQUE",
    "UPDATE",
    "USING",
    "VACUUM",
    "VALUES",
    "VIEW",
    "VIRTUAL",
    "WHEN",
    "WHERE",
    "WINDOW",
    "WITH",
    "WITHOUT",
];

fn is_sqlite_keyword(name: &str) -> bool {
    SQLITE_KEYWORDS
        .binary_search_by(|kw| {
            let a = kw.bytes();
            let b = name.bytes().map(|c| c.to_ascii_uppercase());
            a.cmp(b)
        })
        .is_ok()
}

pub(crate) fn ident(name: &str) -> String {
    let simple = !name.is_empty()
        && name
            .bytes()
            .enumerate()
            .all(|(i, b)| b.is_ascii_alphabetic() || b == b'_' || (i > 0 && b.is_ascii_digit()));
    if simple && !is_sqlite_keyword(name) {
        name.to_string()
    } else {
        format!("\"{}\"", name.replace('"', "\"\""))
    }
}
