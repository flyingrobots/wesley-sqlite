use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};
use wesley_sqlite::migrate::write_numbered_migration;
use wesley_sqlite::{check_parity, emit_ddl, emit_migration};

struct TempDir(PathBuf);

impl TempDir {
    fn new(prefix: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("{prefix}_{}_{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn users_ir(strict: bool, fields: Value, pk: Value, indexes: Value) -> Value {
    let mut directives = serde_json::Map::new();
    directives.insert(
        "wes_table".to_string(),
        json!({ "name": "users", "strict": strict }),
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

#[test]
fn parity_passes_after_additive_alter_table_and_index_migration() {
    let tmp = TempDir::new("wesley_parity_additive");
    let v1 = users_ir(
        true,
        json!([
            { "name": "id", "type": { "base": "Int", "nullable": false, "isList": false }, "directives": {} },
            { "name": "email", "type": { "base": "String", "nullable": false, "isList": false }, "directives": {} }
        ]),
        json!({ "columns": ["id"] }),
        Value::Null,
    );
    let v2 = users_ir(
        true,
        json!([
            { "name": "id", "type": { "base": "Int", "nullable": false, "isList": false }, "directives": {} },
            { "name": "email", "type": { "base": "String", "nullable": false, "isList": false }, "directives": {} },
            { "name": "bio", "type": { "base": "String", "nullable": true, "isList": false }, "directives": {} }
        ]),
        json!({ "columns": ["id"] }),
        json!([{ "name": "idx_users_email", "columns": ["email"], "unique": true }]),
    );

    let ddl_v1 = emit_ddl(&v1.to_string()).expect("ddl v1");
    let mig_v2 = emit_migration(&v1.to_string(), &v2.to_string()).expect("mig v2");
    assert!(mig_v2.contains("ALTER TABLE users ADD COLUMN bio TEXT;"));

    write_numbered_migration(tmp.path(), &ddl_v1, Some("init")).expect("write 0001");
    write_numbered_migration(tmp.path(), &mig_v2, Some("add_bio")).expect("write 0002");

    let report = check_parity(&v2.to_string(), tmp.path()).expect("check_parity");
    assert!(
        report.is_match(),
        "expected parity match, got: {:?}",
        report.diffs
    );
}

#[test]
fn parity_passes_after_12_step_structural_rebuild() {
    let tmp = TempDir::new("wesley_parity_rebuild");
    let v1 = users_ir(
        true,
        json!([
            { "name": "tenant_id", "type": { "base": "String", "nullable": false, "isList": false }, "directives": {} },
            { "name": "id", "type": { "base": "Int", "nullable": false, "isList": false }, "directives": {} },
            { "name": "legacy", "type": { "base": "String", "nullable": true, "isList": false }, "directives": {} }
        ]),
        json!({ "columns": ["id"] }),
        Value::Null,
    );
    let v2 = users_ir(
        true,
        json!([
            { "name": "tenant_id", "type": { "base": "String", "nullable": false, "isList": false }, "directives": {} },
            { "name": "id", "type": { "base": "Int", "nullable": false, "isList": false }, "directives": {} }
        ]),
        json!({ "columns": ["tenant_id", "id"] }),
        json!([{ "name": "idx_users_tenant", "columns": ["tenant_id"], "unique": false }]),
    );

    let ddl_v1 = emit_ddl(&v1.to_string()).expect("ddl v1");
    let mig_v2 = emit_migration(&v1.to_string(), &v2.to_string()).expect("mig v2");
    assert!(mig_v2.contains("PRAGMA foreign_keys=OFF;"));

    write_numbered_migration(tmp.path(), &ddl_v1, Some("init")).expect("write 0001");
    write_numbered_migration(tmp.path(), &mig_v2, Some("rebuild_pk")).expect("write 0002");

    let report = check_parity(&v2.to_string(), tmp.path()).expect("check_parity");
    assert!(
        report.is_match(),
        "expected parity match, got: {:?}",
        report.diffs
    );
}

#[test]
fn parity_detects_missing_table_column_index_and_strict_drift() {
    let ir = users_ir(
        true,
        json!([
            { "name": "id", "type": { "base": "Int", "nullable": false, "isList": false }, "directives": {} },
            { "name": "email", "type": { "base": "String", "nullable": false, "isList": false }, "directives": {} }
        ]),
        json!({ "columns": ["id"] }),
        json!([{ "name": "idx_users_email", "columns": ["email"], "unique": true }]),
    );

    // 1. Missing table
    let tmp_missing = TempDir::new("wesley_parity_missing_table");
    let report = check_parity(&ir.to_string(), tmp_missing.path()).expect("check_parity");
    assert!(!report.is_match());
    assert!(
        report
            .diffs
            .iter()
            .any(|d| d.contains("table `users`: missing in migrated DB")),
        "diffs: {:?}",
        report.diffs
    );

    // 2. Column mismatch (nullable instead of NOT NULL)
    let tmp_col = TempDir::new("wesley_parity_col_mismatch");
    std::fs::write(
        tmp_col.path().join("0001_init.sql"),
        "CREATE TABLE users (id INTEGER NOT NULL, email TEXT, PRIMARY KEY (id)) STRICT;\nCREATE UNIQUE INDEX idx_users_email ON users (email);\n",
    )
    .expect("write sql");
    let report = check_parity(&ir.to_string(), tmp_col.path()).expect("check_parity");
    assert!(!report.is_match());
    assert!(
        report
            .diffs
            .iter()
            .any(|d| d.contains("column #1 mismatch")),
        "diffs: {:?}",
        report.diffs
    );

    // 3. Index mismatch (non-unique instead of unique)
    let tmp_idx = TempDir::new("wesley_parity_idx_mismatch");
    std::fs::write(
        tmp_idx.path().join("0001_init.sql"),
        "CREATE TABLE users (id INTEGER NOT NULL, email TEXT NOT NULL, PRIMARY KEY (id)) STRICT;\nCREATE INDEX idx_users_email ON users (email);\n",
    )
    .expect("write sql");
    let report = check_parity(&ir.to_string(), tmp_idx.path()).expect("check_parity");
    assert!(!report.is_match());
    assert!(
        report
            .diffs
            .iter()
            .any(|d| d.contains("index `idx_users_email` mismatch")),
        "diffs: {:?}",
        report.diffs
    );

    // 4. Non-STRICT mismatch
    let tmp_strict = TempDir::new("wesley_parity_strict_mismatch");
    std::fs::write(
        tmp_strict.path().join("0001_init.sql"),
        "CREATE TABLE users (id INTEGER NOT NULL, email TEXT NOT NULL, PRIMARY KEY (id));\nCREATE UNIQUE INDEX idx_users_email ON users (email);\n",
    )
    .expect("write sql");
    let report = check_parity(&ir.to_string(), tmp_strict.path()).expect("check_parity");
    assert!(!report.is_match());
    assert!(
        report.diffs.iter().any(|d| d.contains("STRICT mismatch")),
        "diffs: {:?}",
        report.diffs
    );
}

#[test]
#[ignore = "pending default semantics fix"]
fn parity_reports_missing_sqlite_prefixed_user_tables() {
    let tmp = TempDir::new("legal_prefix");
    let mut ir = users_ir(
        true,
        json!([{"name":"id","type":{"base":"Int","nullable":false,"isList":false},"directives":{}}]),
        json!({"columns":["id"]}),
        Value::Null,
    );
    ir["types"][0]["directives"]["wes_table"]["name"] = json!("sqlitefoo");
    let report = check_parity(&ir.to_string(), tmp.path()).unwrap();
    assert!(report
        .diffs
        .iter()
        .any(|d| d.contains("sqlitefoo") && d.contains("missing")));
}
