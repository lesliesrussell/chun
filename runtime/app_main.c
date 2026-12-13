/* chun-il6
 * main() for executables produced by `chun build`. Generated programs link
 * this with blobs.S (the embedded boot files and app) and the Chez kernel.
 */
/* chun-7ml: no system headers (scheme.h includes none either), so on Linux
 * this compiles with any distro's cc and links against the musl libc.a that
 * chun ships, giving a fully static executable. */
#include "scheme.h"

#define BLOB(n) extern const unsigned char n[], n##_end[];
BLOB(chun_petite)
#ifndef CHUN_PETITE /* chun-05e: --petite builds embed no compiler */
BLOB(chun_scheme)
#endif
BLOB(chun_launcher)
BLOB(chun_app)
BLOB(chun_ca)

static const char *exe_name = "app";

static ptr chun_app_bytes(void) {
  iptr n = chun_app_end - chun_app;
  ptr bv = Smake_bytevector(n, 0);
  __builtin_memcpy(Sbytevector_data(bv), chun_app, n);
  return bv;
}

static const char *chun_app_name(void) { return exe_name; }

extern void chun_register_native(void);
extern void chun_set_ca_bundle(const unsigned char *, uptr);

/* Runs once the heap exists, before boot code. Sforeign_symbol crashes if
 * called before Sbuild_heap (DECISIONS.md D1). */
static void register_symbols(void) {
  Sforeign_symbol("chun_app_bytes", (void *)chun_app_bytes);
  Sforeign_symbol("chun_app_name", (void *)chun_app_name);
  chun_register_native();
}

static void reg(const char *name, const unsigned char *start, const unsigned char *end) {
  /* Chez only reads boot bytes; the cast drops const for the API. */
  Sregister_boot_file_bytes(name, (void *)start, (iptr)(end - start));
}

int main(int argc, const char *argv[]) {
  exe_name = argv[0];
  chun_set_ca_bundle(chun_ca, (uptr)(chun_ca_end - chun_ca));
  Sscheme_init((void (*)(void))0);
  reg("petite", chun_petite, chun_petite_end);
#ifndef CHUN_PETITE
  reg("scheme", chun_scheme, chun_scheme_end);
#endif
  reg("launcher", chun_launcher, chun_launcher_end);
  Sbuild_heap((const char *)0, register_symbols);
  int status = Sscheme_start(argc, argv);
  Sscheme_deinit();
  return status;
}
