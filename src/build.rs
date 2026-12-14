// chun-il6
//! `chun build`: one self-contained, whole-program-optimized executable.
//!
//! 1. Whole-program compile the entry + its libraries (in-process Chez).
//! 2. Stage the embedded toolchain (kernel libs, scheme.h, boot files).
//! 3. Generate main.c + blobs.S and link with the system C compiler.

use crate::project::{self, Project};
use crate::{chez, fail};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

static TOOLCHAIN: &[(&str, &[u8])] = &[
    (
        "libchun-native.a",
        include_bytes!(concat!(env!("OUT_DIR"), "/libchun-native.a")),
    ),
    (
        "libsqlite3.a",
        include_bytes!(concat!(env!("OUT_DIR"), "/libsqlite3.a")),
    ),
    (
        "libuv.a",
        include_bytes!(concat!(env!("OUT_DIR"), "/libuv.a")),
    ),
    (
        "libcrypto.a",
        include_bytes!(concat!(env!("OUT_DIR"), "/libcrypto.a")),
    ),
    (
        "libssl.a",
        include_bytes!(concat!(env!("OUT_DIR"), "/libssl.a")),
    ),
    (
        "ca-bundle.pem",
        include_bytes!(concat!(env!("OUT_DIR"), "/ca-bundle.pem")),
    ),
    (
        "libkernel.a",
        include_bytes!(concat!(env!("OUT_DIR"), "/libkernel.a")),
    ),
    (
        "liblz4.a",
        include_bytes!(concat!(env!("OUT_DIR"), "/liblz4.a")),
    ),
    (
        "libz.a",
        include_bytes!(concat!(env!("OUT_DIR"), "/libz.a")),
    ),
    (
        "scheme.h",
        include_bytes!(concat!(env!("OUT_DIR"), "/scheme.h")),
    ),
    (
        "petite.boot",
        include_bytes!(concat!(env!("OUT_DIR"), "/petite.boot")),
    ),
    (
        "scheme.boot",
        include_bytes!(concat!(env!("OUT_DIR"), "/scheme.boot")),
    ),
    (
        "launcher.boot",
        include_bytes!(concat!(env!("OUT_DIR"), "/launcher.boot")),
    ),
    (
        "launcher-petite.boot",
        include_bytes!(concat!(env!("OUT_DIR"), "/launcher-petite.boot")),
    ),
    (
        "app_main.c",
        include_bytes!(concat!(env!("OUT_DIR"), "/app_main.c")),
    ),
    // chun-7ml: musl libc and start files (empty and unused off musl).
    (
        "musl-libc.a",
        include_bytes!(concat!(env!("OUT_DIR"), "/musl-libc.a")),
    ),
    (
        "musl-crt1.o",
        include_bytes!(concat!(env!("OUT_DIR"), "/musl-crt1.o")),
    ),
    (
        "musl-crti.o",
        include_bytes!(concat!(env!("OUT_DIR"), "/musl-crti.o")),
    ),
    (
        "musl-crtn.o",
        include_bytes!(concat!(env!("OUT_DIR"), "/musl-crtn.o")),
    ),
];

/// chun-7ml: Linux builds of chun use musl and produce fully static
/// executables, which run on any distro.
const STATIC_MUSL: bool = cfg!(target_env = "musl");

/// System libraries the Chez kernel needs (matches build.rs).
const SYSLIBS: &[&str] = if cfg!(target_os = "macos") {
    &["-lm", "-liconv", "-lncurses"]
} else {
    &["-lm", "-ldl", "-lpthread", "-lrt"]
};

const USAGE: &str = "usage: chun build [-o|--out PATH] [--optimize-level 0-3] [--petite]";

