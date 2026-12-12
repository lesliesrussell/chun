/* chun-giv */
#include <stdio.h>
#include <string.h>
#include "scheme.h"

#define BLOB(n) extern const unsigned char n[], n##_end[];
BLOB(chun_petite) BLOB(chun_scheme) BLOB(chun_launcher) BLOB(chun_app)

static const char *exe_name = "app";

static ptr chun_app_bytes(void) {
  iptr n = chun_app_end - chun_app;
  ptr bv = Smake_bytevector(n, 0);
  memcpy(Sbytevector_data(bv), chun_app, n);
  return bv;
}
static const char *chun_app_name(void) { return exe_name; }

/* Runs once the heap exists, before boot code (the launcher) executes. */
static void register_symbols(void) {
  Sforeign_symbol("chun_app_bytes", (void *)chun_app_bytes);
  Sforeign_symbol("chun_app_name", (void *)chun_app_name);
}

int main(int argc, const char *argv[]) {
  exe_name = argv[0];
  Sscheme_init(NULL);
  Sregister_boot_file_bytes("petite", (void *)chun_petite, chun_petite_end - chun_petite);
  Sregister_boot_file_bytes("scheme", (void *)chun_scheme, chun_scheme_end - chun_scheme);
  Sregister_boot_file_bytes("launcher", (void *)chun_launcher, chun_launcher_end - chun_launcher);
  Sbuild_heap(NULL, register_symbols);
  int status = Sscheme_start(argc, argv);
  Sscheme_deinit();
  return status;
}
