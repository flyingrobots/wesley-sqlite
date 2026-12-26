use std::io::Write;
use std::process::{Command, Stdio};

use serde_json::json;

#[test]
fn cli_reads_stdin_and_emits_strict_ddl() {
    let ir = json!({
        "version": "1.0.0",
        "types": [
            {
                "name": "Meta",
                "kind": "OBJECT",
                "directives": {
                    "wes_table": { "name": "meta", "strict": true },
                    "wes_pk": { "columns": ["key"] }
                },
                "fields": [
                    { "name": "key", "type": { "base": "String", "nullable": false, "isList": false }, "directives": {} },
                    { "name": "value", "type": { "base": "String", "nullable": false, "isList": false }, "directives": {} }
                ]
            }
        ]
    });

    let mut child = Command::new(env!("CARGO_BIN_EXE_wesley-sqlite"))
        .arg("ddl")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn wesley-sqlite");

    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(ir.to_string().as_bytes())
        .expect("write ir");

    let output = child.wait_with_output().expect("wait");
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).expect("utf8");
    assert_eq!(
        stdout,
        "CREATE TABLE IF NOT EXISTS meta (\n  \"key\" TEXT NOT NULL,\n  value TEXT NOT NULL,\n  PRIMARY KEY (\"key\")\n) STRICT;\n"
    );
}