pub fn main(args: &[String]) -> i32 {
    let mut out: Option<PathBuf> = None;
    let mut level = "2".to_string();
    let mut petite = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "-o" | "--out" => {
                out = Some(PathBuf::from(
                    it.next().unwrap_or_else(|| fail(USAGE, None)),
                ))
            }
            "--optimize-level" => {
                level = it.next().cloned().unwrap_or_default();
                if !matches!(level.as_str(), "0" | "1" | "2" | "3") {
                    fail(
                        "--optimize-level must be 0, 1, 2 or 3",
                        Some("3 is unsafe: it removes type checks"),
                    );
                }
            }
            "--petite" => petite = true, // chun-05e
            _ => fail(&format!("unexpected argument `{a}`"), Some(USAGE)),
        }
    }
    let cwd = std::env::current_dir().unwrap();
    let p = match Project::find(&cwd) {
        Some(Ok(p)) => p,
        Some(Err(e)) => fail(&e, None),
        None => fail(
            "no chun.toml found here or in any parent directory",
            Some("`chun build` builds a project; create one with `chun init`"),
        ),
    };
    if !p.entry.is_file() {
        fail(
            &format!("entry {} not found", p.entry.display()),
            Some("set `entry` in chun.toml"),
        );
    }
    let out = match out {
        Some(o) if o.is_absolute() => o,
        Some(o) => cwd.join(o),
        None => p.root.join("build").join(&p.name),
    };
    let work = p.state_dir().join("build");
    mkdir(&work);
    if let Some(d) = out.parent() {
        mkdir(d);
    }

    // 1. Whole-program compile.
    let objdir = p.state_dir().join("obj-build").join(format!("O{level}"));
    let app = work.join("app.so");
    let _ = fs::remove_file(&app);
    let mut dargs = vec![
        "build".to_string(),
        "--opt".into(),
        "optimize-level".into(),
        level.clone(),
    ];
    let _lock = project::lock(&p.state_dir()); // chun-01y
    crate::add::prepare(&p, false);
    let dirs = p.library_dirs(&objdir, &[]);
    project::prune_stale_objects(&dirs); // chun-icx
    dargs.extend(project::lib_args(&dirs, &objdir));
    dargs.extend(["--".into(), s(&p.entry), s(&objdir), s(&app)]);
    let code = chez::run_driver(&dargs);
    if code != 0 {
        return code; // the driver already explained what failed
    }
    if !app.is_file() {
        fail("whole-program compilation produced no output", None);
    }

    // 2. Toolchain.
    let tc = ensure_toolchain();

    // 3. Link.
    let blobs = work.join("blobs.S");
    // chun-05e: --petite leaves out scheme.boot (the compiler).
    let mut blob_list = vec![("chun_petite", tc.join("petite.boot"))];
    if !petite {
        blob_list.push(("chun_scheme", tc.join("scheme.boot")));
    }
    let launcher = if petite {
        "launcher-petite.boot"
    } else {
        "launcher.boot"
    };
    blob_list.push(("chun_launcher", tc.join(launcher)));
    blob_list.push(("chun_ca", tc.join("ca-bundle.pem")));
    blob_list.push(("chun_app", app.clone()));
    write_if_changed(&blobs, blobs_asm(&blob_list).as_bytes());
    let cc = std::env::var("CC")
        .ok()
        .filter(|c| !c.is_empty())
        .unwrap_or_else(|| "cc".into());
    let mut cmd = Command::new(&cc);
    if petite {
        cmd.arg("-DCHUN_PETITE");
    }
    cmd.arg("-O2").arg("-I").arg(&tc).arg("-o").arg(&out);
    if STATIC_MUSL {
        // chun-7ml: the system cc compiles and links, but against the musl
        // libc chun ships, never the distro's own C library.
        let libgcc = compiler_runtime(&cc);
        cmd.args([
            "-static",
            "-nostdlib",
            "-no-pie",
            "-fno-pie",
            "-fno-stack-protector",
        ])
        .arg(tc.join("musl-crt1.o"))
        .arg(tc.join("musl-crti.o"))
        .arg(tc.join("app_main.c"))
        .arg(&blobs)
        .arg(tc.join("libchun-native.a"))
        .arg(tc.join("libsqlite3.a"))
        .arg(tc.join("libuv.a"))
        .arg(tc.join("libssl.a"))
        .arg(tc.join("libcrypto.a"))
        .arg(tc.join("libkernel.a"))
        .arg(tc.join("liblz4.a"))
        .arg(tc.join("libz.a"))
        // libc and libgcc refer to each other; a group resolves both ways.
        .arg("-Wl,--start-group")
        .arg(tc.join("musl-libc.a"))
        .arg(libgcc)
        .arg("-Wl,--end-group")
        .arg(tc.join("musl-crtn.o"));
    } else {
        cmd.arg(tc.join("app_main.c"))
            .arg(&blobs)
            .arg(tc.join("libchun-native.a"))
            .arg(tc.join("libsqlite3.a"))
            .arg(tc.join("libuv.a"))
            .arg(tc.join("libssl.a"))
            .arg(tc.join("libcrypto.a"))
            .arg(tc.join("libkernel.a"))
            .arg(tc.join("liblz4.a"))
            .arg(tc.join("libz.a"))
            .args(SYSLIBS);
    }
    let o = match cmd.output() {
        Ok(o) => o,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => fail(
            &format!("C compiler `{cc}` not found; `chun build` needs one to link the executable"),
            Some(if cfg!(target_os = "macos") {
                "install one with `xcode-select --install`, or set CC"
            } else {
                "install one (Debian/Ubuntu: `apt-get install gcc libc6-dev`), or set CC"
            }),
        ),
        Err(e) => fail(&format!("running `{cc}`: {e}"), None),
    };
    if !o.status.success() {
        eprint!("{}", String::from_utf8_lossy(&o.stderr));
        fail(&format!("linking with `{cc}` failed (output above)"), None);
    }
    // chun-vmg: the license material that must travel with the executable.
    let exe_name = out.file_name().unwrap().to_string_lossy().to_string();
    let notice_path = out.with_file_name(format!("{exe_name}.NOTICE"));
    write_if_changed(
        &notice_path,
        crate::notice::render(
            &exe_name,
            if STATIC_MUSL {
                &[crate::notice::MUSL]
            } else {
                &[]
            }, // chun-7ml
        )
        .as_bytes(),
    );
    let size = fs::metadata(&out).map(|m| m.len()).unwrap_or(0);
    let shown = out.strip_prefix(&cwd).unwrap_or(&out);
    let shown_notice = notice_path.strip_prefix(&cwd).unwrap_or(&notice_path);
    println!("Built {} ({:.1} MB)", shown.display(), size as f64 / 1e6);
    println!(
        "  ship {} with it (license notices)",
        shown_notice.display()
    );
    0
}

