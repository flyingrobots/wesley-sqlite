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
