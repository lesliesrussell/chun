<!-- chun-vmg -->
# Chez Scheme license material (vendored)

chun embeds the Chez Scheme 10.4.1 runtime (boot files and kernel). These files
are its license texts, copied verbatim, so chun can reproduce them exactly in
every NOTICE it writes:

| File | Source in csv10.4.1 | Covers |
|---|---|---|
| `LICENSE` | `LICENSE` | Chez Scheme, Apache License 2.0 |
| `NOTICE` | `NOTICE` | Chez Scheme attribution notice (Apache 2.0 §4(d)) |
| `LICENSE.lz4` | `lz4/lib/LICENSE` | LZ4 library (BSD 2-Clause), linked into the kernel |
| `LICENSE.zlib` | `zlib/LICENSE` | zlib, linked into the kernel |
| `LICENSE.nanopass` | `nanopass/Copyright` | Nanopass framework (MIT), used to build the compiler |
| `LICENSE.unicode` | https://www.unicode.org/license.txt | Unicode data compiled into the boot files |
