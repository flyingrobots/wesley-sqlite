# wesley-sqlite

Wesley target for SQLite. Reads Wesley IR `1.0.0` JSON (`wesley schema lower --json`) and emits deterministic `STRICT` SQLite `CREATE TABLE` and `CREATE INDEX` DDL.

## Usage

```sh
wesley schema lower --schema schema/db.graphql --json | wesley-sqlite ddl --out schema/db.sql
```

Or read from a file and print to stdout:

```sh
wesley-sqlite ddl --ir db.ir.json
```

Emit TypeScript row interfaces (`db.types.ts`) and `bun:sqlite` bindings (`db.bindings.ts`):

```sh
wesley-sqlite typescript --ir db.ir.json --out src/gen/db/db.types.ts
wesley-sqlite bindings   --ir db.ir.json --out src/gen/db/db.bindings.ts
```

Emit a forward migration between two IR snapshots, or check for schema drift:

```sh
wesley-sqlite migrate --from v1.ir.json --to v2.ir.json --out migrations/0002.sql
wesley-sqlite migrate --from v1.ir.json --to v2.ir.json --check
```

When adding a required column or making a nullable column required, supply a non-NULL `@default` for existing rows. SQLite generates values for a newly added `INTEGER PRIMARY KEY` when it is the sole key column. Clock defaults such as `CURRENT_TIMESTAMP` and parenthesized expressions require a table rebuild. When tightening nullability, only existing NULL values receive the default.

Apply pending `.sql` migrations to a SQLite database (tracking `(name, sha256, applied_at)` in `_wesley_migrations`):

```sh
wesley-sqlite apply --db app.db --migrations migrations/
```

The Rust CLI and generated Bun `applyMigrations` commit each generated migration file and its history row together. If a rebuild or the history insert fails, the file rolls back and earlier files stay applied. Fix the cause and rerun the migration.

Generated SQL wraps all changes in one transaction when any table needs rebuilding. The runners manage that transaction themselves, restore the connection's foreign key setting, and recognize older files with separate rebuild blocks. Checksums still cover the original file bytes. Regenerate Bun bindings to use the updated runner.

## Agent Skill

An agent skill is included at [`skills/wesley-sqlite/SKILL.md`](skills/wesley-sqlite/SKILL.md) covering the full SDL → IR `1.0.0` → DDL / migrations / TypeScript bindings → `apply` workflow.

## GraphQL SDL Directives

`wesley-sqlite` recognizes both lowered `wes_*` directive names emitted by `wesley-core` and unprefixed directive names in raw IR JSON:

| SDL Directive | Lowered IR Key | Scope | Arguments |
| --- | --- | --- | --- |
| `@table` | `wes_table` / `table` | `OBJECT` | `name: String`, `strict: Boolean = true` |
| `@primaryKey` | `wes_pk` / `primaryKey` / `pk` | `OBJECT`, `FIELD_DEFINITION` | `columns: [String!]!` (object) |
| `@index` | `wes_index` / `index` | `OBJECT`, `FIELD_DEFINITION` | `name: String!`, `columns: [String!]!`, `unique: Boolean` |
| `@default` | `wes_default` / `default` | `FIELD_DEFINITION` | `expr: String!` |

Foreign directives from sibling Wesley generators (such as `@parley_vous_*`, `@cli*`, `@domain`) are ignored, and non-table object types are skipped.

## Scalar Mapping

| GraphQL Type | SQLite `STRICT` Type |
| --- | --- |
| `String`, `ID`, `JSON`, `Enum`, lists | `TEXT` |
| `Int`, `Int64`, `Boolean` | `INTEGER` |
| `Float` | `REAL` |
| `Bytes` | `BLOB` |

## Development

```sh
cargo test --locked
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```
