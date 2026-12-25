// chun-bru
//! Locates the pinned Chez Scheme build, compiles chun's Scheme runtime into
//! boot files, stages everything `include_bytes!` needs in OUT_DIR, and links
//! the Chez kernel into the chun binary.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The one Chez version chun embeds (DECISIONS.md D3).
const CHEZ_VERSION: &str = "10.4.1";

fn main() {
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    for v in ["CHUN_CHEZ_LIB", "CHUN_CHEZ"] {
        println!("cargo:rerun-if-env-changed={v}");
    }
    println!("cargo:rerun-if-changed=runtime");

    let lib = find_chez_lib();
    check_header_version(&lib);
    let chez = find_chez_exe();

    // Stage runtime files for include_bytes!.
    for f in [
        "petite.boot",
        "scheme.boot",
        "libkernel.a",
        "liblz4.a",
        "libz.a",
        "scheme.h",
    ] {
        stage(&lib.join(f), &out.join(f));
    }
    for f in fs::read_dir(manifest_dir.join("runtime")).unwrap() {
        let p = f.unwrap().path();
        if p.is_file() {
            stage(&p, &out.join(p.file_name().unwrap()));
        }
    }
    // chun-7ml: on musl, chun ships musl's static libc and start files so
    // `chun build` outputs are fully static on any distro.
    if env::var("CARGO_CFG_TARGET_ENV").unwrap() == "musl" {
        // Staged as musl-*: a file named libc.a in OUT_DIR (a link search
        // directory) would be picked up for -lc.
        for f in ["libc.a", "crt1.o", "crti.o", "crtn.o"] {
            stage(&find_musl_file(f), &out.join(format!("musl-{f}")));
        }
    } else {
        // Keep include_bytes! paths valid; these are never used off musl.
        for f in ["libc.a", "crt1.o", "crti.o", "crtn.o"] {
            let _ = fs::remove_file(out.join(f)); // left by an earlier build
            let p = out.join(format!("musl-{f}"));
            let _ = fs::remove_file(&p);
            fs::write(p, b"").unwrap();
        }
    }
    compile_runtime(&chez, &out);
    compile_native(&out);
    // chun-il6: start-up boot file for `chun build` outputs.
    let launcher = out.join("launcher.boot");
    let script = format!(
        "(compile-file-message #f)\n(optimize-level 2)\n(compile-file {} {})\n(make-boot-file {} '(\"scheme\" \"petite\") {})\n",
        sq(&out.join("launcher.ss")),
        sq(&out.join("launcher.so")),
        sq(&launcher),
        sq(&out.join("launcher.so"))
    );
    run_script(&chez, &out, &script, &launcher);
    // chun-05e: same launcher for `chun build --petite` (needs only petite.boot).
    let launcher_p = out.join("launcher-petite.boot");
    let script = format!(
        "(make-boot-file {} '(\"petite\") {})\n",
        sq(&launcher_p),
        sq(&out.join("launcher.so"))
    );
    run_script(&chez, &out, &script, &launcher_p);

    let os = env::var("CARGO_CFG_TARGET_OS").unwrap();
    println!("cargo:rustc-env=CHUN_CHEZ_VERSION={CHEZ_VERSION}");
    println!(
        "cargo:rustc-env=CHUN_CHEZ_MACHINE={}",
        lib.file_name().unwrap().to_string_lossy()
    );
    println!("cargo:rustc-link-search=native={}", out.display());
    for l in [
        "chun-native",
        "sqlite3",
        "uv",
        "ssl",
        "crypto",
        "kernel",
        "lz4",
        "z",
    ] {
        println!("cargo:rustc-link-lib=static={l}");
    }
    if env::var("CARGO_CFG_TARGET_ENV").unwrap() == "musl" {
        // chun-7ml: a static musl binary. libm/libdl/libpthread/librt are all
        // part of musl's libc; libgcc supplies helpers the Chez kernel uses
        // (e.g. __clear_cache on aarch64) that Rust's self-contained musl link
        // leaves out.
        let libgcc = cc_path("-print-libgcc-file-name");
        println!(
            "cargo:rustc-link-search=native={}",
            libgcc.parent().unwrap().display()
        );
        println!("cargo:rustc-link-lib=static=gcc");
        return;
    }
    let sys: &[&str] = if os == "macos" {
        &["iconv", "ncurses"]
    } else {
        &["m", "dl", "pthread", "rt"]
    };
    for l in sys {
        println!("cargo:rustc-link-lib=dylib={l}");
    }
}

