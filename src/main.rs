//! `wesley-sqlite`: reads Wesley IR `1.0.0` and emits `STRICT` SQLite DDL, migrations, and TypeScript bindings.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "\
usage:
  wesley-sqlite ddl [--ir <file>] [--out <file>]               emit STRICT SQLite DDL from Wesley IR 1.0.0
  wesley-sqlite typescript [--ir <file>] [--out <file>]        emit TypeScript row interfaces (db.types.ts)
  wesley-sqlite bindings [--ir <file>] [--out <file>]          emit bun:sqlite bindings (db.bindings.ts)
  wesley-sqlite migrate --from <ir> --to <ir> [--out <file>]   emit forward SQLite migration between two IR snapshots
  wesley-sqlite [--ir <file>] [--out <file>]                   alias for `wesley-sqlite ddl`
  wesley-sqlite --version | -V                                 print version
  wesley-sqlite --help | -h                                    print help

Reads Wesley IR (`wesley schema lower --json`) from --ir or stdin (for `ddl`, `typescript`, `bindings`).";

#[derive(Clone, Copy)]
enum SingleIrMode {
    Ddl,
    Typescript,
    Bindings,
}

enum Command {
    SingleIr {
        mode: SingleIrMode,
        ir: Option<PathBuf>,
        out: Option<PathBuf>,
    },
    Migrate {
        from: PathBuf,
        to: PathBuf,
        out: Option<PathBuf>,
    },
    Help,
    Version,
}

fn parse_args(mut args: impl Iterator<Item = String>) -> Result<Command, String> {
    let mut is_migrate = false;
    let mut mode = SingleIrMode::Ddl;
    let mut ir = None;
    let mut from = None;
    let mut to = None;
    let mut out = None;

    let mut first = true;
    while let Some(arg) = args.next() {
        if first {
            first = false;
            match arg.as_str() {
                "ddl" => {
                    mode = SingleIrMode::Ddl;
                    continue;
                }
                "typescript" => {
                    mode = SingleIrMode::Typescript;
                    continue;
                }
                "bindings" => {
                    mode = SingleIrMode::Bindings;
                    continue;
                }
                "migrate" => {
                    is_migrate = true;
                    continue;
                }
                "--help" | "-h" => return Ok(Command::Help),
                "--version" | "-V" => return Ok(Command::Version),
                _ => {}
            }
        }
        match arg.as_str() {
            "--ir" if !is_migrate => {
                let val = args.next().ok_or("--ir requires a file path")?;
                ir = Some(PathBuf::from(val));
            }
            "--from" if is_migrate => {
                let val = args.next().ok_or("--from requires a file path")?;
                from = Some(PathBuf::from(val));
            }
            "--to" if is_migrate => {
                let val = args.next().ok_or("--to requires a file path")?;
                to = Some(PathBuf::from(val));
            }
            "--out" => {
                let val = args.next().ok_or("--out requires a file path")?;
                out = Some(PathBuf::from(val));
            }
            "--help" | "-h" => return Ok(Command::Help),
            "--version" | "-V" => return Ok(Command::Version),
            other => return Err(format!("unknown option `{other}`")),
        }
    }

    if is_migrate {
        let from = from.ok_or("migrate requires --from <ir>")?;
        let to = to.ok_or("migrate requires --to <ir>")?;
        Ok(Command::Migrate { from, to, out })
    } else {
        Ok(Command::SingleIr { mode, ir, out })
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
        Command::SingleIr { mode, ir, out } => {
            let ir_json = match ir {
                Some(path) => {
                    std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?
                }
                None => {
                    let mut buf = String::new();
                    std::io::stdin()
                        .read_to_string(&mut buf)
                        .map_err(|e| format!("stdin: {e}"))?;
                    buf
                }
            };
            let output = match mode {
                SingleIrMode::Ddl => wesley_sqlite::emit_ddl(&ir_json),
                SingleIrMode::Typescript => wesley_sqlite::emit_typescript(&ir_json),
                SingleIrMode::Bindings => wesley_sqlite::emit_bindings(&ir_json),
            }
            .map_err(|e| e.to_string())?;
            write_output(out.as_deref(), &output)
        }
        Command::Migrate { from, to, out } => {
            let from_json =
                std::fs::read_to_string(from).map_err(|e| format!("{}: {e}", from.display()))?;
            let to_json =
                std::fs::read_to_string(to).map_err(|e| format!("{}: {e}", to.display()))?;
            let sql =
                wesley_sqlite::emit_migration(&from_json, &to_json).map_err(|e| e.to_string())?;
            write_output(out.as_deref(), &sql)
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
