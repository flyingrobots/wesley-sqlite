use pretty_assertions::assert_eq;
use rusqlite::Connection;
use serde_json::json;
use wesley_sqlite::{emit_ddl, ir, Error};

#[test]
fn golden_repo_snapshot_ddl_and_executes_in_strict_sqlite() {
    let ir = json!({
        "version": "1.0.0",
        "types": [
            {
                "name": "RepoSnapshot",
                "kind": "OBJECT",
                "directives": {
                    "wes_table": { "name": "repo_snapshot", "strict": true },
                    "wes_pk": { "columns": ["run", "seq"] },
                    "wes_index": [
                        { "name": "repo_snapshot_repo", "columns": ["owner", "name", "observed_at"] },
                        { "name": "repo_snapshot_owner", "columns": ["owner"] }
                    ]
                },
                "fields": [
                    {
                        "name": "run",
                        "type": { "base": "String", "nullable": false, "isList": false },
                        "directives": {}
                    },
                    {
                        "name": "seq",
                        "type": { "base": "Int", "nullable": false, "isList": false },
                        "directives": {}
                    },
                    {
                        "name": "owner",
                        "type": { "base": "String", "nullable": false, "isList": false },
                        "directives": {}
                    },
                    {
                        "name": "name",
                        "type": { "base": "String", "nullable": false, "isList": false },
                        "directives": {}
                    },
                    {
                        "name": "stars",
                        "type": { "base": "Int", "nullable": false, "isList": false },
                        "directives": { "wes_default": { "expr": "0" } }
                    },
                    {
                        "name": "is_fork",
                        "type": { "base": "Boolean", "nullable": false, "isList": false },
                        "directives": { "wes_default": { "expr": "0" } }
                    },
                    {
                        "name": "score",
                        "type": { "base": "Float", "nullable": true, "isList": false },
                        "directives": {}
                    },
                    {
                        "name": "observed_at",
                        "type": { "base": "Int64", "nullable": false, "isList": false },
                        "directives": {}
                    }
                ]
            }
        ]
    });

    let sql = emit_ddl(&ir.to_string()).expect("emit_ddl");
    let expected = "\
CREATE TABLE IF NOT EXISTS repo_snapshot (
  run TEXT NOT NULL,
  seq INTEGER NOT NULL,
  owner TEXT NOT NULL,
  name TEXT NOT NULL,
  stars INTEGER NOT NULL DEFAULT 0,
  is_fork INTEGER NOT NULL DEFAULT 0,
  score REAL,
  observed_at INTEGER NOT NULL,
  PRIMARY KEY (run, seq)
) STRICT;

CREATE INDEX IF NOT EXISTS repo_snapshot_repo ON repo_snapshot (owner, name, observed_at);
CREATE INDEX IF NOT EXISTS repo_snapshot_owner ON repo_snapshot (owner);
";
    assert_eq!(sql, expected);

    // Execute in bundled SQLite (3.37+ STRICT) and verify STRICT enforcement.
    let conn = Connection::open_in_memory().expect("open in-memory sqlite");
    conn.execute_batch(&sql).expect("execute emitted DDL");

    // Valid insert succeeds.
    conn.execute(
        "INSERT INTO repo_snapshot (run, seq, owner, name, observed_at) VALUES (?1, ?2, ?3, ?4, ?5)",
        rusqlite::params!["r1", 1, "flyingrobots", "wesley-sqlite", 1700000000_i64],
    )
    .expect("valid insert");

    // STRICT mode rejects inserting text into INTEGER column `seq`.
    let err = conn
        .execute(
            "INSERT INTO repo_snapshot (run, seq, owner, name, observed_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            rusqlite::params!["r1", "not_an_int", "flyingrobots", "wesley-sqlite", 1700000000_i64],
        )
        .expect_err("STRICT table must reject wrong type");
    assert!(
        err.to_string()
            .contains("cannot store TEXT value in INTEGER column"),
        "unexpected error: {err}"
    );
}

