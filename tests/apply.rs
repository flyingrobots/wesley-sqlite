mod support;

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::Connection;
use wesley_sqlite::apply::apply_migrations;
use wesley_sqlite::Error;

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

#[test]
fn apply_runs_migrations_in_lexical_order_and_is_idempotent() {
    let tmp = TempDir::new("wesley_apply_order");
    let db_path = tmp.path().join("app.db");
    let migrations_dir = tmp.path().join("migrations");
    std::fs::create_dir_all(&migrations_dir).expect("create migrations dir");

    std::fs::write(
        migrations_dir.join("0002_add_col.sql"),
        "ALTER TABLE users ADD COLUMN bio TEXT;\n",
    )
    .expect("write 0002");
    std::fs::write(
        migrations_dir.join("0001_init.sql"),
        "CREATE TABLE users (id TEXT NOT NULL PRIMARY KEY, name TEXT NOT NULL) STRICT;\n",
    )
    .expect("write 0001");

    let applied = apply_migrations(&db_path, &migrations_dir).expect("first apply");
    assert_eq!(applied, vec!["0001_init.sql", "0002_add_col.sql"]);

    // Verify table and recorded migrations in _wesley_migrations.
    let conn = Connection::open(&db_path).expect("open db");
    conn.execute(
        "INSERT INTO users (id, name, bio) VALUES ('u1', 'Ada', 'engineer')",
        [],
    )
    .expect("insert into migrated table");

    let mut stmt = conn
        .prepare("SELECT name, length(sha256), applied_at FROM _wesley_migrations ORDER BY name")
        .expect("prepare");
    let rows: Vec<(String, i64, i64)> = stmt
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .expect("query")
        .map(|r| r.expect("row"))
        .collect();

    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].0, "0001_init.sql");
    assert_eq!(rows[0].1, 64);
    assert!(rows[0].2 > 0);
    assert_eq!(rows[1].0, "0002_add_col.sql");
    assert_eq!(rows[1].1, 64);
    assert!(rows[1].2 > 0);

    // Re-running is a no-op.
    let rerun = apply_migrations(&db_path, &migrations_dir).expect("second apply");
    assert!(rerun.is_empty(), "expected no-op on rerun, got {rerun:?}");
}

#[test]
fn apply_refuses_modified_migration_without_partial_apply() {
    let tmp = TempDir::new("wesley_apply_checksum");
    let db_path = tmp.path().join("app.db");
    let migrations_dir = tmp.path().join("migrations");
    std::fs::create_dir_all(&migrations_dir).expect("create migrations dir");

    let m1 = migrations_dir.join("0001_init.sql");
    std::fs::write(
        &m1,
        "CREATE TABLE users (id TEXT NOT NULL PRIMARY KEY) STRICT;\n",
    )
    .expect("write 0001");

    let applied = apply_migrations(&db_path, &migrations_dir).expect("initial apply");
    assert_eq!(applied, vec!["0001_init.sql"]);

    // Tamper with 0001 and add 0002.
    std::fs::write(
        &m1,
        "CREATE TABLE users (id TEXT NOT NULL PRIMARY KEY, hacked TEXT) STRICT;\n",
    )
    .expect("tamper 0001");
    std::fs::write(
        migrations_dir.join("0002_posts.sql"),
        "CREATE TABLE posts (id TEXT NOT NULL PRIMARY KEY) STRICT;\n",
    )
    .expect("write 0002");

    let err = apply_migrations(&db_path, &migrations_dir).expect_err("must fail on checksum");
    match err {
        Error::ChecksumMismatch { name, .. } => assert_eq!(name, "0001_init.sql"),
        other => panic!("expected ChecksumMismatch, got {other:?}"),
    }

    // 0002 must not have been applied.
    let conn = Connection::open(&db_path).expect("open db");
    let count: i64 = conn
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'posts'",
            [],
            |row| row.get(0),
        )
        .expect("query sqlite_master");
    assert_eq!(count, 0, "0002_posts.sql must not be partially applied");
}

fn run_bun(bun: &std::path::Path, dir: &std::path::Path) {
    let bindings =
        wesley_sqlite::emit_bindings_with_migrations(r#"{"version":"1.0.0","types":[]}"#, dir)
            .unwrap();
    std::fs::write(dir.join("bindings.ts"), bindings).unwrap();
    let output = std::process::Command::new(bun)
        .current_dir(dir)
        .args([
            "-e",
            r#"import { Database } from "bun:sqlite";
import { applyMigrations } from "./bindings.ts";
applyMigrations(new Database("app.db", {create: true, strict: true}));"#,
        ])
        .output()
        .expect("run Bun");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn assert_epoch_seconds(dir: &std::path::Path) {
    let conn = Connection::open(dir.join("app.db")).unwrap();
    let count: i64 = conn
        .query_row(
            "SELECT count(*) FROM _wesley_migrations WHERE typeof(applied_at) = 'integer'
         AND datetime(applied_at, 'unixepoch') IS NOT NULL AND applied_at > 0",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(count, 2);
}

#[test]
fn bun_extends_rust_migration_history() {
    let Some(bun) = support::find_bun() else {
        return;
    };
    let tmp = TempDir::new("rust_first");
    let dir = tmp.path();
    std::fs::write(dir.join("01.sql"), "CREATE TABLE t(id INTEGER);").unwrap();
    apply_migrations(&dir.join("app.db"), dir).unwrap();
    std::fs::write(dir.join("02.sql"), "INSERT INTO t VALUES (1);").unwrap();
    run_bun(&bun, dir);
    assert_epoch_seconds(dir);
}

#[test]
fn rust_extends_bun_migration_history() {
    let Some(bun) = support::find_bun() else {
        return;
    };
    let tmp = TempDir::new("bun_first");
    let dir = tmp.path();
    std::fs::write(dir.join("01.sql"), "CREATE TABLE t(id INTEGER);").unwrap();
    run_bun(&bun, dir);
    std::fs::write(dir.join("02.sql"), "INSERT INTO t VALUES (1);").unwrap();
    apply_migrations(&dir.join("app.db"), dir).unwrap();
    assert_epoch_seconds(dir);
}

#[path = "apply/atomic.rs"]
mod atomic;
