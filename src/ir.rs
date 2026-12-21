//! Wesley IR `1.0.0` reader and SQLite schema model.

use std::collections::{HashMap, HashSet};

use indexmap::IndexMap;
use serde_json::Value as Json;
use wesley_core::{Field as IrField, TypeDefinition, TypeKind, WesleyIR};

use crate::Error;

/// Supported Wesley IR version.
pub const IR_VERSION: &str = "1.0.0";

const TABLE_DIRECTIVES: &[&str] = &["wes_table", "wesley_table", "table"];
const PK_DIRECTIVES: &[&str] = &["wes_pk", "wesley_pk", "pk", "primaryKey"];
const INDEX_DIRECTIVES: &[&str] = &["wes_index", "wesley_index", "index"];
const DEFAULT_DIRECTIVES: &[&str] = &["wes_default", "wesley_default", "default"];

/// SQLite `STRICT` column types.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SqliteType {
    /// `TEXT`
    Text,
    /// `INTEGER`
    Integer,
    /// `REAL`
    Real,
    /// `BLOB`
    Blob,
    /// `ANY`
    Any,
}

impl SqliteType {
    /// Returns the SQLite `STRICT` type keyword.
    pub const fn as_sql(self) -> &'static str {
        match self {
            Self::Text => "TEXT",
            Self::Integer => "INTEGER",
            Self::Real => "REAL",
            Self::Blob => "BLOB",
            Self::Any => "ANY",
        }
    }
}

/// A parsed SQLite schema.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Schema {
    /// Tables in declaration order.
    pub tables: Vec<Table>,
}

/// A SQLite table definition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Table {
    /// SQLite table name.
    pub name: String,
    /// Whether `STRICT` is enabled (defaults to `true`).
    pub strict: bool,
    /// Table columns in declaration order.
    pub columns: Vec<Column>,
    /// Primary key column names in order.
    pub primary_key: Vec<String>,
    /// Secondary indexes on this table.
    pub indexes: Vec<Index>,
}

/// A SQLite column definition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column {
    /// Column name.
    pub name: String,
    /// SQLite `STRICT` column type.
    pub sqlite_type: SqliteType,
    /// Whether `NULL` is allowed.
    pub nullable: bool,
    /// Optional `DEFAULT` expression.
    pub default: Option<String>,
}

/// A SQLite index definition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Index {
    /// Index name.
    pub name: String,
    /// Indexed column names in order.
    pub columns: Vec<String>,
    /// Whether `CREATE UNIQUE INDEX` should be emitted.
    pub unique: bool,
}

/// Parse Wesley IR `1.0.0` JSON into a [`Schema`].
pub fn parse_ir_str(ir_json: &str) -> Result<Schema, Error> {
    let ir: WesleyIR = serde_json::from_str(ir_json)?;
    from_ir(&ir)
}

/// Interpret a [`WesleyIR`] into a [`Schema`].
pub fn from_ir(ir: &WesleyIR) -> Result<Schema, Error> {
    if ir.version != IR_VERSION {
        return Err(Error::UnsupportedIrVersion(ir.version.clone()));
    }

    let type_index: HashMap<&str, &TypeDefinition> =
        ir.types.iter().map(|t| (t.name.as_str(), t)).collect();

    let mut tables = Vec::new();
    for type_def in &ir.types {
        if type_def.kind != TypeKind::Object {
            continue;
        }
        let has_table = find_directive(&type_def.directives, TABLE_DIRECTIVES).is_some();
        let has_pk = find_directive(&type_def.directives, PK_DIRECTIVES).is_some();
        if !has_table && !has_pk {
            continue;
        }
        tables.push(parse_table(type_def, &type_index)?);
    }

    Ok(Schema { tables })
}

fn find_directive<'a>(
    directives: &'a IndexMap<String, Json>,
    aliases: &[&str],
) -> Option<&'a Json> {
    aliases.iter().find_map(|name| directives.get(*name))
}

