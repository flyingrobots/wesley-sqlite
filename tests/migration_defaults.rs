#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test code fails loudly"
)]

use rusqlite::Connection;
use wesley_sqlite::ir::{Column, Schema, SqliteType, Table};
use wesley_sqlite::{ddl, migrate, Error};

fn column(name: &str, ty: SqliteType, default: Option<&str>) -> Column {
    Column {
        name: name.into(),
        sqlite_type: ty,
        nullable: false,
        default: default.map(str::to_owned),
    }
}

fn users(columns: Vec<Column>, key: &str) -> Schema {
    Schema {
        tables: vec![Table {
            name: "users".into(),
            strict: true,
            columns,
            primary_key: vec![key.into()],
            indexes: vec![],
        }],
    }
}

fn seeded(from: &Schema, rows: &str) -> Connection {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch(&ddl::emit(from)).unwrap();
    db.execute_batch(&format!("INSERT INTO users VALUES {rows};"))
        .unwrap();
    db
}

fn compare_default(source: &str, default: &str, ty: SqliteType, shadow: &str) {
    let mut field = column("value", ty, None);
    field.nullable = true;
    let from = users(
        vec![
            column("id", SqliteType::Integer, None),
            column(source, ty, None),
            field,
        ],
        "id",
    );
    let mut to = from.clone();
    to.tables[0].columns[2] = column("value", ty, Some(default));
    let db = seeded(&from, &format!("(1,{shadow},NULL),(2,{shadow},{shadow})"));
    db.execute_batch(&migrate::emit(&from, &to).unwrap())
        .unwrap();
    db.execute_batch(&format!(
        "INSERT INTO users(id,{source}) VALUES(3,{shadow});"
    ))
    .unwrap();
    let values: Vec<rusqlite::types::Value> = db
        .prepare("SELECT value FROM users ORDER BY id")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(values[0], values[2], "{default}");
    assert_ne!(values[1], values[2]);
}

#[test]
#[ignore = "pending default semantics fix"]
fn boolean_defaults_ignore_source_names() {
    compare_default("true", "TRUE", SqliteType::Integer, "0");
    compare_default("false", "FALSE", SqliteType::Integer, "1");
}

#[test]
#[ignore = "pending default semantics fix"]
fn quoted_defaults_ignore_source_names() {
    compare_default("guest", r#""guest""#, SqliteType::Text, "'admin'");
}

#[test]
#[ignore = "pending default semantics fix"]
fn dynamic_defaults_populate_appended_columns() {
    for expr in [
        "CURRENT_TIMESTAMP",
        "current_date",
        "CURRENT_TIME",
        "(lower('MEMBER'))",
    ] {
        let from = users(vec![column("id", SqliteType::Integer, None)], "id");
        let mut to = from.clone();
        to.tables[0]
            .columns
            .push(column("value", SqliteType::Text, Some(expr)));
        let db = seeded(&from, "(1),(2)");
        db.execute_batch(&migrate::emit(&from, &to).unwrap())
            .unwrap();
        let count: i64 = db
            .query_row("SELECT count(value) FROM users", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 2);
    }
}

#[test]
#[ignore = "pending default semantics fix"]
fn equivalent_null_defaults_do_not_supply_required_values() {
    for expr in ["(NULL)", "NULL /* no value */", "(( /* x */ NuLl -- x\n ))"] {
        let mut from = users(vec![column("id", SqliteType::Integer, None)], "id");
        let mut to = from.clone();
        to.tables[0]
            .columns
            .push(column("value", SqliteType::Text, Some(expr)));
        assert!(
            matches!(
                migrate::emit(&from, &to),
                Err(Error::MissingBackfill { .. })
            ),
            "{expr}"
        );
        let mut old = column("value", SqliteType::Text, None);
        old.nullable = true;
        from.tables[0].columns.push(old);
        assert!(
            matches!(
                migrate::emit(&from, &to),
                Err(Error::MissingBackfill { .. })
            ),
            "{expr}"
        );
    }
}

#[test]
#[ignore = "pending default semantics fix"]
fn new_integer_primary_key_is_generated_for_each_row() {
    let email = column("email", SqliteType::Text, None);
    let from = users(vec![email.clone()], "email");
    let to = users(vec![email, column("id", SqliteType::Integer, None)], "id");
    let db = seeded(&from, "('a'),('b')");
    db.execute_batch(&migrate::emit(&from, &to).unwrap())
        .unwrap();
    let count: i64 = db
        .query_row(
            "SELECT count(DISTINCT id) FROM users WHERE email IN ('a','b')",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(count, 2);
}

#[test]
#[ignore = "pending default semantics fix"]
fn compound_boolean_defaults_ignore_source_names() {
    compare_default(
        "false",
        "(CASE WHEN FALSE THEN 1 ELSE 2 END)",
        SqliteType::Integer,
        "1",
    );
}

#[test]
#[ignore = "pending default semantics fix"]
fn bare_text_defaults_ignore_source_names() {
    compare_default("guest", "guest", SqliteType::Text, "'admin'");
}
