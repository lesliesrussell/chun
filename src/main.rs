// chun-bru
//! chun: a Bun-style toolchain for Chez Scheme.

mod add;
mod build;
mod chez;
mod init;
mod notice;
mod pkg;
mod project;
mod run;
mod test;
mod watch; // chun-4ud

use std::process::exit;

const USAGE: &str = "\
chun — a toolchain for Chez Scheme

Usage: chun <command> [args]

Commands:
  init [dir]            Create a new project (in dir, or the current directory)
  run [file] [args...]  Run a program (default: the manifest's entry)
                        [--watch] first: rerun when a source file changes
  build [-o PATH]       Build a self-contained executable (default: build/<name>)
                        [--petite] [--optimize-level 0-3]
  add <pkg>[@range]...  Add packages from the Akku index (writes chun.lock)
  install               Install dependencies (from chun.lock when it is current)
  remove <pkg>...       Remove dependencies (and what only they needed)
  update [pkg...]       Move dependencies to the newest versions their ranges allow
  test [FILTER...]      Run *.test.ss files in parallel [--json] [-j N] [--timeout S]
                        [--test-timeout MS] [--only] [--watch] [-v]

Options:
  -h, --help            Show this help
  -V, --version         Show versions";

/// Prints an error (and an optional fix) and exits 1. Never returns.
pub fn fail(what: &str, hint: Option<&str>) -> ! {
    eprintln!("error: {what}");
    if let Some(h) = hint {
        eprintln!("  hint: {h}");
    }
    exit(1)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (cmd, rest) = match args.split_first() {
        Some((c, r)) => (c.as_str(), r),
        None => {
            println!("{USAGE}");
            exit(0)
        }
    };
    let code = match cmd {
        "init" => init::main(rest),
        // chun-4ud
        "run" if rest.first().is_some_and(|a| a == "--watch") => watch::main("run", &rest[1..]),
        "test" if rest.iter().any(|a| a == "--watch") => {
            let rest: Vec<String> = rest.iter().filter(|a| *a != "--watch").cloned().collect();
            watch::main("test", &rest)
        }
        "run" => run::main(rest),
        "build" => build::main(rest),
        "test" => test::main(rest),
        "add" => add::add(rest),
        "install" => add::install_cmd(rest),
        // chun-5s2
        "remove" => add::remove(rest),
        "update" => add::update(rest),
        // Hidden: raw driver access, used by chun itself for child processes.
        "__driver" => chez::run_driver(rest),
        "-h" | "--help" | "help" => {
            println!("{USAGE}");
            0
        }
        "-V" | "--version" => {
            println!(
                "chun {} (Chez Scheme {} {})",
                env!("CARGO_PKG_VERSION"),
                chez::CHEZ_VERSION,
                chez::CHEZ_MACHINE
            );
            0
        }
        other => fail(
            &format!("unknown command `{other}`"),
            Some("run `chun --help` to list commands"),
        ),
    };
    exit(code)
}