#[test]
fn cli_emits_typescript_and_bindings_from_stdin() {
    let ir = json!({
        "version": "1.0.0",
        "types": [
            {
                "name": "Meta",
                "kind": "OBJECT",
                "directives": {
                    "wes_table": { "name": "meta", "strict": true },
                    "wes_pk": { "columns": ["key"] }
                },
                "fields": [
                    { "name": "key", "type": { "base": "String", "nullable": false, "isList": false }, "directives": {} },
                    { "name": "value", "type": { "base": "String", "nullable": true, "isList": false }, "directives": {} }
                ]
            }
        ]
    });

    for (subcmd, expected_substr) in [
        ("typescript", "export interface MetaRow {"),
        ("bindings", "export function upsertMeta("),
    ] {
        let mut child = Command::new(env!("CARGO_BIN_EXE_wesley-sqlite"))
            .arg(subcmd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn wesley-sqlite");

        child
            .stdin
            .take()
            .expect("stdin")
            .write_all(ir.to_string().as_bytes())
            .expect("write ir");

        let output = child.wait_with_output().expect("wait");
        assert!(
            output.status.success(),
            "{subcmd} stderr: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8(output.stdout).expect("utf8");
        assert!(
            stdout.contains(expected_substr),
            "{subcmd} stdout missing `{expected_substr}`:\n{stdout}"
        );
    }
}

#[test]
fn cli_migrate_emits_migration_from_two_ir_files() {
    let from_ir = json!({
        "version": "1.0.0",
        "types": [
            {
                "name": "Meta",
                "kind": "OBJECT",
                "directives": {
                    "wes_table": { "name": "meta", "strict": true },
                    "wes_pk": { "columns": ["key"] }
                },
                "fields": [
                    { "name": "key", "type": { "base": "String", "nullable": false, "isList": false }, "directives": {} }
                ]
            }
        ]
    });
    let to_ir = json!({
        "version": "1.0.0",
        "types": [
            {
                "name": "Meta",
                "kind": "OBJECT",
                "directives": {
                    "wes_table": { "name": "meta", "strict": true },
                    "wes_pk": { "columns": ["key"] }
                },
                "fields": [
                    { "name": "key", "type": { "base": "String", "nullable": false, "isList": false }, "directives": {} },
                    { "name": "note", "type": { "base": "String", "nullable": true, "isList": false }, "directives": {} }
                ]
            }
        ]
    });

    let dir = std::env::temp_dir().join("wesley_sqlite_cli_migrate_test");
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let from_path = dir.join("from.ir.json");
    let to_path = dir.join("to.ir.json");
    std::fs::write(&from_path, from_ir.to_string()).expect("write from");
    std::fs::write(&to_path, to_ir.to_string()).expect("write to");

    let output = Command::new(env!("CARGO_BIN_EXE_wesley-sqlite"))
        .arg("migrate")
        .arg("--from")
        .arg(&from_path)
        .arg("--to")
        .arg(&to_path)
        .output()
        .expect("run wesley-sqlite migrate");

    let _ = std::fs::remove_dir_all(&dir);

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).expect("utf8");
    assert_eq!(stdout, "ALTER TABLE meta ADD COLUMN note TEXT;\n");
}

#[test]
fn cli_migrate_check_exits_zero_when_identical_and_nonzero_on_drift() {
    let ir_v1 = json!({
        "version": "1.0.0",
        "types": [
            {
                "name": "Meta",
                "kind": "OBJECT",
                "directives": {
                    "wes_table": { "name": "meta", "strict": true },
                    "wes_pk": { "columns": ["key"] }
                },
                "fields": [
                    { "name": "key", "type": { "base": "String", "nullable": false, "isList": false }, "directives": {} }
                ]
            }
        ]
    });
    let ir_v2 = json!({
        "version": "1.0.0",
        "types": [
            {
                "name": "Meta",
                "kind": "OBJECT",
                "directives": {
                    "wes_table": { "name": "meta", "strict": true },
                    "wes_pk": { "columns": ["key"] }
                },
                "fields": [
                    { "name": "key", "type": { "base": "String", "nullable": false, "isList": false }, "directives": {} },
                    { "name": "note", "type": { "base": "String", "nullable": true, "isList": false }, "directives": {} }
                ]
            }
        ]
    });

    let dir = std::env::temp_dir().join("wesley_sqlite_cli_migrate_check_test");
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let v1_path = dir.join("v1.ir.json");
    let v2_path = dir.join("v2.ir.json");
    std::fs::write(&v1_path, ir_v1.to_string()).expect("write v1");
    std::fs::write(&v2_path, ir_v2.to_string()).expect("write v2");

    let identical = Command::new(env!("CARGO_BIN_EXE_wesley-sqlite"))
        .args(["migrate", "--from"])
        .arg(&v1_path)
        .arg("--to")
        .arg(&v1_path)
        .arg("--check")
        .output()
        .expect("run migrate --check identical");

    let drift = Command::new(env!("CARGO_BIN_EXE_wesley-sqlite"))
        .args(["migrate", "--from"])
        .arg(&v1_path)
        .arg("--to")
        .arg(&v2_path)
        .arg("--check")
        .output()
        .expect("run migrate --check drift");

    let _ = std::fs::remove_dir_all(&dir);

    assert!(
        identical.status.success(),
        "expected exit 0 when identical, stderr: {}",
        String::from_utf8_lossy(&identical.stderr)
    );
    assert!(
        !drift.status.success(),
        "expected non-zero exit on schema drift"
    );
}

#[test]
fn cli_apply_applies_migrations_to_sqlite_db() {
    let dir = std::env::temp_dir().join("wesley_sqlite_cli_apply_test");
    let _ = std::fs::remove_dir_all(&dir);
    let migrations_dir = dir.join("migrations");
    std::fs::create_dir_all(&migrations_dir).expect("create migrations dir");
    let db_path = dir.join("test.db");

    std::fs::write(
        migrations_dir.join("0001_init.sql"),
        "CREATE TABLE items (id TEXT NOT NULL PRIMARY KEY) STRICT;\n",
    )
    .expect("write 0001");

    let output = Command::new(env!("CARGO_BIN_EXE_wesley-sqlite"))
        .arg("apply")
        .arg("--db")
        .arg(&db_path)
        .arg("--migrations")
        .arg(&migrations_dir)
        .output()
        .expect("run wesley-sqlite apply");

    let _ = std::fs::remove_dir_all(&dir);

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn cli_bindings_with_migrations_embeds_migrations_and_apply_helper() {
    let dir = std::env::temp_dir().join("wesley_sqlite_cli_bindings_mig_test");
    let _ = std::fs::remove_dir_all(&dir);
    let mig_dir = dir.join("migrations");
    std::fs::create_dir_all(&mig_dir).expect("create migrations dir");

    let ir = json!({
        "version": "1.0.0",
        "types": [
            {
                "name": "Meta",
                "kind": "OBJECT",
                "directives": {
                    "wes_table": { "name": "meta", "strict": true },
                    "wes_pk": { "columns": ["key"] }
                },
                "fields": [
                    { "name": "key", "type": { "base": "String", "nullable": false, "isList": false }, "directives": {} }
                ]
            }
        ]
    });
    let ir_path = dir.join("schema.ir.json");
    std::fs::write(&ir_path, ir.to_string()).expect("write ir");
    std::fs::write(
        mig_dir.join("0001_init.sql"),
        "CREATE TABLE IF NOT EXISTS meta (key TEXT NOT NULL, PRIMARY KEY (key)) STRICT;\n",
    )
    .expect("write 0001");

    let output = Command::new(env!("CARGO_BIN_EXE_wesley-sqlite"))
        .args(["bindings", "--ir"])
        .arg(&ir_path)
        .arg("--migrations")
        .arg(&mig_dir)
        .output()
        .expect("run bindings --migrations");

    let _ = std::fs::remove_dir_all(&dir);

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).expect("utf8");
    assert!(stdout.contains("\"0001_init.sql\""));
    assert!(stdout.contains("sha256:"));
    assert!(stdout.contains("export function applyMigrations(db: Database): void"));
}

#[test]
fn cli_migrate_with_migrations_dir_auto_numbers_and_is_noop_when_identical() {
    let dir = std::env::temp_dir().join("wesley_sqlite_cli_migrate_dir_test");
    let _ = std::fs::remove_dir_all(&dir);
    let mig_dir = dir.join("migrations");
    std::fs::create_dir_all(&mig_dir).expect("create migrations dir");

    let v1 = json!({
        "version": "1.0.0",
        "types": [
            {
                "name": "Meta",
                "kind": "OBJECT",
                "directives": {
                    "wes_table": { "name": "meta", "strict": true },
                    "wes_pk": { "columns": ["key"] }
                },
                "fields": [
                    { "name": "key", "type": { "base": "String", "nullable": false, "isList": false }, "directives": {} }
                ]
            }
        ]
    });
    let v2 = json!({
        "version": "1.0.0",
        "types": [
            {
                "name": "Meta",
                "kind": "OBJECT",
                "directives": {
                    "wes_table": { "name": "meta", "strict": true },
                    "wes_pk": { "columns": ["key"] }
                },
                "fields": [
                    { "name": "key", "type": { "base": "String", "nullable": false, "isList": false }, "directives": {} },
                    { "name": "note", "type": { "base": "String", "nullable": true, "isList": false }, "directives": {} }
                ]
            }
        ]
    });
    let v1_path = dir.join("v1.ir.json");
    let v2_path = dir.join("v2.ir.json");
    std::fs::write(&v1_path, v1.to_string()).expect("write v1");
    std::fs::write(&v2_path, v2.to_string()).expect("write v2");
    std::fs::write(
        mig_dir.join("0001_init.sql"),
        "CREATE TABLE IF NOT EXISTS meta (key TEXT NOT NULL, PRIMARY KEY (key)) STRICT;\n",
    )
    .expect("write 0001");

    // Identical IR -> exit 0, no new file created
    let noop = Command::new(env!("CARGO_BIN_EXE_wesley-sqlite"))
        .args(["migrate", "--from"])
        .arg(&v1_path)
        .arg("--to")
        .arg(&v1_path)
        .arg("--migrations")
        .arg(&mig_dir)
        .output()
        .expect("run migrate noop");
    assert!(noop.status.success());
    assert!(!mig_dir.join("0002_migration.sql").exists());

    // Diff IR -> writes 0002_add_note.sql
    let created = Command::new(env!("CARGO_BIN_EXE_wesley-sqlite"))
        .args(["migrate", "--from"])
        .arg(&v1_path)
        .arg("--to")
        .arg(&v2_path)
        .arg("--migrations")
        .arg(&mig_dir)
        .args(["--name", "add-note"])
        .output()
        .expect("run migrate with drift");
    assert!(
        created.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&created.stderr)
    );
    let m2_path = mig_dir.join("0002_add_note.sql");
    assert!(m2_path.exists(), "expected 0002_add_note.sql to be created");
    let sql = std::fs::read_to_string(&m2_path).expect("read 0002");
    assert_eq!(sql, "ALTER TABLE meta ADD COLUMN note TEXT;\n");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_parity_exits_zero_on_match_and_nonzero_on_drift() {
    let dir = std::env::temp_dir().join("wesley_sqlite_cli_parity_test");
    let _ = std::fs::remove_dir_all(&dir);
    let mig_dir = dir.join("migrations");
    std::fs::create_dir_all(&mig_dir).expect("create migrations dir");

    let ir = json!({
        "version": "1.0.0",
        "types": [
            {
                "name": "Meta",
                "kind": "OBJECT",
                "directives": {
                    "wes_table": { "name": "meta", "strict": true },
                    "wes_pk": { "columns": ["key"] }
                },
                "fields": [
                    { "name": "key", "type": { "base": "String", "nullable": false, "isList": false }, "directives": {} },
                    { "name": "note", "type": { "base": "String", "nullable": true, "isList": false }, "directives": {} }
                ]
            }
        ]
    });
    let ir_path = dir.join("schema.ir.json");
    std::fs::write(&ir_path, ir.to_string()).expect("write ir");
    std::fs::write(
        mig_dir.join("0001_init.sql"),
        "CREATE TABLE IF NOT EXISTS meta (key TEXT NOT NULL, PRIMARY KEY (key)) STRICT;\n",
    )
    .expect("write 0001");

    // Before adding `note` migration -> parity fails
    let fail = Command::new(env!("CARGO_BIN_EXE_wesley-sqlite"))
        .args(["parity", "--ir"])
        .arg(&ir_path)
        .arg("--migrations")
        .arg(&mig_dir)
        .output()
        .expect("run parity fail");
    assert!(!fail.status.success(), "expected parity failure on drift");
    let stderr = String::from_utf8_lossy(&fail.stderr);
    assert!(
        stderr.contains("missing column #1"),
        "expected diagnostic in stderr, got:\n{stderr}"
    );

    // Add `0002_add_note.sql` -> parity passes
    std::fs::write(
        mig_dir.join("0002_add_note.sql"),
        "ALTER TABLE meta ADD COLUMN note TEXT;\n",
    )
    .expect("write 0002");

    let pass = Command::new(env!("CARGO_BIN_EXE_wesley-sqlite"))
        .args(["parity", "--ir"])
        .arg(&ir_path)
        .arg("--migrations")
        .arg(&mig_dir)
        .output()
        .expect("run parity pass");
    assert!(
        pass.status.success(),
        "expected parity pass, stderr:\n{}",
        String::from_utf8_lossy(&pass.stderr)
    );

    let _ = std::fs::remove_dir_all(&dir);
}
