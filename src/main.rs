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
use std::{os::unix::process::CommandExt, process::Command};

const USAGE: &str = "\
chun — a toolchain for Chez Scheme

Usage: chun <command> [args]

Commands:
  init [dir]            Create a new project (in dir, or the current directory)
  run [file] [args...]  Run a program (default: the manifest's entry) [--offline]
                        [--watch] first: rerun when a source file changes
  build [-o PATH]       Build a self-contained executable (default: build/<name>)
                        [--petite] [--optimize-level 0-3]
  chezstro [args...]    Run the Chezstro static site generator (see --help)
  add <source>...       Add Akku packages or Git sources [--yes]
  install               Install locked dependencies [--offline] [--yes]
  remove <pkg>...       Remove dependencies (and what only they needed)
  update [pkg...|--all] Refresh selected locked dependencies [--yes]
  tree                  Show resolved dependencies and their sources
  outdated              Check whether locked Git refs have moved
  cache list|clean      List or clear cached package content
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

fn run_chezstro(args: &[String]) -> ! {
    // Replace each launcher so Chezstro owns the terminal and receives signals directly.
    let forward = r#"
const executable = Bun.which("chezstro");
if (!executable) {
    console.error("error: chezstro was not found on PATH");
    process.exit(127);
}
process.execve(executable, [executable, ...process.argv.slice(1)]);
"#;
    let error = Command::new("bun")
        .args(["-e", forward, "--"])
        .args(args)
        .exec();
    fail(
        &format!("could not launch Bun for Chezstro: {error}"),
        Some("install Bun and make sure bun is on PATH"),
    );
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
        "chezstro" => run_chezstro(rest),
        "test" => test::main(rest),
        "add" => add::add(rest),
        "install" => add::install_cmd(rest),
        // chun-5s2
        "remove" => add::remove(rest),
        "update" => add::update(rest),
        "tree" => add::tree(rest),
        "outdated" => add::outdated(rest),
        "cache" => add::cache(rest),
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
