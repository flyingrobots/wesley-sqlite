use pretty_assertions::assert_eq;
use rusqlite::Connection;
use serde_json::{json, Value};
use wesley_sqlite::{emit_ddl, emit_migration};

fn base_user_ir(fields: Value, pk: Value, indexes: Value) -> Value {
    let mut directives = serde_json::Map::new();
    directives.insert(
        "wes_table".to_string(),
        json!({ "name": "users", "strict": true }),
    );
    directives.insert("wes_pk".to_string(), pk);
    if !indexes.is_null() {
        directives.insert("wes_index".to_string(), indexes);
    }

    json!({
        "version": "1.0.0",
        "types": [
            {
                "name": "User",
                "kind": "OBJECT",
                "directives": directives,
                "fields": fields
            }
        ]
    })
}

fn table_schema_snapshot(
    conn: &Connection,
    table: &str,
) -> Vec<(String, String, i64, Option<String>, i64)> {
    let mut stmt = conn
        .prepare(&format!("PRAGMA table_info({table})"))
        .expect("prepare table_info");
    stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, i64>(3)?,
            row.get::<_, Option<String>>(4)?,
            row.get::<_, i64>(5)?,
        ))
    })
    .expect("query table_info")
    .map(|r| r.expect("row"))
    .collect()
}

fn index_names(conn: &Connection, table: &str) -> Vec<String> {
    let mut stmt = conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'index' AND tbl_name = ?1 AND name NOT LIKE 'sqlite_autoindex_%' ORDER BY name")
        .expect("prepare index query");
    stmt.query_map([table], |row| row.get::<_, String>(0))
        .expect("query indexes")
        .map(|r| r.expect("row"))
        .collect()
}

#[test]
fn empty_diff_emits_no_migration_sql() {
    let ir = base_user_ir(
        json!([
            { "name": "id", "type": { "base": "Int", "nullable": false, "isList": false }, "directives": {} },
            { "name": "email", "type": { "base": "String", "nullable": false, "isList": false }, "directives": {} }
        ]),
        json!({ "columns": ["id"] }),
        json!([{ "name": "users_email_idx", "columns": ["email"], "unique": true }]),
    );

    let sql = emit_migration(&ir.to_string(), &ir.to_string()).expect("emit_migration");
    assert_eq!(sql, "");
}