fn parse_table(
    type_def: &TypeDefinition,
    type_index: &HashMap<&str, &TypeDefinition>,
) -> Result<Table, Error> {
    let (table_name, strict) = match find_directive(&type_def.directives, TABLE_DIRECTIVES) {
        Some(Json::Bool(true)) | None => (type_def.name.clone(), true),
        Some(Json::Object(map)) => {
            let name = match map.get("name") {
                Some(Json::String(s)) if !s.is_empty() => s.clone(),
                Some(Json::Null) | None => type_def.name.clone(),
                Some(other) => {
                    return Err(Error::InvalidDirective(format!(
                        "@{}: `name` must be a non-empty string, got {other}",
                        type_def.name
                    )))
                }
            };
            let strict = match map.get("strict") {
                Some(Json::Bool(b)) => *b,
                Some(Json::Null) | None => true,
                Some(other) => {
                    return Err(Error::InvalidDirective(format!(
                        "@{}: `strict` must be a boolean, got {other}",
                        type_def.name
                    )))
                }
            };
            (name, strict)
        }
        Some(other) => {
            return Err(Error::InvalidDirective(format!(
                "@table on `{}` has invalid value {other}",
                type_def.name
            )))
        }
    };

    let mut columns = Vec::with_capacity(type_def.fields.len());
    let mut column_names = HashSet::with_capacity(type_def.fields.len());
    let mut field_pks = Vec::new();
    let mut indexes = Vec::new();

    for field in &type_def.fields {
        let sqlite_type = map_field_type(field, type_index)?;
        let default = parse_default(field, &table_name)?;

        if find_directive(&field.directives, PK_DIRECTIVES).is_some() {
            field_pks.push(field.name.clone());
        }
        if let Some(idx_val) = find_directive(&field.directives, INDEX_DIRECTIVES) {
            indexes.extend(parse_field_indexes(&table_name, &field.name, idx_val)?);
        }

        column_names.insert(field.name.clone());
        columns.push(Column {
            name: field.name.clone(),
            sqlite_type,
            nullable: field.r#type.nullable,
            default,
        });
    }

    let primary_key = match find_directive(&type_def.directives, PK_DIRECTIVES) {
        Some(val) => parse_primary_key(&table_name, val, &column_names)?,
        None => field_pks,
    };

    if let Some(idx_val) = find_directive(&type_def.directives, INDEX_DIRECTIVES) {
        indexes.extend(parse_table_indexes(&table_name, idx_val, &column_names)?);
    }

    Ok(Table {
        name: table_name,
        strict,
        columns,
        primary_key,
        indexes,
    })
}

fn map_field_type(
    field: &IrField,
    type_index: &HashMap<&str, &TypeDefinition>,
) -> Result<SqliteType, Error> {
    if field.r#type.is_list {
        return Ok(SqliteType::Text);
    }

    match field.r#type.base.as_str() {
        "String" | "ID" | "JSON" => Ok(SqliteType::Text),
        "Int" | "Boolean" | "Int64" => Ok(SqliteType::Integer),
        "Float" => Ok(SqliteType::Real),
        "Bytes" => Ok(SqliteType::Blob),
        other => match type_index.get(other) {
            Some(def) if def.kind == TypeKind::Enum => Ok(SqliteType::Text),
            Some(def) if def.kind == TypeKind::Scalar => {
                if def.directives.contains_key("parley_vous_int64")
                    || def.directives.contains_key("parley_int64")
                {
                    Ok(SqliteType::Integer)
                } else {
                    Ok(SqliteType::Text)
                }
            }
            _ => Err(Error::UnsupportedType(other.to_string())),
        },
    }
}

fn parse_default(field: &IrField, table_name: &str) -> Result<Option<String>, Error> {
    let Some(val) = find_directive(&field.directives, DEFAULT_DIRECTIVES) else {
        return Ok(None);
    };
    match val {
        Json::String(s) => Ok(Some(s.clone())),
        Json::Object(map) => match map.get("expr") {
            Some(Json::String(s)) => Ok(Some(s.clone())),
            other => Err(Error::InvalidDirective(format!(
                "@default on `{table_name}.{}` requires string `expr`, got {other:?}",
                field.name
            ))),
        },
        other => Err(Error::InvalidDirective(format!(
            "@default on `{table_name}.{}` has invalid value {other}",
            field.name
        ))),
    }
}

fn parse_primary_key(
    table_name: &str,
    val: &Json,
    column_names: &HashSet<String>,
) -> Result<Vec<String>, Error> {
    let cols_val = match val {
        Json::Object(map) => map.get("columns").ok_or_else(|| {
            Error::InvalidDirective(format!(
                "@primaryKey on `{table_name}` requires `columns` array"
            ))
        })?,
        other => {
            return Err(Error::InvalidDirective(format!(
                "@primaryKey on `{table_name}` must be an object, got {other}"
            )))
        }
    };

    let cols = parse_string_list(cols_val, table_name, "primaryKey")?;
    if cols.is_empty() {
        return Err(Error::InvalidDirective(format!(
            "@primaryKey on `{table_name}` must list at least one column"
        )));
    }
    for col in &cols {
        if !column_names.contains(col) {
            return Err(Error::UnknownColumn {
                table: table_name.to_string(),
                column: col.clone(),
                directive: "primaryKey".to_string(),
            });
        }
    }
    Ok(cols)
}

