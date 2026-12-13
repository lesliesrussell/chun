// chun-vmg
//! The NOTICE written beside every `chun build` output. It is self-contained:
//! shipping the executable together with this one file satisfies the license
//! conditions of everything chun put into it.

const CHEZ_NOTICE: &str = include_str!("../third_party/chez-scheme/NOTICE");
const APACHE_2: &str = include_str!("../third_party/chez-scheme/LICENSE");
const LZ4: &str = include_str!("../third_party/chez-scheme/LICENSE.lz4");
const ZLIB: &str = include_str!("../third_party/chez-scheme/LICENSE.zlib");
const NANOPASS: &str = include_str!("../third_party/chez-scheme/LICENSE.nanopass");
const UNICODE: &str = include_str!("../third_party/chez-scheme/LICENSE.unicode");
const LIBUV: &str = include_str!("../third_party/libuv/LICENSE");
const LIBUV_EXTRA: &str = include_str!("../third_party/libuv/LICENSE-extra");
const OPENSSL: &str = include_str!("../third_party/openssl/LICENSE");
const CA_BUNDLE_LICENSE: &str = include_str!("../third_party/ca-certificates/LICENSE");
const CA_BUNDLE: &str = include_str!("../third_party/ca-certificates/ca-bundle.pem");
const CA_BUNDLE_SOURCE: &str = include_str!("../third_party/ca-certificates/README");

/// An extra statically linked component (e.g. musl libc on Linux).
pub struct Extra {
    pub summary: &'static str,
    pub title: &'static str,
    pub license: &'static str,
}

// chun-7ml: Linux (musl) builds link musl's C library statically.
pub const MUSL: Extra = Extra {
    summary: "The musl C library (MIT), linked in statically so the executable runs on any Linux distribution.",
    title: "musl C library (MIT)",
    license: include_str!("../third_party/musl/COPYRIGHT"),
};

pub fn render(exe_name: &str, extras: &[Extra]) -> String {
    let rule = "=".repeat(76);
    let mut s = format!(
        "NOTICE for `{exe_name}`\n{rule}\n\
Written by chun {ver} when `{exe_name}` was built.\n\
KEEP THIS FILE WITH THE EXECUTABLE.\n\n",
        ver = env!("CARGO_PKG_VERSION"),
    );
    s += r#"WHAT IS INSIDE THE EXECUTABLE

  * Your application code. Your own license applies; chun puts no conditions
    on it, and you may license it however you like (including proprietary).
  * The Chez Scheme 10.4.1 runtime (and its compiler unless built with
    --petite), under the Apache License 2.0.
  * LZ4 (BSD 2-Clause) and zlib (zlib license), compiled into that runtime.
  * Code generated with Nanopass (MIT) and Unicode data (Unicode License v3).
  * SQLite (public domain, https://sqlite.org/copyright.html), linked statically.
  * libuv (MIT, with additional notices for bundled code), linked statically.
  * OpenSSL (Apache 2.0), linked statically.
  * Mozilla CA certificate bundle (MPL 2.0), embedded for TLS trust.
"#;
    for e in extras {
        s += &format!("  * {}\n", e.summary);
    }
    s += r#"
WHAT YOU MUST DO WHEN YOU GIVE THE EXECUTABLE TO ANYONE ELSE
(A plain-language summary of the licenses in parts B and C. It is not legal
advice; the license texts are what bind you.)

  1. Give recipients the licenses. Shipping this file next to the executable
     does that: it contains every full license text.
  2. Keep the Chez Scheme attribution notice (part A). Shipping this file is
     enough; you may also show it in your documentation or an "about" or
     "--licenses" screen.
  3. The BSD, MIT and Unicode licenses ask that their copyright and permission
     notices appear in your documentation. They are in part C; shipping this
     file does that.
  4. Do not use the names Chez Scheme or Cisco, or the names of the authors
     of these components, to endorse or promote your product (Apache 2.0
     section 6; BSD license).
  5. If you modify the Chez Scheme runtime itself (chun does not), mark the
     files you changed (Apache 2.0 section 4(b)).
  6. The software comes with no warranty (Apache 2.0 sections 7 and 8, and
     the disclaimers in part C).

If you rename the executable, keep this file with it under any name.

"#;
    s += &format!("{rule}\nA. CHEZ SCHEME NOTICE (verbatim)\n{rule}\n\n{CHEZ_NOTICE}\n");
    s += &format!("{rule}\nB. APACHE LICENSE 2.0 (Chez Scheme)\n{rule}\n\n{APACHE_2}\n");
    s += &format!("{rule}\nC. THIRD-PARTY LICENSES\n{rule}\n\n");
    let mut parts: Vec<(&str, &str)> = vec![
        ("LZ4 library (BSD 2-Clause)", LZ4),
        ("zlib", ZLIB),
        ("Nanopass framework (MIT)", NANOPASS),
        ("Unicode data (Unicode License v3)", UNICODE),
        ("libuv (MIT)", LIBUV),
        ("libuv additional notices", LIBUV_EXTRA),
        ("OpenSSL (Apache 2.0)", OPENSSL),
        ("Mozilla CA bundle provenance", CA_BUNDLE_SOURCE),
        ("Mozilla Public License 2.0", CA_BUNDLE_LICENSE),
        ("Mozilla CA bundle source", CA_BUNDLE),
    ];
    for e in extras {
        parts.push((e.title, e.license));
    }
    for (title, text) in parts {
        s += &format!("--- {title} ---\n\n{}\n\n", text.trim_end());
    }
    s
}