fn compile_native(out: &Path) {
    println!("cargo:rerun-if-env-changed=CHUN_SQLITE_PREFIX");
    let prefix = env::var_os("CHUN_SQLITE_PREFIX")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
                PathBuf::from("/opt/homebrew/opt/sqlite")
            } else {
                PathBuf::from("/usr")
            }
        });
    let sqlite = prefix.join("lib/libsqlite3.a");
    println!("cargo:rerun-if-changed={}", sqlite.display());
    if !sqlite.is_file() {
        die(&format!(
            "{} is missing; install Homebrew sqlite or Alpine sqlite-dev and sqlite-static, or set CHUN_SQLITE_PREFIX",
            sqlite.display()
        ));
    }
    stage(&sqlite, &out.join("libsqlite3.a"));
    println!("cargo:rerun-if-env-changed=CHUN_LIBUV_PREFIX");
    let uv_prefix = env::var_os("CHUN_LIBUV_PREFIX")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
                PathBuf::from("/opt/homebrew/opt/libuv")
            } else {
                PathBuf::from("/usr")
            }
        });
    let libuv = uv_prefix.join("lib/libuv.a");
    println!("cargo:rerun-if-changed={}", libuv.display());
    stage(&libuv, &out.join("libuv.a"));
    println!("cargo:rerun-if-env-changed=CHUN_OPENSSL_PREFIX");
    let ssl_prefix = env::var_os("CHUN_OPENSSL_PREFIX")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
                PathBuf::from("/opt/homebrew/opt/openssl@3")
            } else {
                PathBuf::from("/usr")
            }
        });
    let crypto = ssl_prefix.join("lib/libcrypto.a");
    println!("cargo:rerun-if-changed={}", crypto.display());
    stage(&crypto, &out.join("libcrypto.a"));
    let ssl = ssl_prefix.join("lib/libssl.a");
    println!("cargo:rerun-if-changed={}", ssl.display());
    stage(&ssl, &out.join("libssl.a"));
    let ca = Path::new("third_party/ca-certificates/ca-bundle.pem");
    println!("cargo:rerun-if-changed={}", ca.display());
    stage(ca, &out.join("ca-bundle.pem"));
    let object = out.join("chun_native.o");
    let status = Command::new(env::var_os("CC").unwrap_or_else(|| "cc".into()))
        .args(["-O2", "-fPIC", "-c", "-I"])
        .arg(out)
        .arg("-I")
        .arg(prefix.join("include"))
        .arg("-I")
        .arg(uv_prefix.join("include"))
        .arg("-I")
        .arg(ssl_prefix.join("include"))
        .arg(out.join("chun_native.c"))
        .arg("-o")
        .arg(&object)
        .status();
    if !status.is_ok_and(|s| s.success()) {
        die("cannot compile native runtime; install the SQLite headers or set CHUN_SQLITE_PREFIX");
    }
    let status = Command::new(env::var_os("AR").unwrap_or_else(|| "ar".into()))
        .arg("crs")
        .arg(out.join("libchun-native.a"))
        .arg(object)
        .status();
    if !status.is_ok_and(|s| s.success()) {
        die("cannot archive native runtime");
    }
}

/// chun-7ml: a file of the musl C library, from $CHUN_MUSL_LIB or as the C
/// compiler reports it (`cc -print-file-name=libc.a`).
fn find_musl_file(f: &str) -> PathBuf {
    println!("cargo:rerun-if-env-changed=CHUN_MUSL_LIB");
    if let Ok(d) = env::var("CHUN_MUSL_LIB") {
        let p = PathBuf::from(d).join(f);
        if p.is_file() {
            return p;
        }
        die(&format!("CHUN_MUSL_LIB has no {f}"));
    }
    // Asking the compiler is only right on a musl host: cross-building from a
    // glibc host it would report glibc's libc.a, silently linking glibc.
    if env::var("HOST").ok() != env::var("TARGET").ok() {
        die(&format!(
            "cross-compiling to {}: set CHUN_MUSL_LIB to the directory holding musl's {f}",
            env::var("TARGET").unwrap_or_default()
        ));
    }
    cc_path(&format!("-print-file-name={f}"))
}

/// chun-7ml: a path the C compiler reports for `flag`; it must exist.
fn cc_path(flag: &str) -> PathBuf {
    let cc = env::var("CC").unwrap_or_else(|_| "cc".into());
    let o = Command::new(&cc)
        .arg(flag)
        .output()
        .unwrap_or_else(|e| die(&format!("running {cc}: {e}")));
    let p = PathBuf::from(String::from_utf8_lossy(&o.stdout).trim());
    if p.is_absolute() && p.is_file() {
        return p;
    }
    die(&format!(
        "`{cc} {flag}` gave {}, which does not exist",
        p.display()
    ))
}

/// Copies a file, replacing a previous (possibly read-only) copy.
fn stage(from: &Path, to: &Path) {
    let _ = fs::remove_file(to);
    fs::copy(from, to).unwrap_or_else(|e| die(&format!("copy {}: {e}", from.display())));
}

fn die(msg: &str) -> ! {
    eprintln!("\nchun build.rs error: {msg}\n");
    std::process::exit(1);
}