fn parse_table_indexes(
    table_name: &str,
    val: &Json,
    column_names: &HashSet<String>,
) -> Result<Vec<Index>, Error> {
    let items: Vec<&Json> = match val {
        Json::Array(arr) => arr.iter().collect(),
        obj @ Json::Object(_) => vec![obj],
        other => {
            return Err(Error::InvalidDirective(format!(
                "@index on `{table_name}` must be an object or array, got {other}"
            )))
        }
    };

    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let map = item.as_object().ok_or_else(|| {
            Error::InvalidDirective(format!(
                "@index entry on `{table_name}` must be an object, got {item}"
            ))
        })?;
        let name = match map.get("name") {
            Some(Json::String(s)) if !s.is_empty() => s.clone(),
            other => {
                return Err(Error::InvalidDirective(format!(
                    "@index on `{table_name}` requires non-empty string `name`, got {other:?}"
                )))
            }
        };
        let cols_val = map.get("columns").ok_or_else(|| {
            Error::InvalidDirective(format!(
                "@index `{name}` on `{table_name}` requires `columns` array"
            ))
        })?;
        let columns = parse_string_list(cols_val, table_name, "index")?;
        if columns.is_empty() {
            return Err(Error::InvalidDirective(format!(
                "@index `{name}` on `{table_name}` must list at least one column"
            )));
        }
        for col in &columns {
            if !column_names.contains(col) {
                return Err(Error::UnknownColumn {
                    table: table_name.to_string(),
                    column: col.clone(),
                    directive: "index".to_string(),
                });
            }
        }
        let unique = match map.get("unique") {
            Some(Json::Bool(b)) => *b,
            Some(Json::Null) | None => false,
            Some(other) => {
                return Err(Error::InvalidDirective(format!(
                    "@index `{name}` on `{table_name}` `unique` must be boolean, got {other}"
                )))
            }
        };
        out.push(Index {
            name,
            columns,
            unique,
        });
    }
    Ok(out)
}

fn parse_field_indexes(
    table_name: &str,
    field_name: &str,
    val: &Json,
) -> Result<Vec<Index>, Error> {
    match val {
        Json::Bool(true) => Ok(vec![Index {
            name: format!("idx_{table_name}_{field_name}"),
            columns: vec![field_name.to_string()],
            unique: false,
        }]),
        Json::Object(map) => {
            let name = match map.get("name") {
                Some(Json::String(s)) if !s.is_empty() => s.clone(),
                Some(Json::Null) | None => format!("idx_{table_name}_{field_name}"),
                Some(other) => {
                    return Err(Error::InvalidDirective(format!(
                        "@index on `{table_name}.{field_name}` `name` must be string, got {other}"
                    )))
                }
            };
            let unique = match map.get("unique") {
                Some(Json::Bool(b)) => *b,
                Some(Json::Null) | None => false,
                Some(other) => {
                    let msg = format!(
                        "@index on `{table_name}.{field_name}` `unique` must be boolean, got {other}"
                    );
                    return Err(Error::InvalidDirective(msg));
                }
            };
            Ok(vec![Index {
                name,
                columns: vec![field_name.to_string()],
                unique,
            }])
        }
        other => Err(Error::InvalidDirective(format!(
            "@index on `{table_name}.{field_name}` has invalid value {other}"
        ))),
    }
}

fn parse_string_list(val: &Json, table_name: &str, directive: &str) -> Result<Vec<String>, Error> {
    let arr = val.as_array().ok_or_else(|| {
        Error::InvalidDirective(format!(
            "@{directive} on `{table_name}` `columns` must be an array, got {val}"
        ))
    })?;
    arr.iter()
        .map(|v| {
            v.as_str().map(str::to_string).ok_or_else(|| {
                Error::InvalidDirective(format!(
                    "@{directive} on `{table_name}` `columns` must contain strings, got {v}"
                ))
            })
        })
        .collect()
}
