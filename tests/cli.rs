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
        "CREATE TABLE IF NOT EXISTS meta (\n  key TEXT NOT NULL,\n  value TEXT NOT NULL,\n  PRIMARY KEY (key)\n) STRICT;\n"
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
