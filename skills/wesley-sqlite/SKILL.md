---
name: wesley-sqlite
description: Compile GraphQL SDL to STRICT SQLite DDL, forward migrations, TypeScript row types, and bun:sqlite bindings via Wesley IR 1.0.0, or apply and drift-check SQLite migrations.
---

# wesley-sqlite

Compile GraphQL SDL into deterministic `STRICT` SQLite schemas, forward migrations, TypeScript interfaces, and `bun:sqlite` bindings, then apply and verify migrations against SQLite databases.

## Workflow

1. **Author GraphQL SDL** with SQLite directives (`@table`, `@primaryKey`, `@index`, `@default`).
   - Annotate every persisted `type` with `@table(name: "snake_case", strict: true)` and `@primaryKey(columns: ["..."])`.
   - Use `@index(name: "idx_...", columns: ["..."], unique: false)` for indexes and `@default(expr: "...")` for SQLite column defaults.
2. **Compile SDL to Wesley IR `1.0.0`**:
   ```sh
   wesley schema lower --schema schema/db.graphql --json > db.ir.json
   ```
3. **Emit `STRICT` DDL and TypeScript artifacts**:
   ```sh
   wesley-sqlite ddl        --ir db.ir.json --out schema/db.sql
   wesley-sqlite typescript --ir db.ir.json --out src/gen/db/db.types.ts
   wesley-sqlite bindings   --ir db.ir.json --out src/gen/db/db.bindings.ts
   ```
4. **Generate forward migrations and check drift** against the previous IR snapshot:
   ```sh
   wesley-sqlite migrate --from v1.ir.json --to v2.ir.json --out migrations/0002_update.sql
   wesley-sqlite migrate --from v1.ir.json --to v2.ir.json --check
   ```
   - `migrate --check` exits `0` when identical and non-zero when schemas differ.
   - Structural changes (primary key, column type/nullability/default, or dropped columns) emit a transactional 12-step table rebuild (`PRAGMA foreign_keys=OFF; BEGIN; ... COMMIT; PRAGMA foreign_keys=ON;`).
5. **Apply migrations to SQLite**:
   ```sh
   wesley-sqlite apply --db data/app.db --migrations migrations/
   ```
   - Executes `.sql` files in lexical order (`0001_*.sql`, `0002_*.sql`, ...).
   - Records `(name, sha256, applied_at)` in `_wesley_migrations` (`STRICT`).
   - Refuses to proceed if an already-applied `.sql` file has a modified SHA-256 checksum.

## STRICT SQLite Rules

| GraphQL Scalar / Kind | SQLite `STRICT` Type |
| --- | --- |
| `String`, `ID`, `JSON`, `Enum`, lists | `TEXT` |
| `Int`, `Int64`, `Boolean` | `INTEGER` |
| `Float` | `REAL` |
| `Bytes` | `BLOB` |

- Every generated table uses `STRICT` unless `@table(strict: false)` is explicitly set.
- `wesley-sqlite` ignores foreign directives (`@parley_vous_*`, `@cli*`, `@domain`) and skips object types without `@table`.

## Completion Criteria

- SDL lowers cleanly to Wesley IR `1.0.0`.
- Generated `db.sql`, `db.types.ts`, and `db.bindings.ts` are up to date with the IR.
- `wesley-sqlite migrate --from <committed.ir.json> --to <current.ir.json> --check` passes or a numbered migration `.sql` file is generated and applied via `wesley-sqlite apply`.