#[test]
fn scalar_mapping_covers_all_supported_types() {
    let ir = json!({
        "version": "1.0.0",
        "types": [
            {
                "name": "Status",
                "kind": "ENUM",
                "directives": {},
                "enumValues": ["OPEN", "CLOSED"]
            },
            {
                "name": "AllScalars",
                "kind": "OBJECT",
                "directives": {
                    "table": { "name": "all_scalars" },
                    "primaryKey": { "columns": ["id"] }
                },
                "fields": [
                    { "name": "id", "type": { "base": "ID", "nullable": false, "isList": false }, "directives": {} },
                    { "name": "title", "type": { "base": "String", "nullable": false, "isList": false }, "directives": {} },
                    { "name": "count", "type": { "base": "Int", "nullable": false, "isList": false }, "directives": {} },
                    { "name": "big", "type": { "base": "Int64", "nullable": false, "isList": false }, "directives": {} },
                    { "name": "active", "type": { "base": "Boolean", "nullable": false, "isList": false }, "directives": {} },
                    { "name": "ratio", "type": { "base": "Float", "nullable": true, "isList": false }, "directives": {} },
                    { "name": "raw", "type": { "base": "Bytes", "nullable": true, "isList": false }, "directives": {} },
                    { "name": "meta", "type": { "base": "JSON", "nullable": true, "isList": false }, "directives": {} },
                    { "name": "status", "type": { "base": "Status", "nullable": false, "isList": false }, "directives": {} }
                ]
            }
        ]
    });

    let schema = ir::parse_ir_str(&ir.to_string()).expect("parse_ir_str");
    assert_eq!(schema.tables.len(), 1);
    let cols = &schema.tables[0].columns;
    let mapped: Vec<(&str, &str, bool)> = cols
        .iter()
        .map(|c| (c.name.as_str(), c.sqlite_type.as_sql(), c.nullable))
        .collect();
    assert_eq!(
        mapped,
        vec![
            ("id", "TEXT", false),
            ("title", "TEXT", false),
            ("count", "INTEGER", false),
            ("big", "INTEGER", false),
            ("active", "INTEGER", false),
            ("ratio", "REAL", true),
            ("raw", "BLOB", true),
            ("meta", "TEXT", true),
            ("status", "TEXT", false),
        ]
    );

    let sql = emit_ddl(&ir.to_string()).expect("emit_ddl");
    let conn = Connection::open_in_memory().expect("open sqlite");
    conn.execute_batch(&sql).expect("execute all_scalars DDL");
}

#[test]
fn tolerates_foreign_directives_and_skips_non_table_types() {
    let ir = json!({
        "version": "1.0.0",
        "types": [
            {
                "name": "AccountObserved",
                "kind": "OBJECT",
                "directives": {
                    "parley_vous_message": { "id": "gh-profile.account", "version": "1.0.0", "title": "account" },
                    "parley_vous_closed": true,
                    "cli_command": { "name": "observe" },
                    "domain": { "name": "telemetry" }
                },
                "fields": [
                    {
                        "name": "login",
                        "type": { "base": "String", "nullable": false, "isList": false },
                        "directives": {
                            "parley_vous_minLength": { "value": 1 }
                        }
                    }
                ]
            },
            {
                "name": "AccountRow",
                "kind": "OBJECT",
                "directives": {
                    "wes_table": { "name": "account_row", "strict": true },
                    "wes_pk": { "columns": ["login"] },
                    "parley_vous_closed": true,
                    "cli_output": true,
                    "domain": "storage"
                },
                "fields": [
                    {
                        "name": "login",
                        "type": { "base": "String", "nullable": false, "isList": false },
                        "directives": {
                            "parley_vous_minLength": { "value": 1 },
                            "cli_arg": { "short": "l" }
                        }
                    }
                ]
            }
        ]
    });

    let sql = emit_ddl(&ir.to_string()).expect("foreign directives must be ignored");
    assert!(!sql.contains("AccountObserved"));
    assert!(sql.contains("CREATE TABLE IF NOT EXISTS account_row"));
}

