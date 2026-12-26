use super::{support, TempDir};
use rusqlite::Connection;
use wesley_sqlite::apply::apply_migrations_to_connection;
use wesley_sqlite::ir::{Column, Schema, SqliteType, Table};

fn schema(names: &[&str], sqlite_type: SqliteType) -> Schema {
    Schema {
        tables: names
            .iter()
            .map(|name| Table {
                name: name.to_string(),
                columns: vec![Column {
                    name: "v".into(),
                    sqlite_type,
                    nullable: false,
                    default: None,
                }],
                primary_key: vec![],
                indexes: vec![],
                strict: true,
            })
            .collect(),
    }
}

fn rebuild() -> String {
    wesley_sqlite::migrate::emit(
        &schema(&["obsolete", "a", "b"], SqliteType::Text),
        &schema(&["a", "b"], SqliteType::Integer),
    )
    .unwrap()
}

#[test]
fn mixed_rebuild_has_one_file_envelope() {
    let sql = rebuild();
    assert!(sql.starts_with("PRAGMA foreign_keys=OFF;\nBEGIN;\nDROP TABLE"));
    assert!(sql.ends_with("COMMIT;\nPRAGMA foreign_keys=ON;\n"));
    assert_eq!(sql.matches("BEGIN;").count(), 1);
    assert_eq!(sql.matches("COMMIT;").count(), 1);
}

const SEED: &str = "CREATE TABLE obsolete(v TEXT NOT NULL) STRICT;
CREATE TABLE a(v TEXT NOT NULL) STRICT;
CREATE TABLE b(v TEXT NOT NULL) STRICT;
INSERT INTO a VALUES ('001');
INSERT INTO b VALUES ('2');";
const ABORT: &str = "CREATE TRIGGER deny_history BEFORE INSERT ON _wesley_migrations
BEGIN SELECT RAISE(ABORT, 'history blocked'); END;";

fn fixture(fault: &str) -> (TempDir, Connection) {
    let tmp = TempDir::new(&format!("atomic_{:?}", std::thread::current().id()));
    let mut conn = Connection::open(tmp.path().join("app.db")).unwrap();
    conn.execute_batch("PRAGMA foreign_keys=ON;").unwrap();
    apply_migrations_to_connection(&mut conn, tmp.path()).unwrap();
    conn.execute_batch(SEED).unwrap();
    conn.execute_batch(fault).unwrap();
    std::fs::write(tmp.path().join("01.sql"), rebuild()).unwrap();
    (tmp, conn)
}

fn assert_rolled_back(conn: &Connection) {
    assert!(conn.is_autocommit());
    let state: (String,i64,i64,i64) = conn.query_row(
        "SELECT CAST(v AS TEXT), (SELECT count(*) FROM sqlite_schema WHERE name='obsolete'),
        (SELECT count(*) FROM _wesley_migrations), (SELECT foreign_keys FROM pragma_foreign_keys) FROM a",
        [], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).unwrap();
    assert_eq!(state, ("001".into(), 1, 0, 1));
}

#[test]
fn rust_rolls_back_late_rebuild_failure() {
    let (tmp, mut conn) = fixture("UPDATE b SET v='bad';");
    let err = apply_migrations_to_connection(&mut conn, tmp.path()).unwrap_err();
    assert!(err.to_string().contains("cannot store TEXT"), "{err}");
    assert_rolled_back(&conn);
}

#[test]
fn rust_rolls_back_history_failure() {
    let (tmp, mut conn) = fixture(ABORT);
    let err = apply_migrations_to_connection(&mut conn, tmp.path()).unwrap_err();
    assert!(err.to_string().contains("history blocked"), "{err}");
    assert_rolled_back(&conn);
    conn.execute_batch("DROP TRIGGER deny_history;").unwrap();
    assert_eq!(
        apply_migrations_to_connection(&mut conn, tmp.path()).unwrap(),
        ["01.sql"]
    );
    assert!(apply_migrations_to_connection(&mut conn, tmp.path())
        .unwrap()
        .is_empty());
}