fn s(p: &Path) -> String {
    p.display().to_string()
}

fn mkdir(d: &Path) {
    fs::create_dir_all(d)
        .unwrap_or_else(|e| fail(&format!("cannot create {}: {e}", d.display()), None));
}

/// Writes the embedded toolchain to the cache (only files whose content
/// differs), keyed by chun + Chez version so upgrades never mix files.
/// chun-7ml: the compiler's own runtime library (libgcc, or compiler-rt for
/// clang). Static musl links need it for helpers such as 128-bit float ops.
fn compiler_runtime(cc: &str) -> PathBuf {
    let o = Command::new(cc).arg("-print-libgcc-file-name").output();
    let p = match o {
        Ok(o) => PathBuf::from(String::from_utf8_lossy(&o.stdout).trim()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => fail(
            &format!("C compiler `{cc}` not found; `chun build` needs one to link the executable"),
            Some(
                "install one (Debian/Ubuntu: `apt-get install gcc`, Alpine: `apk add gcc`), or set CC",
            ),
        ),
        Err(e) => fail(&format!("running `{cc}`: {e}"), None),
    };
    if !p.is_file() {
        fail(
            &format!(
                "`{cc} -print-libgcc-file-name` gave {}, which does not exist",
                p.display()
            ),
            Some(
                "chun links static executables with the compiler's runtime library; install gcc, or clang with compiler-rt",
            ),
        );
    }
    p
}

fn ensure_toolchain() -> PathBuf {
    let dir = project::cache_dir().join("toolchain").join(format!(
        "chun{}-chez{}-{}",
        env!("CARGO_PKG_VERSION"),
        chez::CHEZ_VERSION,
        chez::CHEZ_MACHINE
    ));
    mkdir(&dir);
    for (name, bytes) in TOOLCHAIN {
        if !bytes.is_empty() {
            // chun-7ml: the musl files are empty off musl
            write_if_changed(&dir.join(name), bytes);
        }
    }
    dir
}

pub(crate) fn write_if_changed(path: &Path, bytes: &[u8]) {
    if fs::read(path).is_ok_and(|cur| cur == bytes) {
        return;
    }
    // Write-then-rename so a concurrent chun never sees a partial file.
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    fs::write(&tmp, bytes)
        .and_then(|_| fs::rename(&tmp, path))
        .unwrap_or_else(|e| fail(&format!("cannot write {}: {e}", path.display()), None));
}

/// Assembly that embeds each file with .incbin. One directive per line: on
/// Apple arm64 `;` starts a comment (DECISIONS.md D1).
fn blobs_asm(blobs: &[(&str, PathBuf)]) -> String {
    let mut a = String::from(
        "/* generated by chun build */\n#ifdef __APPLE__\n#define SYM(x) _##x\n  .section __DATA,__const\n#else\n#define SYM(x) x\n  .section .rodata\n#endif\n",
    );
    for (sym, path) in blobs {
        let p = path
            .display()
            .to_string()
            .replace('\\', "\\\\")
            .replace('"', "\\\"");
        a += &format!(
            "  .globl SYM({sym})\n  .globl SYM({sym}_end)\n  .p2align 4\nSYM({sym}):\n  .incbin \"{p}\"\nSYM({sym}_end):\n  .byte 0\n"
        );
    }
    a += "#if defined(__linux__) && defined(__ELF__)\n  .section .note.GNU-stack,\"\",%progbits\n#endif\n";
    a
}