/// Directory holding scheme.h, libkernel.a and the boot files.
fn find_chez_lib() -> PathBuf {
    if let Ok(p) = env::var("CHUN_CHEZ_LIB") {
        let p = PathBuf::from(p);
        if p.join("scheme.h").is_file() {
            return p;
        }
        die(&format!("CHUN_CHEZ_LIB={} has no scheme.h", p.display()));
    }
    let roots = [
        format!("/opt/homebrew/opt/chezscheme/lib/csv{CHEZ_VERSION}"),
        format!("/usr/local/opt/chezscheme/lib/csv{CHEZ_VERSION}"),
        format!("/opt/chez/lib/csv{CHEZ_VERSION}"),
        format!("/usr/local/lib/csv{CHEZ_VERSION}"),
    ];
    for r in &roots {
        if let Ok(rd) = fs::read_dir(r) {
            for e in rd.flatten() {
                if e.path().join("scheme.h").is_file() && e.path().join("libkernel.a").is_file() {
                    return e.path();
                }
            }
        }
    }
    die(&format!(
        "could not find a Chez Scheme {CHEZ_VERSION} install with libkernel.a.\n  \
         Looked in: {}\n  Fix: install Chez {CHEZ_VERSION} (e.g. `brew install chezscheme`) or set \
         CHUN_CHEZ_LIB to the directory containing scheme.h.",
        roots.join(", ")
    ))
}

fn check_header_version(lib: &Path) {
    let h = fs::read_to_string(lib.join("scheme.h")).unwrap();
    let want = format!("#define VERSION \"{CHEZ_VERSION}\"");
    if !h.contains(&want) {
        die(&format!(
            "{} is not Chez {CHEZ_VERSION}; chun pins this version (DECISIONS.md D3)",
            lib.display()
        ));
    }
}

/// Host Chez used only at chun build time to compile chun's own runtime.
fn find_chez_exe() -> PathBuf {
    let cands: Vec<String> = match env::var("CHUN_CHEZ") {
        Ok(p) => vec![p],
        Err(_) => vec![
            "chez".into(),
            "scheme".into(),
            "/opt/chez/bin/scheme".into(),
        ],
    };
    for c in &cands {
        if let Ok(o) = Command::new(c).arg("--version").output() {
            let v = String::from_utf8_lossy(&o.stderr).trim().to_string()
                + String::from_utf8_lossy(&o.stdout).trim();
            if v == CHEZ_VERSION {
                return PathBuf::from(c);
            }
        }
    }
    die(&format!(
        "no Chez {CHEZ_VERSION} executable found (tried {}); set CHUN_CHEZ",
        cands.join(", ")
    ))
}

/// Compiles runtime/*.sls (support libraries, registered in the heap at boot)
/// and runtime/driver.ss into driver.boot, which chun loads in-process.
fn compile_runtime(chez: &Path, out: &Path) {
    let mut libs: Vec<PathBuf> = fs::read_dir(out)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "sls"))
        .collect();
    libs.sort();
    let mut script = String::from("(compile-file-message #f)\n(optimize-level 2)\n");
    let mut objs = Vec::new();
    for l in &libs {
        let so = l.with_extension("so");
        script += &format!("(compile-library {} {})\n", sq(l), sq(&so));
        objs.push(so);
    }
    let driver = out.join("driver.so");
    script += &format!(
        "(compile-file {} {})\n",
        sq(&out.join("driver.ss")),
        sq(&driver)
    );
    objs.push(driver);
    let boot = out.join("driver.boot");
    let objs: Vec<String> = objs.iter().map(|o| sq(o)).collect();
    script += &format!(
        "(make-boot-file {} '(\"scheme\" \"petite\") {})\n",
        sq(&boot),
        objs.join(" ")
    );
    run_script(chez, out, &script, &boot);
}

/// A path as a Scheme string literal.
fn sq(p: &Path) -> String {
    let s = p
        .to_str()
        .unwrap_or_else(|| die(&format!("non-UTF-8 path {}", p.display())));
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Runs a Chez script with --script (non-zero exit on any error) and checks
/// that `product` was freshly written.
fn run_script(chez: &Path, out: &Path, script: &str, product: &Path) {
    let _ = fs::remove_file(product);
    let sp = out.join(format!(
        "{}.build.ss",
        product.file_name().unwrap().to_string_lossy()
    ));
    // chun-nwo: where (include "...") in the runtime files looks
    let script = format!("(source-directories (list {}))\n{script}", sq(out));
    fs::write(&sp, script).unwrap();
    let st = Command::new(chez)
        .arg("--script")
        .arg(&sp)
        .status()
        .unwrap_or_else(|e| die(&format!("running {}: {e}", chez.display())));
    if !st.success() || !product.is_file() {
        die(&format!(
            "compiling chun's Scheme runtime ({}) failed; see output above",
            product.display()
        ));
    }
}
