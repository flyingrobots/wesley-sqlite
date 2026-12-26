//! Deterministic IR-to-IR SQLite migration emitter.
//!
//! Emits `ALTER TABLE ... ADD COLUMN` and `CREATE`/`DROP INDEX` for additive
//! changes, and transactional 12-step table rebuilds for structural changes
//! (primary key, column type/nullability/default, or column removal).

mod defaults;

use std::collections::{HashMap, HashSet};
use std::fmt::Write;
use std::path::{Path, PathBuf};

use crate::ddl::{emit_column_def, emit_index, emit_table, emit_table_with_name, ident};
use crate::ir::{Column, Index, Schema, SqliteType, Table};
use crate::Error;

/// Emit forward SQLite migration SQL transforming `from` into `to`.
///
/// Returns an empty string when `from` and `to` represent the same schema.
///
/// # Errors
/// Returns [`Error::MissingBackfill`] if an existing table gains a required
/// column or tightens nullability without a default for existing rows.
/// SQLite supplies values for a newly added single-column INTEGER PRIMARY KEY.
pub fn emit(from: &Schema, to: &Schema) -> Result<String, Error> {
    let mut out = String::new();
    let mut rebuild = false;

    let from_tables: HashMap<&str, &Table> =
        from.tables.iter().map(|t| (t.name.as_str(), t)).collect();
    let to_tables: HashMap<&str, &Table> = to.tables.iter().map(|t| (t.name.as_str(), t)).collect();

    // 1. Dropped tables (in `from` order).
    for table in &from.tables {
        if !to_tables.contains_key(table.name.as_str()) {
            let _ = writeln!(out, "DROP TABLE IF EXISTS {};", ident(&table.name));
        }
    }

    // 2. Added or modified tables (in `to` order).
    for to_table in &to.tables {
        match from_tables.get(to_table.name.as_str()) {
            None => {
                emit_table(&mut out, to_table);
                for index in &to_table.indexes {
                    emit_index(&mut out, &to_table.name, index);
                }
            }
            Some(from_table) => {
                if from_table == &to_table {
                    continue;
                }
                let backfills = required_backfills(from_table, to_table)?;
                if needs_rebuild(from_table, to_table) {
                    rebuild = true;
                    emit_12_step_rebuild(&mut out, from_table, to_table, &backfills);
                } else {
                    emit_additive_diff(&mut out, from_table, to_table);
                }
            }
        }
    }

    if rebuild {
        out.insert_str(0, "PRAGMA foreign_keys=OFF;\nBEGIN;\n");
        out.push_str("COMMIT;\nPRAGMA foreign_keys=ON;\n");
    }
    Ok(out)
}

fn integer_key(table: &Table, col: &Column) -> bool {
    col.sqlite_type == SqliteType::Integer && table.primary_key == std::slice::from_ref(&col.name)
}

fn required_backfills<'a>(from: &Table, to: &'a Table) -> Result<HashMap<&'a str, String>, Error> {
    let previous: HashMap<_, _> = from.columns.iter().map(|c| (c.name.as_str(), c)).collect();
    let mut backfills = HashMap::new();
    for col in &to.columns {
        let old = previous.get(col.name.as_str());
        if col.nullable
            || old.is_some_and(|c| !c.nullable)
            || (old.is_none() && integer_key(to, col))
        {
            continue;
        }
        let default = col
            .default
            .as_deref()
            .and_then(defaults::backfill)
            .ok_or_else(|| Error::MissingBackfill {
                table: to.name.clone(),
                column: col.name.clone(),
            })?;
        if old.is_some() {
            backfills.insert(col.name.as_str(), default);
        }
    }
    Ok(backfills)
}

fn emit_additive_diff(out: &mut String, from: &Table, to: &Table) {
    // Additive columns (appended at the end).
    let tbl = ident(&to.name);
    for col in &to.columns[from.columns.len()..] {
        let _ = write!(out, "ALTER TABLE {tbl} ADD COLUMN ");
        emit_column_def(out, col);
        out.push_str(";\n");
    }

    // Index diff.
    let from_idx: HashMap<&str, &Index> =
        from.indexes.iter().map(|i| (i.name.as_str(), i)).collect();
    let to_idx: HashMap<&str, &Index> = to.indexes.iter().map(|i| (i.name.as_str(), i)).collect();

    for index in &from.indexes {
        let keep = to_idx.get(index.name.as_str()).is_some_and(|t| *t == index);
        if !keep {
            let _ = writeln!(out, "DROP INDEX IF EXISTS {};", ident(&index.name));
        }
    }

    for index in &to.indexes {
        let unchanged = from_idx
            .get(index.name.as_str())
            .is_some_and(|f| *f == index);
        if !unchanged {
            emit_index(out, &to.name, index);
        }
    }
}

