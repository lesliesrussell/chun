# chun — decision log

Each entry records a non-obvious choice, the alternatives rejected, and any open
question. Newest entries at the bottom of each section. Status tags:
**[decided]**, **[open — needs owner]**, **[assumption — unverified]**.

---

## D1. Spike first: single-binary embedding is feasible [decided]

**Result: proven on macOS arm64 (Chez 10.4.1).** Linux result: see D3.

Mechanism (all public Chez C API, `scheme.h`):

1. App is compiled with `compile-program` (with `generate-wpo-files #t`,
   `compile-imported-libraries #t`), then `compile-whole-program` into one `.so`.
   `compile-whole-program` returning a non-empty list is treated as a hard error
   (some library could not be whole-program compiled).
2. A tiny generic *launcher* is compiled into a boot file
   (`make-boot-file "launcher.boot" '("scheme" "petite") "launcher.so"`). Loading
   it sets `scheme-start`, `suppress-greeting`, `reset-handler` (exit 70 on an
   uncaught error instead of dropping into a REPL) and the keyboard-interrupt
   handler (exit 130).
3. `petite.boot`, `scheme.boot`, `launcher.boot` and `app.so` are linked into the
   executable with assembler `.incbin` (read-only section).
4. `main.c` calls `Sregister_boot_file_bytes` for the three boot files,
   `Sbuild_heap(NULL, register_symbols)`, then `Sscheme_start`. The launcher
   fetches the app bytes through a foreign symbol (`chun_app_bytes`, which
   returns a fresh bytevector) and runs it with `load-compiled-from-port`.
5. Linked against `libkernel.a`, `liblz4.a` and `libz.a` from the Chez install.

Verified (`spike/test-macos.sh`): a copy of the binary in a temp dir, with an
empty environment, under `sandbox-exec` denying every read below
`/opt/homebrew` and `/usr/local` (the sandbox is checked to really block `chez`),
prints the right output, passes exit codes through (`(exit 7)` gives 7) and turns
an uncaught error into exit 70 with Chez's normal message on stderr. `otool -L`
shows only `/usr/lib` system libraries (libSystem, libiconv, libncurses). The
binary is 4.0 MB with both boot files.

Pitfalls found (worth keeping):
- `Sforeign_symbol` **segfaults** if called before `Sbuild_heap`. Register symbols
  in `Sbuild_heap`'s second argument (custom init: heap exists, boot code has
  not run yet).
- On Apple arm64 assembler `;` starts a comment, so a one-line multi-statement
  `.incbin` macro silently assembles to nothing. Generate one directive per line.
- Boot bytes may live in a read-only section; Chez does not write to them.

Rejected alternatives:
- *Appending the payload to the end of the executable and reading
  `argv[0]`/`/proc/self/exe`*: breaks macOS code signatures, and finding the
  executable path portably is fragile.
- *A generated C array (`unsigned char x[] = {...}`)*: works, but multi-MB array
  literals are slow to compile. `.incbin` is instant. `#embed` is not yet
  reliable across the C compilers we target.
- *Putting `app.so` directly inside the app boot file*: the program would run
  during `Sbuild_heap`, before `command-line` is set and before error handlers
  are installed.

## D3. Linux and the Chez build we embed [decided]

**Proven on Linux arm64** (`spike/test-linux.sh`): built in a Debian trixie
container, the binary runs in a bare `debian:trixie-slim` (no `cc`, no
`scheme`) and depends only on `libc` and `libm`.

- Debian packages only Chez 10.0.0, and Homebrew has 10.4.1. **chun pins one
  Chez version (10.4.1) built from the upstream release tarball**, so the
  embedded runtime is identical everywhere. Linux builds use
  `./configure --disable-x11 --disable-curses`, so the kernel needs no
  ncurses/tinfo (often missing from minimal images). The cost: no expression
  editor in a Linux REPL. The macOS build uses Homebrew's 10.4.1, which links
  the system `libncurses` that every Mac has.
- Executables are dynamically linked against glibc. They run on systems with the
  same or newer glibc than the build machine. Fully static (musl) output is
  possible later; it is not needed for v1. **[open]** Do you want musl-static
  outputs for "runs on any Linux"?

## D2. CLI language: Rust [decided]

Chose **Rust** over Zig.
- Stability: Rust 1.x has strong backward-compatibility guarantees. Zig is
  pre-1.0 (0.16 here) and breaks the language and std between releases. The
  brief asks for boring, durable choices.
- Ecosystem for the boring parts: TOML parsing, JSON output, SHA-256 and HTTP are
  mature, audited crates.
- `include_bytes!` and `build.rs` make embedding the Chez runtime and linking
  `libkernel.a` straightforward.
- No Node dependency anywhere.

Zig's real advantage, which we are giving up: `zig cc` is a bundled C
toolchain plus cross-compiler, so `chun build` could have needed **no** system C
compiler and could cross-compile. The brief's "done" criterion already assumes a
C toolchain, so this was not decisive. Revisit if a no-C-toolchain build becomes
a goal (Rust chun could still shell out to `zig cc` if present).

## D4. Licensing of the bundled runtime [open — needs owner]

chun embeds the Chez runtime (boot files, kernel) in `chun` itself and in every
executable `chun build` produces. Facts gathered, **not legal advice**:
- Chez Scheme: Apache License 2.0 (`LICENSE`, `NOTICE` in the install). Apache
  2.0 allows redistribution in binary form, provided the license and the NOTICE
  file go with it.
- The Chez NOTICE lists bundled third-party code: zlib (zlib license), LZ4
  (BSD-2), Unicode data files (Unicode license), Nanopass (MIT), and others.
- Open question: does a `chun build` output need to carry the NOTICE text (for
  example embedded and printable via a flag), or is a NOTICE beside it enough?
  Who is responsible: chun or the app author?

**Per the brief, no binaries are shipped or published until this is resolved.**
