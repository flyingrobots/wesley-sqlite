//! Transactional SQLite migration runner with SHA-256 verification.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection};
use sha2::{Digest, Sha256};

use crate::Error;

pub(crate) const CREATE_MIGRATIONS_TABLE_SQL: &str = "\
CREATE TABLE IF NOT EXISTS _wesley_migrations (
  name TEXT PRIMARY KEY,
  sha256 TEXT NOT NULL,
  applied_at INTEGER NOT NULL
) STRICT;";

/// A `.sql` migration file loaded from disk with its SHA-256 digest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MigrationFile {
    /// Migration filename (e.g. `0001_init.sql`).
    pub name: String,
    /// Raw SQL contents of the migration file.
    pub sql: String,
    /// Lowercase hex-encoded SHA-256 digest of the file bytes.
    pub sha256: String,
}

/// Apply pending `.sql` migrations from `migrations_dir` to the SQLite database at `db_path`.
///
/// Migrations are sorted lexically by filename, verified against SHA-256 checksums recorded in
/// `_wesley_migrations`, and executed transactionally. Returns the filenames of newly applied
/// migrations in execution order.
pub fn apply_migrations(db_path: &Path, migrations_dir: &Path) -> Result<Vec<String>, Error> {
    if let Some(parent) = db_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }

    let mut conn = Connection::open(db_path)?;
    apply_migrations_to_connection(&mut conn, migrations_dir)
}

/// Apply pending `.sql` migrations from `migrations_dir` to an already-open SQLite [`Connection`].
///
/// Migrations are sorted lexically by filename, verified against SHA-256 checksums recorded in
/// `_wesley_migrations`, and executed transactionally. Returns the filenames of newly applied
/// migrations in execution order.
pub fn apply_migrations_to_connection(
    conn: &mut Connection,
    migrations_dir: &Path,
) -> Result<Vec<String>, Error> {
    let files = load_migration_files(migrations_dir)?;
    conn.execute_batch(CREATE_MIGRATIONS_TABLE_SQL)?;

    let applied = load_applied_checksums(conn)?;

    // Verify all already-applied migrations before executing any pending migration.
    for file in &files {
        if let Some(expected) = applied.get(&file.name) {
            if expected != &file.sha256 {
                return Err(Error::ChecksumMismatch {
                    name: file.name.clone(),
                    expected: expected.clone(),
                    actual: file.sha256.clone(),
                });
            }
        }
    }

    let mut newly_applied = Vec::new();
    for file in files {
        if applied.contains_key(&file.name) {
            continue;
        }
        let applied_at = unix_epoch_secs();
        execute_migration(conn, &file, applied_at)?;
        newly_applied.push(file.name);
    }

    Ok(newly_applied)
}

/// Load all `.sql` migration files from `migrations_dir` sorted lexically by filename,
/// computing each file's lowercase hex SHA-256 digest.
pub fn load_migration_files(migrations_dir: &Path) -> Result<Vec<MigrationFile>, Error> {
    let mut paths: Vec<(String, PathBuf)> = Vec::new();
    for entry in std::fs::read_dir(migrations_dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_file() && path.extension().and_then(|e| e.to_str()) == Some("sql") {
            let name = entry.file_name().to_string_lossy().into_owned();
            paths.push((name, path));
        }
    }
    paths.sort_by(|a, b| a.0.cmp(&b.0));

    let mut files = Vec::with_capacity(paths.len());
    for (name, path) in paths {
        let bytes = std::fs::read(&path)?;
        let sha256 = sha256_hex(&bytes);
        let sql = String::from_utf8(bytes)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        files.push(MigrationFile { name, sql, sha256 });
    }
    Ok(files)
}

fn load_applied_checksums(conn: &Connection) -> Result<HashMap<String, String>, Error> {
    let mut stmt = conn.prepare("SELECT name, sha256 FROM _wesley_migrations")?;
    let rows = stmt.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    let mut map = HashMap::new();
    for row in rows {
        let (name, sha256) = row?;
        map.insert(name, sha256);
    }
    Ok(map)
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(64);
    for byte in digest {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

fn unix_epoch_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn execute_migration(
    conn: &mut Connection,
    file: &MigrationFile,
    applied_at: i64,
) -> Result<(), Error> {
    let plan = crate::transaction::Plan::new(&file.sql);
    let restore =
        plan.rebuild && conn.query_row("PRAGMA foreign_keys", [], |row| row.get::<_, bool>(0))?;
    if restore {
        conn.pragma_update(None, "foreign_keys", false)?;
    }
    let result = apply_and_record(conn, file, applied_at, plan);
    if restore {
        conn.pragma_update(None, "foreign_keys", true)?;
    }
    result
}

fn apply_and_record(
    conn: &mut Connection,
    file: &MigrationFile,
    applied_at: i64,
    plan: crate::transaction::Plan,
) -> Result<(), Error> {
    let tx = conn.transaction_with_behavior(plan.behavior)?;
    tx.execute_batch(&plan.sql)?;
    tx.execute(
        "INSERT INTO _wesley_migrations (name, sha256, applied_at) VALUES (?1, ?2, ?3)",
        params![file.name, file.sha256, applied_at],
    )?;
    let recorded: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM _wesley_migrations WHERE name = ?1 AND sha256 = ?2)",
        params![file.name, file.sha256],
        |row| row.get(0),
    )?;
    if !recorded {
        return Err(Error::MigrationNotRecorded(file.name.clone()));
    }
    tx.commit()?;
    Ok(())
}
