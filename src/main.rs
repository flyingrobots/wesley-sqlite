//! `wesley-sqlite`: reads Wesley IR `1.0.0` and emits `STRICT` SQLite DDL, migrations, and TypeScript bindings.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "\
usage:
  wesley-sqlite ddl [--ir <file>] [--out <file>]                                           emit STRICT SQLite DDL from Wesley IR 1.0.0
  wesley-sqlite typescript [--ir <file>] [--out <file>]                                    emit TypeScript row interfaces (db.types.ts)
  wesley-sqlite bindings [--ir <file>] [--migrations <dir>] [--out <file>]                 emit bun:sqlite bindings (db.bindings.ts)
  wesley-sqlite migrate --from <ir> --to <ir> [--out <file> | --check | --migrations <dir> [--name <slug>]]
                                                                                           emit forward SQLite migration, check drift, or write numbered migration
  wesley-sqlite apply --db <path> --migrations <dir>                                       apply pending .sql migrations to SQLite DB
  wesley-sqlite parity [--ir <file>] --migrations <dir>                                    verify migrated DB schema matches fresh DDL from IR
  wesley-sqlite [--ir <file>] [--out <file>]                                               alias for `wesley-sqlite ddl`
  wesley-sqlite --version | -V                                                             print version
  wesley-sqlite --help | -h                                                                print help

Reads Wesley IR (`wesley schema lower --json`) from --ir or stdin (for `ddl`, `typescript`, `bindings`, `parity`).";

#[derive(Clone, Copy, PartialEq, Eq)]
enum SingleIrMode {
    Ddl,
    Typescript,
    Bindings,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Subcommand {
    SingleIr(SingleIrMode),
    Migrate,
    Apply,
    Parity,
}

enum Command {
    SingleIr {
        mode: SingleIrMode,
        ir: Option<PathBuf>,
        out: Option<PathBuf>,
        migrations: Option<PathBuf>,
    },
    Migrate {
        from: PathBuf,
        to: PathBuf,
        out: Option<PathBuf>,
        check: bool,
        migrations: Option<PathBuf>,
        name: Option<String>,
    },
    Apply {
        db: PathBuf,
        migrations: PathBuf,
    },
    Parity {
        ir: Option<PathBuf>,
        migrations: PathBuf,
    },
    Help,
    Version,
}

fn parse_args(mut args: impl Iterator<Item = String>) -> Result<Command, String> {
    let mut subcmd = Subcommand::SingleIr(SingleIrMode::Ddl);
    let mut ir = None;
    let mut from = None;
    let mut to = None;
    let mut out = None;
    let mut check = false;
    let mut db = None;
    let mut migrations = None;
    let mut name = None;

    let mut first = true;
    while let Some(arg) = args.next() {
        if first {
            first = false;
            match arg.as_str() {
                "ddl" => {
                    subcmd = Subcommand::SingleIr(SingleIrMode::Ddl);
                    continue;
                }
                "typescript" => {
                    subcmd = Subcommand::SingleIr(SingleIrMode::Typescript);
                    continue;
                }
                "bindings" => {
                    subcmd = Subcommand::SingleIr(SingleIrMode::Bindings);
                    continue;
                }
                "migrate" => {
                    subcmd = Subcommand::Migrate;
                    continue;
                }
                "apply" => {
                    subcmd = Subcommand::Apply;
                    continue;
                }
                "parity" => {
                    subcmd = Subcommand::Parity;
                    continue;
                }
                "--help" | "-h" => return Ok(Command::Help),
                "--version" | "-V" => return Ok(Command::Version),
                _ => {}
            }
        }
        match arg.as_str() {
            "--ir" if matches!(subcmd, Subcommand::SingleIr(_) | Subcommand::Parity) => {
                let val = args.next().ok_or("--ir requires a file path")?;
                ir = Some(PathBuf::from(val));
            }
            "--from" if subcmd == Subcommand::Migrate => {
                let val = args.next().ok_or("--from requires a file path")?;
                from = Some(PathBuf::from(val));
            }
            "--to" if subcmd == Subcommand::Migrate => {
                let val = args.next().ok_or("--to requires a file path")?;
                to = Some(PathBuf::from(val));
            }
            "--check" if subcmd == Subcommand::Migrate => {
                check = true;
            }
            "--name" if subcmd == Subcommand::Migrate => {
                let val = args.next().ok_or("--name requires a migration slug")?;
                name = Some(val);
            }
            "--out" if matches!(subcmd, Subcommand::SingleIr(_) | Subcommand::Migrate) => {
                let val = args.next().ok_or("--out requires a file path")?;
                out = Some(PathBuf::from(val));
            }
            "--db" if subcmd == Subcommand::Apply => {
                let val = args.next().ok_or("--db requires a file path")?;
                db = Some(PathBuf::from(val));
            }
            "--migrations"
                if matches!(
                    subcmd,
                    Subcommand::SingleIr(SingleIrMode::Bindings)
                        | Subcommand::Migrate
                        | Subcommand::Apply
                        | Subcommand::Parity
                ) =>
            {
                let val = args
                    .next()
                    .ok_or("--migrations requires a directory path")?;
                migrations = Some(PathBuf::from(val));
            }
            "--help" | "-h" => return Ok(Command::Help),
            "--version" | "-V" => return Ok(Command::Version),
            other => return Err(format!("unknown option `{other}`")),
        }
    }

    match subcmd {
        Subcommand::SingleIr(mode) => Ok(Command::SingleIr {
            mode,
            ir,
            out,
            migrations,
        }),
        Subcommand::Migrate => {
            let from = from.ok_or("migrate requires --from <ir>")?;
            let to = to.ok_or("migrate requires --to <ir>")?;
            if migrations.is_some() && (out.is_some() || check) {
                return Err("--migrations cannot be combined with --out or --check".to_string());
            }
            if name.is_some() && migrations.is_none() {
                return Err("--name requires --migrations <dir>".to_string());
            }
            Ok(Command::Migrate {
                from,
                to,
                out,
                check,
                migrations,
                name,
            })
        }
        Subcommand::Apply => {
            let db = db.ok_or("apply requires --db <path>")?;
            let migrations = migrations.ok_or("apply requires --migrations <dir>")?;
            Ok(Command::Apply { db, migrations })
        }
        Subcommand::Parity => {
            let migrations = migrations.ok_or("parity requires --migrations <dir>")?;
            Ok(Command::Parity { ir, migrations })
        }
    }
}

fn read_ir_input(ir: Option<&Path>) -> Result<String, String> {
    match ir {
        Some(path) => {
            std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))
        }
        None => {
            let mut buf = String::new();
            std::io::stdin()
                .read_to_string(&mut buf)
                .map_err(|e| format!("stdin: {e}"))?;
            Ok(buf)
        }
    }
}