fn needs_rebuild(from: &Table, to: &Table) -> bool {
    if from.strict != to.strict || from.primary_key != to.primary_key {
        return true;
    }
    if to.columns.len() < from.columns.len() {
        return true;
    }
    // Existing columns must match in order and definition for ADD COLUMN to suffice.
    !to.columns.starts_with(&from.columns)
        || to
            .columns
            .iter()
            .skip(from.columns.len())
            .any(|c| c.default.as_deref().is_some_and(defaults::requires_rebuild))
}

fn emit_12_step_rebuild(
    out: &mut String,
    from: &Table,
    to: &Table,
    backfills: &HashMap<&str, String>,
) {
    let temp_name = format!("_{}_new", to.name);
    let temp_ident = ident(&temp_name);
    let table_ident = ident(&to.name);

    let from_col_names: HashSet<&str> = from.columns.iter().map(|c| c.name.as_str()).collect();
    // Hide source names from expressions such as CASE WHEN FALSE ... so that
    // SQLite resolves boolean keywords as it would in the destination DEFAULT.
    let mut projection = Vec::new();
    let (common_cols, expressions): (Vec<_>, Vec<_>) = to
        .columns
        .iter()
        .filter_map(|c| {
            let name = ident(&c.name);
            if !from_col_names.contains(c.name.as_str()) {
                // NULL requests a fresh rowid, even if no source columns survive.
                return integer_key(to, c).then(|| (name, "NULL".to_owned()));
            }
            let source = if backfills.is_empty() {
                name.clone()
            } else {
                let alias = format!("_wesley_col_{}", projection.len());
                projection.push(format!("{name} AS {alias}"));
                alias
            };
            let expr = match backfills.get(c.name.as_str()) {
                Some(default) => format!("COALESCE({source}, {default})"),
                None => source,
            };
            Some((name, expr))
        })
        .unzip();

    emit_table_with_name(out, &temp_name, to, false);

    if !common_cols.is_empty() {
        let col_list = common_cols.join(", ");
        let select_list = expressions.join(", ");
        let source = if projection.is_empty() {
            table_ident.clone()
        } else {
            format!("(SELECT {} FROM {table_ident})", projection.join(", "))
        };
        let _ = writeln!(
            out,
            "INSERT INTO {temp_ident} ({col_list}) SELECT {select_list} FROM {source};"
        );
    }

    let _ = writeln!(out, "DROP TABLE {table_ident};");
    let _ = writeln!(out, "ALTER TABLE {temp_ident} RENAME TO {table_ident};");

    for index in &to.indexes {
        emit_index(out, &to.name, index);
    }
}

/// Write `sql` as the next numbered `NNNN_<slug>.sql` migration in `migrations_dir`.
///
/// Returns `Ok(None)` without modifying disk when `sql` is empty.
/// Creates `migrations_dir` if it does not yet exist.
pub fn write_numbered_migration(
    migrations_dir: &Path,
    sql: &str,
    slug: Option<&str>,
) -> Result<Option<PathBuf>, Error> {
    if sql.trim().is_empty() {
        return Ok(None);
    }

    std::fs::create_dir_all(migrations_dir)?;

    let mut max_num: u32 = 0;
    for entry in std::fs::read_dir(migrations_dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_file() && path.extension().and_then(|e| e.to_str()) == Some("sql") {
            let fname = entry.file_name();
            let name = fname.to_string_lossy();
            let digits: String = name.chars().take_while(|c| c.is_ascii_digit()).collect();
            if let Ok(num) = digits.parse::<u32>() {
                max_num = max_num.max(num);
            }
        }
    }

    let next_num = max_num + 1;
    let clean_slug = sanitize_slug(slug.unwrap_or("migration"));
    let filename = format!("{next_num:04}_{clean_slug}.sql");
    let target = migrations_dir.join(filename);
    std::fs::write(&target, sql)?;
    Ok(Some(target))
}

fn sanitize_slug(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_underscore = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_underscore = false;
        } else if !prev_underscore && !out.is_empty() {
            out.push('_');
            prev_underscore = true;
        }
    }
    while out.ends_with('_') {
        out.pop();
    }
    if out.is_empty() {
        "migration".to_string()
    } else {
        out
    }
}
