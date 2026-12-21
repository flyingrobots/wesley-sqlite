//! `wesley-sqlite`: reads Wesley IR `1.0.0` and emits `STRICT` SQLite DDL.

use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "\
usage:
  wesley-sqlite ddl [--ir <file>] [--out <file>]          emit STRICT SQLite DDL from Wesley IR 1.0.0
  wesley-sqlite typescript [--ir <file>] [--out <file>]   emit TypeScript row interfaces (db.types.ts)
  wesley-sqlite bindings [--ir <file>] [--out <file>]     emit bun:sqlite bindings (db.bindings.ts)
  wesley-sqlite [--ir <file>] [--out <file>]              alias for `wesley-sqlite ddl`
  wesley-sqlite --version | -V                            print version
  wesley-sqlite --help | -h                               print help

Reads Wesley IR (`wesley schema lower --json`) from --ir or stdin.";

enum Command {
    Ddl,
    Typescript,
    Bindings,
}

struct Args {
    command: Command,
    ir: Option<PathBuf>,
    out: Option<PathBuf>,
    help: bool,
    version: bool,
}

fn parse_args(mut args: impl Iterator<Item = String>) -> Result<Args, String> {
    let mut parsed = Args {
        command: Command::Ddl,
        ir: None,
        out: None,
        help: false,
        version: false,
    };

    let mut first = true;
    while let Some(arg) = args.next() {
        if first {
            first = false;
            match arg.as_str() {
                "ddl" => {
                    parsed.command = Command::Ddl;
                    continue;
                }
                "typescript" => {
                    parsed.command = Command::Typescript;
                    continue;
                }
                "bindings" => {
                    parsed.command = Command::Bindings;
                    continue;
                }
                "--help" | "-h" => {
                    parsed.help = true;
                    return Ok(parsed);
                }
                "--version" | "-V" => {
                    parsed.version = true;
                    return Ok(parsed);
                }
                _ => {}
            }
        }
        match arg.as_str() {
            "--ir" => {
                let val = args.next().ok_or("--ir requires a file path")?;
                parsed.ir = Some(PathBuf::from(val));
            }
            "--out" => {
                let val = args.next().ok_or("--out requires a file path")?;
                parsed.out = Some(PathBuf::from(val));
            }
            "--help" | "-h" => {
                parsed.help = true;
                return Ok(parsed);
            }
            "--version" | "-V" => {
                parsed.version = true;
                return Ok(parsed);
            }
            other => return Err(format!("unknown option `{other}`")),
        }
    }

    Ok(parsed)
}

fn run(args: &Args) -> Result<(), String> {
    let ir_json = match &args.ir {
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

    let output = match args.command {
        Command::Ddl => wesley_sqlite::emit_ddl(&ir_json),
        Command::Typescript => wesley_sqlite::emit_typescript(&ir_json),
        Command::Bindings => wesley_sqlite::emit_bindings(&ir_json),
    }
    .map_err(|e| e.to_string())?;

    match &args.out {
        Some(path) => {
            if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("{}: {e}", parent.display()))?;
            }
            std::fs::write(path, output).map_err(|e| format!("{}: {e}", path.display()))?;
        }
        None => {
            std::io::stdout()
                .write_all(output.as_bytes())
                .map_err(|e| format!("stdout: {e}"))?;
        }
    }

    Ok(())
}

fn main() -> ExitCode {
    let args = match parse_args(std::env::args().skip(1)) {
        Ok(a) => a,
        Err(msg) => {
            eprintln!("wesley-sqlite: {msg}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };

    if args.help {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    if args.version {
        println!("wesley-sqlite {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }

    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("wesley-sqlite: {msg}");
            ExitCode::FAILURE
        }
    }
}