#[test]
fn additive_column_emits_alter_table_add_column_and_preserves_data() {
    let from_ir = base_user_ir(
        json!([
            { "name": "id", "type": { "base": "Int", "nullable": false, "isList": false }, "directives": {} },
            { "name": "email", "type": { "base": "String", "nullable": false, "isList": false }, "directives": {} }
        ]),
        json!({ "columns": ["id"] }),
        Value::Null,
    );

    let to_ir = base_user_ir(
        json!([
            { "name": "id", "type": { "base": "Int", "nullable": false, "isList": false }, "directives": {} },
            { "name": "email", "type": { "base": "String", "nullable": false, "isList": false }, "directives": {} },
            { "name": "bio", "type": { "base": "String", "nullable": true, "isList": false }, "directives": {} },
            { "name": "role", "type": { "base": "String", "nullable": false, "isList": false }, "directives": { "wes_default": { "expr": "'member'" } } }
        ]),
        json!({ "columns": ["id"] }),
        Value::Null,
    );

    let migration =
        emit_migration(&from_ir.to_string(), &to_ir.to_string()).expect("emit_migration");
    assert_eq!(
        migration,
        "ALTER TABLE users ADD COLUMN bio TEXT;\nALTER TABLE users ADD COLUMN role TEXT NOT NULL DEFAULT 'member';\n"
    );

    let conn = Connection::open_in_memory().expect("open sqlite");
    conn.execute_batch(&emit_ddl(&from_ir.to_string()).expect("from ddl"))
        .expect("apply from ddl");
    conn.execute(
        "INSERT INTO users (id, email) VALUES (1, 'ada@example.com')",
        [],
    )
    .expect("seed row");

    conn.execute_batch(&migration).expect("apply migration");

    let row: (i64, String, Option<String>, String) = conn
        .query_row(
            "SELECT id, email, bio, role FROM users WHERE id = 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .expect("select migrated row");
    assert_eq!(
        row,
        (1, "ada@example.com".to_string(), None, "member".to_string())
    );

    // Verify schema parity with fresh emit_ddl(to_ir)
    let fresh = Connection::open_in_memory().expect("open fresh sqlite");
    fresh
        .execute_batch(&emit_ddl(&to_ir.to_string()).expect("to ddl"))
        .expect("apply to ddl");
    assert_eq!(
        table_schema_snapshot(&conn, "users"),
        table_schema_snapshot(&fresh, "users")
    );
}

#[test]
fn index_add_and_drop_updates_indexes_without_rebuild() {
    let from_ir = base_user_ir(
        json!([
            { "name": "id", "type": { "base": "Int", "nullable": false, "isList": false }, "directives": {} },
            { "name": "email", "type": { "base": "String", "nullable": false, "isList": false }, "directives": {} },
            { "name": "handle", "type": { "base": "String", "nullable": false, "isList": false }, "directives": {} }
        ]),
        json!({ "columns": ["id"] }),
        json!([
            { "name": "idx_users_email", "columns": ["email"], "unique": false },
            { "name": "idx_users_legacy", "columns": ["handle"], "unique": false }
        ]),
    );

    let to_ir = base_user_ir(
        json!([
            { "name": "id", "type": { "base": "Int", "nullable": false, "isList": false }, "directives": {} },
            { "name": "email", "type": { "base": "String", "nullable": false, "isList": false }, "directives": {} },
            { "name": "handle", "type": { "base": "String", "nullable": false, "isList": false }, "directives": {} }
        ]),
        json!({ "columns": ["id"] }),
        json!([
            { "name": "idx_users_email", "columns": ["email"], "unique": true },
            { "name": "idx_users_handle", "columns": ["handle"], "unique": true }
        ]),
    );

    let migration =
        emit_migration(&from_ir.to_string(), &to_ir.to_string()).expect("emit_migration");
    assert!(!migration.contains("PRAGMA foreign_keys=OFF"));
    assert!(migration.contains("DROP INDEX IF EXISTS idx_users_legacy;"));
    assert!(migration.contains("DROP INDEX IF EXISTS idx_users_email;"));
    assert!(
        migration.contains("CREATE UNIQUE INDEX IF NOT EXISTS idx_users_email ON users (email);")
    );
    assert!(
        migration.contains("CREATE UNIQUE INDEX IF NOT EXISTS idx_users_handle ON users (handle);")
    );

    let conn = Connection::open_in_memory().expect("open sqlite");
    conn.execute_batch(&emit_ddl(&from_ir.to_string()).expect("from ddl"))
        .expect("apply from ddl");
    conn.execute_batch(&migration).expect("apply migration");

    let fresh = Connection::open_in_memory().expect("open fresh sqlite");
    fresh
        .execute_batch(&emit_ddl(&to_ir.to_string()).expect("to ddl"))
        .expect("apply to ddl");

    assert_eq!(index_names(&conn, "users"), index_names(&fresh, "users"));
}

#[test]
fn pk_change_emits_12_step_rebuild_and_preserves_data_and_indexes() {
    let from_ir = base_user_ir(
        json!([
            { "name": "tenant_id", "type": { "base": "String", "nullable": false, "isList": false }, "directives": {} },
            { "name": "id", "type": { "base": "Int", "nullable": false, "isList": false }, "directives": {} },
            { "name": "email", "type": { "base": "String", "nullable": false, "isList": false }, "directives": {} }
        ]),
        json!({ "columns": ["id"] }),
        json!([{ "name": "idx_users_email", "columns": ["email"], "unique": true }]),
    );

    let to_ir = base_user_ir(
        json!([
            { "name": "tenant_id", "type": { "base": "String", "nullable": false, "isList": false }, "directives": {} },
            { "name": "id", "type": { "base": "Int", "nullable": false, "isList": false }, "directives": {} },
            { "name": "email", "type": { "base": "String", "nullable": false, "isList": false }, "directives": {} }
        ]),
        json!({ "columns": ["tenant_id", "id"] }),
        json!([{ "name": "idx_users_email", "columns": ["email"], "unique": true }]),
    );

    let migration =
        emit_migration(&from_ir.to_string(), &to_ir.to_string()).expect("emit_migration");
    assert!(migration.contains("PRAGMA foreign_keys=OFF;"));
    assert!(migration.contains("BEGIN;"));
    assert!(migration.contains("CREATE TABLE"));
    assert!(migration.contains("INSERT INTO"));
    assert!(migration.contains("DROP TABLE users;"));
    assert!(migration.contains("RENAME TO users;"));
    assert!(
        migration.contains("CREATE UNIQUE INDEX IF NOT EXISTS idx_users_email ON users (email);")
    );
    assert!(migration.contains("COMMIT;"));
    assert!(migration.contains("PRAGMA foreign_keys=ON;"));

    let conn = Connection::open_in_memory().expect("open sqlite");
    conn.execute_batch(&emit_ddl(&from_ir.to_string()).expect("from ddl"))
        .expect("apply from ddl");
    conn.execute(
        "INSERT INTO users (tenant_id, id, email) VALUES ('t1', 1, 'ada@example.com'), ('t2', 2, 'grace@example.com')",
        [],
    )
    .expect("seed rows");

    conn.execute_batch(&migration).expect("apply migration");

    let mut stmt = conn
        .prepare("SELECT tenant_id, id, email FROM users ORDER BY id")
        .expect("prepare");
    let rows: Vec<(String, i64, String)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .expect("query")
        .map(|r| r.expect("row"))
        .collect();
    assert_eq!(
        rows,
        vec![
            ("t1".to_string(), 1, "ada@example.com".to_string()),
            ("t2".to_string(), 2, "grace@example.com".to_string()),
        ]
    );

    let fresh = Connection::open_in_memory().expect("open fresh sqlite");
    fresh
        .execute_batch(&emit_ddl(&to_ir.to_string()).expect("to ddl"))
        .expect("apply to ddl");
    assert_eq!(
        table_schema_snapshot(&conn, "users"),
        table_schema_snapshot(&fresh, "users")
    );
    assert_eq!(index_names(&conn, "users"), index_names(&fresh, "users"));
}

#[test]
fn column_type_nullability_and_drop_emit_12_step_rebuild_and_preserve_data() {
    let from_ir = base_user_ir(
        json!([
            { "name": "id", "type": { "base": "Int", "nullable": false, "isList": false }, "directives": {} },
            { "name": "bio", "type": { "base": "String", "nullable": false, "isList": false }, "directives": {} },
            { "name": "legacy_note", "type": { "base": "String", "nullable": true, "isList": false }, "directives": {} }
        ]),
        json!({ "columns": ["id"] }),
        Value::Null,
    );

    let to_ir = base_user_ir(
        json!([
            { "name": "id", "type": { "base": "Int", "nullable": false, "isList": false }, "directives": {} },
            { "name": "bio", "type": { "base": "String", "nullable": true, "isList": false }, "directives": {} }
        ]),
        json!({ "columns": ["id"] }),
        Value::Null,
    );

    let migration =
        emit_migration(&from_ir.to_string(), &to_ir.to_string()).expect("emit_migration");
    assert!(migration.contains("PRAGMA foreign_keys=OFF;"));
    assert!(migration.contains("DROP TABLE users;"));
    assert!(migration.contains("PRAGMA foreign_keys=ON;"));

    let conn = Connection::open_in_memory().expect("open sqlite");
    conn.execute_batch(&emit_ddl(&from_ir.to_string()).expect("from ddl"))
        .expect("apply from ddl");
    conn.execute(
        "INSERT INTO users (id, bio, legacy_note) VALUES (1, 'hello', 'drop me')",
        [],
    )
    .expect("seed row");

    conn.execute_batch(&migration).expect("apply migration");

    let row: (i64, Option<String>) = conn
        .query_row("SELECT id, bio FROM users WHERE id = 1", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .expect("select migrated row");
    assert_eq!(row, (1, Some("hello".to_string())));

    let fresh = Connection::open_in_memory().expect("open fresh sqlite");
    fresh
        .execute_batch(&emit_ddl(&to_ir.to_string()).expect("to ddl"))
        .expect("apply to ddl");
    assert_eq!(
        table_schema_snapshot(&conn, "users"),
        table_schema_snapshot(&fresh, "users")
    );
}

#[test]
fn rebuild_migration_and_parity_handle_sqlite_keyword_identifiers() {
    let from_ir = json!({
        "version": "1.0.0",
        "types": [
            {
                "name": "Order",
                "kind": "OBJECT",
                "directives": {
                    "wes_table": { "name": "order" },
                    "wes_pk": { "columns": ["key"] }
                },
                "fields": [
                    { "name": "key", "type": { "base": "String", "nullable": false, "isList": false }, "directives": {} },
                    { "name": "group", "type": { "base": "String", "nullable": true, "isList": false }, "directives": {} },
                    { "name": "default", "type": { "base": "Int", "nullable": false, "isList": false }, "directives": {} }
                ]
            }
        ]
    });
    let to_ir = json!({
        "version": "1.0.0",
        "types": [
            {
                "name": "Order",
                "kind": "OBJECT",
                "directives": {
                    "wes_table": { "name": "order" },
                    "wes_pk": { "columns": ["key", "group"] },
                    "wes_index": [
                        { "name": "index", "columns": ["default"], "unique": false }
                    ]
                },
                "fields": [
                    { "name": "key", "type": { "base": "String", "nullable": false, "isList": false }, "directives": {} },
                    { "name": "group", "type": { "base": "String", "nullable": false, "isList": false }, "directives": { "wes_default": { "expr": "'general'" } } },
                    { "name": "default", "type": { "base": "Int", "nullable": false, "isList": false }, "directives": {} }
                ]
            }
        ]
    });

    let init_sql = emit_ddl(&from_ir.to_string()).expect("init ddl");
    let mig_sql = emit_migration(&from_ir.to_string(), &to_ir.to_string()).expect("migration sql");
    assert!(
        mig_sql.contains("CREATE TABLE _order_new ("),
        "got:\n{mig_sql}"
    );
    assert!(
        mig_sql.contains("INSERT INTO _order_new (\"key\", \"group\", \"default\")"),
        "got:\n{mig_sql}"
    );
    assert!(mig_sql.contains("DROP TABLE \"order\";"), "got:\n{mig_sql}");
    assert!(
        mig_sql.contains("ALTER TABLE _order_new RENAME TO \"order\";"),
        "got:\n{mig_sql}"
    );

    let dir = std::env::temp_dir().join(format!(
        "wesley_sqlite_kw_mig_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("time")
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).expect("mkdir");
    std::fs::write(dir.join("0001_init.sql"), &init_sql).expect("write 0001");
    std::fs::write(dir.join("0002_rebuild.sql"), &mig_sql).expect("write 0002");

    // Execute directly against a DB with existing row to verify data preservation.
    let conn = Connection::open_in_memory().expect("open sqlite");
    conn.execute_batch(&init_sql).expect("apply init");
    conn.execute(
        "INSERT INTO \"order\" (\"key\", \"group\", \"default\") VALUES ('k1', 'g1', 7)",
        [],
    )
    .expect("seed row");
    conn.execute_batch(&mig_sql)
        .expect("apply rebuild migration");
    let val: i64 = conn
        .query_row(
            "SELECT \"default\" FROM \"order\" WHERE \"key\" = 'k1' AND \"group\" = 'g1'",
            [],
            |r| r.get(0),
        )
        .expect("query rebuilt row");
    assert_eq!(val, 7);

    let report = wesley_sqlite::check_parity(&to_ir.to_string(), &dir).expect("check parity");
    assert!(report.is_match(), "parity diffs: {:?}", report.diffs);

    let _ = std::fs::remove_dir_all(&dir);
}

fn role_schema(role: Option<(bool, Value)>) -> String {
    let mut fields = vec![json!({
        "name":"id", "type":{"base":"Int","nullable":false,"isList":false}, "directives":{}
    })];
    if let Some((nullable, directives)) = role {
        fields.push(json!({
            "name":"role", "type":{"base":"String","nullable":nullable,"isList":false}, "directives":directives
        }));
    }
    base_user_ir(json!(fields), json!({"columns":["id"]}), Value::Null).to_string()
}

#[test]
fn required_addition_needs_a_default() {
    let to = role_schema(Some((false, json!({}))));
    let err = emit_migration(&role_schema(None), &to).unwrap_err();
    assert!(err.to_string().contains("users.role"));
    assert!(err.to_string().contains("@default"));
}

#[test]
fn required_tightening_needs_a_default() {
    let from = role_schema(Some((true, json!({}))));
    let to = role_schema(Some((false, json!({}))));
    assert!(emit_migration(&from, &to).is_err());
}

#[test]
fn required_tightening_backfills_only_nulls() {
    let from = role_schema(Some((true, json!({}))));
    let to = role_schema(Some((false, json!({"wes_default":{"expr":"'member'"}}))));
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(&emit_ddl(&from).unwrap()).unwrap();
    conn.execute_batch("INSERT INTO users VALUES (1,NULL),(2,'admin')")
        .unwrap();
    conn.execute_batch(&emit_migration(&from, &to).unwrap())
        .unwrap();
    let roles: String = conn
        .query_row(
            "SELECT group_concat(role ORDER BY id) FROM users",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(roles, "member,admin");
}
