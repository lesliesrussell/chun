// chun-bru
//! `chun init [dir]`: scaffold a project.

use crate::fail;
use crate::project::MANIFEST;
use std::fs;
use std::path::{Path, PathBuf};

pub fn main(args: &[String]) -> i32 {
    let dir: PathBuf = match args {
        [] => std::env::current_dir().unwrap(),
        [d] if !d.starts_with('-') => PathBuf::from(d),
        _ => fail("usage: chun init [dir]", None),
    };
    let abs = if dir.is_absolute() {
        dir.clone()
    } else {
        std::env::current_dir().unwrap().join(&dir)
    };
    let name = abs
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    if !valid_name(&name) {
        fail(
            &format!("`{name}` is not a valid package name"),
            Some(
                "use lowercase letters, digits and `-`, starting with a letter (it becomes a library name)",
            ),
        );
    }
    if abs.join(MANIFEST).exists() {
        fail(
            &format!("{} already exists", dir.join(MANIFEST).display()),
            Some("this is already a chun project"),
        );
    }
    let files = templates(&name);
    for (rel, _) in &files {
        if abs.join(rel).exists() {
            fail(
                &format!(
                    "{} already exists; refusing to overwrite",
                    dir.join(rel).display()
                ),
                None,
            );
        }
    }
    for (rel, body) in &files {
        write(&abs.join(rel), body);
    }
    println!("Created {name} in {}", dir.display());
    0
}

pub fn valid_name(n: &str) -> bool {
    let mut cs = n.chars();
    matches!(cs.next(), Some('a'..='z')) && cs.all(|c| matches!(c, 'a'..='z' | '0'..='9' | '-'))
}

fn write(p: &Path, body: &str) {
    if let Some(d) = p.parent() {
        fs::create_dir_all(d)
            .unwrap_or_else(|e| fail(&format!("cannot create {}: {e}", d.display()), None));
    }
    fs::write(p, body)
        .unwrap_or_else(|e| fail(&format!("cannot write {}: {e}", p.display()), None));
}

fn templates(name: &str) -> Vec<(String, String)> {
    vec![
        (
            MANIFEST.into(),
            format!(
                r#"[package]
name = "{name}"
version = "0.1.0"
# Program run by `chun run` and compiled by `chun build`.
entry = "src/main.ss"
# Directories searched for libraries: (a b c) is found at <dir>/a/b/c.sls.
libs = ["src"]

[dependencies]
"#
            ),
        ),
        (
            "src/main.ss".into(),
            format!(
                r#"(import (chezscheme) ({name} greet))

(define (main args)
  (display (greet (if (null? args) "world" (car args))))
  (newline))

(main (command-line-arguments))
"#
            ),
        ),
        (
            format!("src/{name}/greet.sls"),
            format!(
                r#"(library ({name} greet)
  (export greet)
  (import (chezscheme))

  (define (greet who)
    (string-append "Hello, " who "!")))
"#
            ),
        ),
        // chun-hcy
        (
            "test/greet.test.ss".into(),
            format!(
                r#"(import (chezscheme) (chun test) ({name} greet))

(describe "greet"
  (test "greets by name"
    (assert-equal "Hello, Chez!" (greet "Chez")))
  (test "returns a string"
    (assert-true (string? (greet "world")))))
"#
            ),
        ),
        (".gitignore".into(), "/.chun/\n/build/\n".into()),
    ]
}
