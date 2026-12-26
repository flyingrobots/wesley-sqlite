//! Wesley target for SQLite: reads Wesley IR `1.0.0` and emits `STRICT` SQLite DDL.

#![deny(missing_docs)]

pub mod apply;
pub mod ddl;
pub mod ir;
pub mod migrate;
pub mod parity;
mod sql;
mod transaction;
pub mod ts;

/// Errors returned while reading Wesley IR or emitting SQLite DDL.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// A migration completed but its history row was suppressed or changed.
    #[error("migration `{0}` was not recorded")]
    MigrationNotRecorded(String),
    /// Existing rows need a value for a newly required column.
    #[error("cannot make `{table}.{column}` NOT NULL without a backfill. Provide a non-null @default or keep the column nullable")]
    MissingBackfill {
        /// Destination table.
        table: String,
        /// Newly required column.
        column: String,
    },
    /// The IR version is not `1.0.0`.
    #[error("unsupported Wesley IR version: expected 1.0.0, got {0}")]
    UnsupportedIrVersion(String),
    /// A SQLite directive is malformed.
    #[error("invalid SQLite directive: {0}")]
    InvalidDirective(String),
    /// A GraphQL type cannot be mapped to a SQLite `STRICT` type.
    #[error("unsupported GraphQL type for SQLite: {0}")]
    UnsupportedType(String),
    /// A table-level directive references a column that does not exist on the table.
    #[error("unknown column `{column}` in @{directive} on table `{table}`")]
    UnknownColumn {
        /// Table name.
        table: String,
        /// Column name.
        column: String,
        /// Directive name.
        directive: String,
    },
    /// Failed to parse Wesley IR JSON.
    #[error("invalid Wesley IR JSON: {0}")]
    Json(#[from] serde_json::Error),
    /// Failed to build or print TypeScript syntax tree.
    #[error("typescript syntax error: {0}")]
    TypeScript(#[from] wesley_typescript_syntax::Error),
    /// Filesystem I/O error while reading migrations or preparing database directory.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    /// SQLite error while opening or migrating database.
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    /// An already-applied migration file was modified on disk.
    #[error("migration `{name}` checksum mismatch: expected {expected}, got {actual}")]
    ChecksumMismatch {
        /// Migration filename.
        name: String,
        /// Recorded SHA-256 hex digest in `_wesley_migrations`.
        expected: String,
        /// Current SHA-256 hex digest on disk.
        actual: String,
    },
}

/// Convenience helper: parse Wesley IR `1.0.0` JSON and emit `STRICT` SQLite DDL.
pub fn emit_ddl(ir_json: &str) -> Result<String, Error> {
    let schema = ir::parse_ir_str(ir_json)?;
    Ok(ddl::emit(&schema))
}

/// Convenience helper: parse Wesley IR `1.0.0` JSON and emit TypeScript row interfaces (`db.types.ts`).
pub fn emit_typescript(ir_json: &str) -> Result<String, Error> {
    let schema = ir::parse_ir_str(ir_json)?;
    ts::emit_types(&schema)
}

/// Convenience helper: parse Wesley IR `1.0.0` JSON and emit `bun:sqlite` bindings (`db.bindings.ts`).
pub fn emit_bindings(ir_json: &str) -> Result<String, Error> {
    let schema = ir::parse_ir_str(ir_json)?;
    Ok(ts::emit_bindings(&schema))
}

/// Convenience helper: parse Wesley IR `1.0.0` JSON and emit `bun:sqlite` bindings (`db.bindings.ts`)
/// with embedded `MIGRATIONS` loaded from `migrations_dir`.
pub fn emit_bindings_with_migrations(
    ir_json: &str,
    migrations_dir: &std::path::Path,
) -> Result<String, Error> {
    let schema = ir::parse_ir_str(ir_json)?;
    let migrations = apply::load_migration_files(migrations_dir)?;
    Ok(ts::emit_bindings_with_migrations(&schema, &migrations))
}

/// Convenience helper: diff two Wesley IR `1.0.0` JSON snapshots and emit forward SQLite migration SQL.
pub fn emit_migration(from_ir_json: &str, to_ir_json: &str) -> Result<String, Error> {
    let from = ir::parse_ir_str(from_ir_json)?;
    let to = ir::parse_ir_str(to_ir_json)?;
    migrate::emit(&from, &to)
}

/// Convenience helper: verify that applying all migrations in `migrations_dir` produces the exact
/// same SQLite schema structure as executing fresh DDL from `ir_json`.
pub fn check_parity(
    ir_json: &str,
    migrations_dir: &std::path::Path,
) -> Result<parity::ParityReport, Error> {
    let schema = ir::parse_ir_str(ir_json)?;
    parity::check_parity(&schema, migrations_dir)
}