#[test]
fn supports_non_strict_table_and_single_index_object() {
    let ir = json!({
        "version": "1.0.0",
        "types": [
            {
                "name": "Legacy",
                "kind": "OBJECT",
                "directives": {
                    "wes_table": { "name": "legacy_tbl", "strict": false },
                    "wes_pk": { "columns": ["id"] },
                    "wes_index": { "name": "legacy_name_idx", "columns": ["name"] }
                },
                "fields": [
                    { "name": "id", "type": { "base": "Int", "nullable": false, "isList": false }, "directives": {} },
                    { "name": "name", "type": { "base": "String", "nullable": true, "isList": false }, "directives": {} }
                ]
            }
        ]
    });

    let sql = emit_ddl(&ir.to_string()).expect("emit_ddl");
    assert!(!sql.contains("STRICT"));
    assert!(sql.contains("CREATE INDEX IF NOT EXISTS legacy_name_idx ON legacy_tbl (name);"));
    let conn = Connection::open_in_memory().expect("open sqlite");
    conn.execute_batch(&sql).expect("execute non-strict DDL");
}

#[test]
fn rejects_unsupported_ir_version() {
    let ir = json!({
        "version": "2.0.0",
        "types": []
    });
    let err = emit_ddl(&ir.to_string()).expect_err("must reject 2.0.0");
    assert!(matches!(err, Error::UnsupportedIrVersion(_)));
}

#[test]
fn rejects_unknown_column_in_pk_or_index() {
    let ir = json!({
        "version": "1.0.0",
        "types": [
            {
                "name": "BadPk",
                "kind": "OBJECT",
                "directives": {
                    "wes_table": { "name": "bad_pk" },
                    "wes_pk": { "columns": ["missing_col"] }
                },
                "fields": [
                    { "name": "id", "type": { "base": "Int", "nullable": false, "isList": false }, "directives": {} }
                ]
            }
        ]
    });
    let err = emit_ddl(&ir.to_string()).expect_err("must reject unknown PK column");
    assert!(matches!(err, Error::UnknownColumn { .. }));
}

#[test]
fn quotes_sqlite_reserved_keywords_and_keeps_normal_idents_unquoted() {
    let ir = json!({
        "version": "1.0.0",
        "types": [
            {
                "name": "Order",
                "kind": "OBJECT",
                "directives": {
                    "wes_table": { "name": "order" },
                    "wes_pk": { "columns": ["key", "group"] },
                    "wes_index": [
                        { "name": "index", "columns": ["group", "default"], "unique": false }
                    ]
                },
                "fields": [
                    { "name": "key", "type": { "base": "String", "nullable": false, "isList": false }, "directives": {} },
                    { "name": "group", "type": { "base": "String", "nullable": false, "isList": false }, "directives": {} },
                    { "name": "default", "type": { "base": "Int", "nullable": false, "isList": false }, "directives": {} },
                    { "name": "normal_col", "type": { "base": "String", "nullable": true, "isList": false }, "directives": {} }
                ]
            }
        ]
    });

    let sql = emit_ddl(&ir.to_string()).expect("emit keyword DDL");
    assert!(
        sql.contains("CREATE TABLE IF NOT EXISTS \"order\" ("),
        "got:\n{sql}"
    );
    assert!(sql.contains("  \"key\" TEXT NOT NULL,"), "got:\n{sql}");
    assert!(sql.contains("  \"group\" TEXT NOT NULL,"), "got:\n{sql}");
    assert!(
        sql.contains("  \"default\" INTEGER NOT NULL,"),
        "got:\n{sql}"
    );
    assert!(
        sql.contains("  normal_col TEXT"),
        "normal snake_case must stay unquoted:\n{sql}"
    );
    assert!(
        sql.contains("  PRIMARY KEY (\"key\", \"group\")"),
        "got:\n{sql}"
    );
    assert!(
        sql.contains("CREATE INDEX IF NOT EXISTS \"index\" ON \"order\" (\"group\", \"default\");"),
        "got:\n{sql}"
    );

    let conn = Connection::open_in_memory().expect("open sqlite");
    conn.execute_batch(&sql)
        .expect("execute keyword DDL in sqlite");
}