fn write_output(out: Option<&Path>, content: &str) -> Result<(), String> {
    match out {
        Some(path) => {
            if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("{}: {e}", parent.display()))?;
            }
            std::fs::write(path, content).map_err(|e| format!("{}: {e}", path.display()))
        }
        None => std::io::stdout()
            .write_all(content.as_bytes())
            .map_err(|e| format!("stdout: {e}")),
    }
}

fn run(cmd: &Command) -> Result<(), String> {
    match cmd {
        Command::SingleIr {
            mode,
            ir,
            out,
            migrations,
        } => {
            let ir_json = read_ir_input(ir.as_deref())?;
            let output = match mode {
                SingleIrMode::Ddl => wesley_sqlite::emit_ddl(&ir_json),
                SingleIrMode::Typescript => wesley_sqlite::emit_typescript(&ir_json),
                SingleIrMode::Bindings => match migrations {
                    Some(dir) => wesley_sqlite::emit_bindings_with_migrations(&ir_json, dir),
                    None => wesley_sqlite::emit_bindings(&ir_json),
                },
            }
            .map_err(|e| e.to_string())?;
            write_output(out.as_deref(), &output)
        }
        Command::Migrate {
            from,
            to,
            out,
            check,
            migrations,
            name,
        } => {
            let from_json =
                std::fs::read_to_string(from).map_err(|e| format!("{}: {e}", from.display()))?;
            let to_json =
                std::fs::read_to_string(to).map_err(|e| format!("{}: {e}", to.display()))?;
            let sql =
                wesley_sqlite::emit_migration(&from_json, &to_json).map_err(|e| e.to_string())?;
            if *check {
                if sql.is_empty() {
                    Ok(())
                } else {
                    Err("schema drift detected between --from and --to".to_string())
                }
            } else if let Some(dir) = migrations {
                match wesley_sqlite::migrate::write_numbered_migration(
                    dir,
                    &sql,
                    name.as_deref(),
                )
                .map_err(|e| e.to_string())?
                {
                    Some(path) => {
                        println!("wrote {}", path.display());
                        Ok(())
                    }
                    None => Ok(()),
                }
            } else {
                write_output(out.as_deref(), &sql)
            }
        }
        Command::Apply { db, migrations } => {
            let applied = wesley_sqlite::apply::apply_migrations(db, migrations)
                .map_err(|e| e.to_string())?;
            if applied.is_empty() {
                println!("no pending migrations");
            } else {
                for name in applied {
                    println!("applied {name}");
                }
            }
            Ok(())
        }
        Command::Parity { ir, migrations } => {
            let ir_json = read_ir_input(ir.as_deref())?;
            let report =
                wesley_sqlite::check_parity(&ir_json, migrations).map_err(|e| e.to_string())?;
            if report.is_match() {
                Ok(())
            } else {
                Err(format!(
                    "schema parity mismatch between migrations and fresh DDL:\n  - {}",
                    report.diffs.join("\n  - ")
                ))
            }
        }
        Command::Help | Command::Version => Ok(()),
    }
}

fn main() -> ExitCode {
    let cmd = match parse_args(std::env::args().skip(1)) {
        Ok(c) => c,
        Err(msg) => {
            eprintln!("wesley-sqlite: {msg}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };

    match cmd {
        Command::Help => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        Command::Version => {
            println!("wesley-sqlite {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        _ => match run(&cmd) {
            Ok(()) => ExitCode::SUCCESS,
            Err(msg) => {
                eprintln!("wesley-sqlite: {msg}");
                ExitCode::FAILURE
            }
        },
    }
}
