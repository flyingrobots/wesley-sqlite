//! Wesley target for SQLite: reads Wesley IR `1.0.0` and emits `STRICT` SQLite DDL.

#![deny(missing_docs)]

pub mod ddl;
pub mod ir;
pub mod migrate;
pub mod ts;

/// Errors returned while reading Wesley IR or emitting SQLite DDL.
#[derive(Debug, thiserror::Error)]
pub enum Error {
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

/// Convenience helper: diff two Wesley IR `1.0.0` JSON snapshots and emit forward SQLite migration SQL.
pub fn emit_migration(from_ir_json: &str, to_ir_json: &str) -> Result<String, Error> {
    let from = ir::parse_ir_str(from_ir_json)?;
    let to = ir::parse_ir_str(to_ir_json)?;
    Ok(migrate::emit(&from, &to))
}
