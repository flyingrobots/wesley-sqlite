//! Schema parity verification between a migration directory and fresh DDL from Wesley IR.

use std::collections::BTreeMap;
use std::path::Path;

use rusqlite::Connection;

use crate::apply::apply_migrations_to_connection;
use crate::ddl::{emit as emit_ddl_from_schema, ident};
use crate::ir::Schema;
use crate::Error;

/// Result of comparing a migrated database against a fresh DDL database.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParityReport {
    /// Human-readable structural differences; empty when both schemas are identical.
    pub diffs: Vec<String>,
}

impl ParityReport {
    /// Returns `true` when the migrated schema and fresh DDL schema are structurally identical.
    pub fn is_match(&self) -> bool {
        self.diffs.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ColumnInfo {
    name: String,
    col_type: String,
    notnull: bool,
    dflt_value: Option<String>,
    pk: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct IndexColumnInfo {
    name: Option<String>,
    desc: bool,
    coll: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct IndexInfo {
    unique: bool,
    partial: bool,
    columns: Vec<IndexColumnInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TableSnapshot {
    strict: bool,
    without_rowid: bool,
    columns: Vec<ColumnInfo>,
    indexes: BTreeMap<String, IndexInfo>,
}

type DbSnapshot = BTreeMap<String, TableSnapshot>;

/// Verify that applying all `*.sql` migrations in `migrations_dir` to an empty SQLite database
/// produces the exact same schema structure as executing fresh DDL emitted from `schema`.
///
/// Ignores SQLite internal tables (`sqlite_*`) and `_wesley_migrations`.
pub fn check_parity(schema: &Schema, migrations_dir: &Path) -> Result<ParityReport, Error> {
    let mut migrated_conn = Connection::open_in_memory()?;
    apply_migrations_to_connection(&mut migrated_conn, migrations_dir)?;

    let fresh_conn = Connection::open_in_memory()?;
    let ddl = emit_ddl_from_schema(schema);
    fresh_conn.execute_batch(&ddl)?;

    let migrated = introspect_db(&migrated_conn)?;
    let fresh = introspect_db(&fresh_conn)?;

    let diffs = diff_snapshots(&migrated, &fresh);
    Ok(ParityReport { diffs })
}

fn introspect_db(conn: &Connection) -> Result<DbSnapshot, Error> {
    // Collect STRICT and WITHOUT ROWID flags from PRAGMA table_list.
    let mut table_flags: BTreeMap<String, (bool, bool)> = BTreeMap::new();
    {
        let mut stmt = conn.prepare("PRAGMA table_list")?;
        let rows = stmt.query_map([], |row| {
            let name: String = row.get(1)?;
            let tbl_type: String = row.get(2)?;
            let wr: i64 = row.get(4)?;
            let strict: i64 = row.get(5)?;
            Ok((name, tbl_type, wr != 0, strict != 0))
        })?;
        for row in rows {
            let (name, tbl_type, wr, strict) = row?;
            if tbl_type == "table"
                && !name.starts_with("sqlite_")
                && name != "_wesley_migrations"
            {
                table_flags.insert(name, (strict, wr));
            }
        }
    }

    // Confirm table list via sqlite_master as well.
    let mut table_names: Vec<String> = Vec::new();
    {
        let mut stmt = conn.prepare(
            "SELECT name FROM sqlite_master \
             WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name != '_wesley_migrations' \
             ORDER BY name",
        )?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        for row in rows {
            table_names.push(row?);
        }
    }

    let mut snapshot = BTreeMap::new();
    for table_name in table_names {
        let (strict, without_rowid) = table_flags
            .get(&table_name)
            .copied()
            .unwrap_or((false, false));
        let columns = introspect_columns(conn, &table_name)?;
        let indexes = introspect_indexes(conn, &table_name)?;
        snapshot.insert(
            table_name,
            TableSnapshot {
                strict,
                without_rowid,
                columns,
                indexes,
            },
        );
    }

    Ok(snapshot)
}

fn introspect_columns(conn: &Connection, table_name: &str) -> Result<Vec<ColumnInfo>, Error> {
    let sql = format!("PRAGMA table_info({})", ident(table_name));
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], |row| {
        let name: String = row.get(1)?;
        let col_type: String = row.get(2)?;
        let notnull: i64 = row.get(3)?;
        let dflt_value: Option<String> = row.get(4)?;
        let pk: i64 = row.get(5)?;
        Ok(ColumnInfo {
            name,
            col_type: col_type.trim().to_ascii_uppercase(),
            notnull: notnull != 0,
            dflt_value: dflt_value.map(|v| v.trim().to_string()),
            pk,
        })
    })?;

    let mut cols = Vec::new();
    for row in rows {
        cols.push(row?);
    }
    Ok(cols)
}

fn introspect_indexes(
    conn: &Connection,
    table_name: &str,
) -> Result<BTreeMap<String, IndexInfo>, Error> {
    let sql = format!("PRAGMA index_list({})", ident(table_name));
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], |row| {
        let name: String = row.get(1)?;
        let unique: i64 = row.get(2)?;
        let origin: String = row.get(3)?;
        let partial: i64 = row.get(4)?;
        Ok((name, unique != 0, origin, partial != 0))
    })?;

    let mut raw_indexes = Vec::new();
    for row in rows {
        let (name, unique, origin, partial) = row?;
        // Primary key autoindexes are already verified via PRAGMA table_info.pk.
        if origin == "pk" {
            continue;
        }
        raw_indexes.push((name, unique, partial));
    }

    let mut indexes = BTreeMap::new();
    for (idx_name, unique, partial) in raw_indexes {
        let xinfo_sql = format!("PRAGMA index_xinfo({})", ident(&idx_name));
        let mut xstmt = conn.prepare(&xinfo_sql)?;
        let xrows = xstmt.query_map([], |row| {
            let name: Option<String> = row.get(2)?;
            let desc: i64 = row.get(3)?;
            let coll: String = row.get(4)?;
            let key: i64 = row.get(5)?;
            Ok((name, desc != 0, coll, key != 0))
        })?;

        let mut columns = Vec::new();
        for xrow in xrows {
            let (name, desc, coll, key) = xrow?;
            if key {
                columns.push(IndexColumnInfo { name, desc, coll });
            }
        }

        indexes.insert(
            idx_name,
            IndexInfo {
                unique,
                partial,
                columns,
            },
        );
    }

    Ok(indexes)
}

fn diff_snapshots(migrated: &DbSnapshot, fresh: &DbSnapshot) -> Vec<String> {
    let mut diffs = Vec::new();

    for name in migrated.keys() {
        if !fresh.contains_key(name) {
            diffs.push(format!(
                "table `{name}`: present in migrated DB, missing in fresh DDL"
            ));
        }
    }

    for (name, fresh_tbl) in fresh {
        let Some(mig_tbl) = migrated.get(name) else {
            diffs.push(format!(
                "table `{name}`: missing in migrated DB, present in fresh DDL"
            ));
            continue;
        };

        if mig_tbl.strict != fresh_tbl.strict {
            diffs.push(format!(
                "table `{name}`: STRICT mismatch (migrated={}, fresh={})",
                mig_tbl.strict, fresh_tbl.strict
            ));
        }

        if mig_tbl.without_rowid != fresh_tbl.without_rowid {
            diffs.push(format!(
                "table `{name}`: WITHOUT ROWID mismatch (migrated={}, fresh={})",
                mig_tbl.without_rowid, fresh_tbl.without_rowid
            ));
        }

        if mig_tbl.columns != fresh_tbl.columns {
            diff_columns(name, &mig_tbl.columns, &fresh_tbl.columns, &mut diffs);
        }

        diff_indexes(name, &mig_tbl.indexes, &fresh_tbl.indexes, &mut diffs);
    }

    diffs
}

fn diff_columns(
    table_name: &str,
    migrated: &[ColumnInfo],
    fresh: &[ColumnInfo],
    diffs: &mut Vec<String>,
) {
    let max_len = migrated.len().max(fresh.len());
    for i in 0..max_len {
        match (migrated.get(i), fresh.get(i)) {
            (Some(m), Some(f)) if m != f => {
                diffs.push(format!(
                    "table `{table_name}`: column #{i} mismatch: migrated={} vs fresh={}",
                    fmt_col(m),
                    fmt_col(f)
                ));
            }
            (Some(m), None) => {
                diffs.push(format!(
                    "table `{table_name}`: extra column #{i} in migrated DB: {}",
                    fmt_col(m)
                ));
            }
            (None, Some(f)) => {
                diffs.push(format!(
                    "table `{table_name}`: missing column #{i} in migrated DB (expected {})",
                    fmt_col(f)
                ));
            }
            _ => {}
        }
    }
}

fn fmt_col(c: &ColumnInfo) -> String {
    format!(
        "{} {} notnull={} default={:?} pk={}",
        c.name, c.col_type, c.notnull, c.dflt_value, c.pk
    )
}

fn diff_indexes(
    table_name: &str,
    migrated: &BTreeMap<String, IndexInfo>,
    fresh: &BTreeMap<String, IndexInfo>,
    diffs: &mut Vec<String>,
) {
    for idx_name in migrated.keys() {
        if !fresh.contains_key(idx_name) {
            diffs.push(format!(
                "table `{table_name}`: extra index `{idx_name}` in migrated DB"
            ));
        }
    }
    for (idx_name, fresh_idx) in fresh {
        let Some(mig_idx) = migrated.get(idx_name) else {
            diffs.push(format!(
                "table `{table_name}`: missing index `{idx_name}` in migrated DB"
            ));
            continue;
        };
        if mig_idx != fresh_idx {
            diffs.push(format!(
                "table `{table_name}`: index `{idx_name}` mismatch: migrated={mig_idx:?} vs fresh={fresh_idx:?}"
            ));
        }
    }
}