fn bun_failure(fault: &str, expected: &str) {
    let Some(bun) = support::find_bun() else {
        return;
    };
    let (tmp, conn) = fixture(fault);
    let dir = tmp.path();
    let bindings =
        wesley_sqlite::emit_bindings_with_migrations(r#"{"version":"1.0.0","types":[]}"#, dir)
            .unwrap();
    std::fs::write(dir.join("bindings.ts"), bindings).unwrap();
    let script = r#"import { Database } from "bun:sqlite";
import { applyMigrations } from "./bindings.ts";
const db = new Database("app.db");
db.exec("PRAGMA foreign_keys=ON;");
let message = "";
try { applyMigrations(db); } catch (error) { message = String(error); }
if (!message.includes(process.env.EXPECTED)) throw Error("Unexpected result " + message);
if (db.inTransaction || !db.query("PRAGMA foreign_keys").get().foreign_keys) throw Error("connection state leaked");
db.close();"#;
    let output = std::process::Command::new(&bun)
        .current_dir(dir)
        .env("EXPECTED", expected)
        .args(["-e", script])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_rolled_back(&conn);
    conn.execute_batch(
        "DROP TRIGGER IF EXISTS deny_history;
        DROP TRIGGER IF EXISTS ignore_history; UPDATE b SET v='2';",
    )
    .unwrap();
    super::run_bun(&bun, dir);
    let count: i64 = conn
        .query_row("SELECT count(*) FROM _wesley_migrations", [], |r| r.get(0))
        .unwrap();
    assert_eq!(count, 1);
    assert!(super::apply_migrations(&dir.join("app.db"), dir)
        .unwrap()
        .is_empty());
}

#[test]
fn bun_rolls_back_late_rebuild_failure() {
    bun_failure("UPDATE b SET v='bad';", "cannot store TEXT");
}

#[test]
fn bun_rolls_back_history_failure() {
    bun_failure(ABORT, "history blocked");
}

#[test]
fn legacy_rebuild_blocks_roll_back_together() {
    let (tmp, mut conn) = fixture(ABORT);
    let sql = "DROP TABLE obsolete;
PRAGMA foreign_keys=OFF;
BEGIN;
UPDATE a SET v='changed';
COMMIT;
PRAGMA foreign_keys=ON;
PRAGMA foreign_keys=OFF;
BEGIN;
UPDATE b SET v='changed';
COMMIT;
PRAGMA foreign_keys=ON;";
    std::fs::write(tmp.path().join("01.sql"), sql).unwrap();
    let err = apply_migrations_to_connection(&mut conn, tmp.path()).unwrap_err();
    assert!(err.to_string().contains("history blocked"), "{err}");
    assert_rolled_back(&conn);
}

#[test]
fn explicit_transaction_includes_history() {
    let (tmp, mut conn) = fixture(ABORT);
    std::fs::write(
        tmp.path().join("01.sql"),
        "BEGIN IMMEDIATE;\nDROP TABLE obsolete;\nCOMMIT;",
    )
    .unwrap();
    let err = apply_migrations_to_connection(&mut conn, tmp.path()).unwrap_err();
    assert!(err.to_string().contains("history blocked"), "{err}");
    assert_rolled_back(&conn);
}

const IGNORE_HISTORY: &str = "CREATE TRIGGER ignore_history BEFORE INSERT ON _wesley_migrations
BEGIN SELECT RAISE(IGNORE); END;";

#[test]
fn rust_requires_a_recorded_row() {
    let (tmp, mut conn) = fixture(IGNORE_HISTORY);
    let err = apply_migrations_to_connection(&mut conn, tmp.path()).unwrap_err();
    assert!(err.to_string().contains("not recorded"), "{err}");
    assert_rolled_back(&conn);
}

#[test]
fn bun_requires_a_recorded_row() {
    bun_failure(IGNORE_HISTORY, "not recorded");
}

#[test]
fn commented_transaction_preserves_trigger_and_literal() {
    let (tmp, mut conn) = fixture("");
    let sql = "-- import\nBEGIN IMMEDIATE;\nCREATE TRIGGER audit AFTER INSERT ON b BEGIN
    UPDATE a SET v=';COMMIT;'; END; INSERT INTO b VALUES ('3'); /* done */ COMMIT;";
    std::fs::write(tmp.path().join("01.sql"), sql).unwrap();
    apply_migrations_to_connection(&mut conn, tmp.path()).unwrap();
    let value: String = conn
        .query_row("SELECT v FROM a", [], |row| row.get(0))
        .unwrap();
    assert_eq!(value, ";COMMIT;");
}

#[test]
fn rebuild_modes_preserve_referencing_rows() {
    for mode in [
        "IMMEDIATE",
        "EXCLUSIVE TRANSACTION",
        "DEFERRED",
        "TRANSACTION",
    ] {
        let (tmp, mut conn) = fixture(
            "CREATE TABLE parent(id INTEGER PRIMARY KEY);
            CREATE TABLE child(pid INTEGER REFERENCES parent(id) ON DELETE CASCADE);
            INSERT INTO parent VALUES(1); INSERT INTO child VALUES(1);",
        );
        let sql = format!(
            "PRAGMA foreign_keys=OFF; BEGIN {mode};
            CREATE TABLE replacement(id INTEGER PRIMARY KEY);
            INSERT INTO replacement SELECT * FROM parent;
            DROP TABLE parent; ALTER TABLE replacement RENAME TO parent;
            COMMIT; PRAGMA foreign_keys=ON;"
        );
        std::fs::write(tmp.path().join("01.sql"), sql).unwrap();
        apply_migrations_to_connection(&mut conn, tmp.path()).unwrap();
        let count: i64 = conn
            .query_row("SELECT count(*) FROM child", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 1, "{mode}");
        assert!(conn
            .query_row("PRAGMA foreign_keys", [], |r| r.get::<_, bool>(0))
            .unwrap());
    }
}

#[test]
fn transaction_end_preserves_trigger_end() {
    for end in ["END", "END TRANSACTION"] {
        let (tmp, mut conn) = fixture("");
        let sql = format!(
            "BEGIN; CREATE TEMP TRIGGER audit AFTER INSERT ON b BEGIN
            UPDATE a SET v='first'; UPDATE a SET v='second'; END;
            INSERT INTO b VALUES ('3'); {end};"
        );
        std::fs::write(tmp.path().join("01.sql"), sql).unwrap();
        apply_migrations_to_connection(&mut conn, tmp.path()).unwrap();
        let value: String = conn
            .query_row("SELECT v FROM a", [], |row| row.get(0))
            .unwrap();
        assert_eq!(value, "second");
    }
}

#[test]
#[ignore = "pending SQL token handling"]
fn pragma_spellings_preserve_referencing_rows() {
    for pragma in [
        "foreign_keys(OFF)",
        "main.foreign_keys = 'off'",
        "foreign_keys /* fk */ = 0",
    ] {
        let (tmp, mut conn) = fixture(
            "CREATE TABLE parent(id INTEGER PRIMARY KEY);
             CREATE TABLE child(pid INTEGER REFERENCES parent(id) ON DELETE CASCADE);
             INSERT INTO parent VALUES(1); INSERT INTO child VALUES(1);",
        );
        let sql = format!(
            "PRAGMA {pragma}; BEGIN; DROP TABLE parent;
            CREATE TABLE parent(id INTEGER PRIMARY KEY); INSERT INTO parent VALUES(1);
            COMMIT; PRAGMA foreign_keys(ON);"
        );
        std::fs::write(tmp.path().join("01.sql"), sql).unwrap();
        apply_migrations_to_connection(&mut conn, tmp.path()).unwrap();
        let count: i64 = conn
            .query_row("SELECT count(*) FROM child", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 1, "{pragma}");
    }
}

#[test]
#[ignore = "pending SQL token handling"]
fn comments_between_control_tokens_preserve_atomicity() {
    for sql in [
        "BEGIN; DROP TABLE obsolete; COMMIT /* end */;",
        "BEGIN/* lock */IMMEDIATE; DROP TABLE obsolete; END -- done\n TRANSACTION;",
    ] {
        let (tmp, mut conn) = fixture(ABORT);
        std::fs::write(tmp.path().join("01.sql"), sql).unwrap();
        let err = apply_migrations_to_connection(&mut conn, tmp.path()).unwrap_err();
        assert!(err.to_string().contains("history blocked"), "{err}");
        assert_rolled_back(&conn);
    }
}
