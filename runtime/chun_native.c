/* Register the static runtime's native entry points with Chez. */
#include "scheme.h"
#include <sqlite3.h>
#include <openssl/evp.h>
#include <openssl/sha.h>
#include <openssl/err.h>
#include <openssl/ssl.h>
#include <openssl/x509v3.h>
#include "chun_uv.inc"
#include "chun_tls.inc"

static int authorize(void *unused, int action, const char *name,
                     const char *value, const char *db, const char *trigger) {
  /* A caller may inspect PRAGMA threads, but cannot enable worker threads. */
  if (action == SQLITE_PRAGMA && value && !sqlite3_stricmp(name, "threads"))
    return SQLITE_DENY;
  return SQLITE_OK;
}

static int chun_sqlite_open(const char *path, sqlite3 **db) {
  int status = sqlite3_open(path, db);
  if (status != SQLITE_OK)
    return status;
  sqlite3_limit(*db, SQLITE_LIMIT_WORKER_THREADS, 0);
  return sqlite3_set_authorizer(*db, authorize, 0);
}

static int chun_sqlite_bind_text(sqlite3_stmt *stmt, int index,
                                 const char *bytes, int size) {
  return sqlite3_bind_text(stmt, index, bytes, size, SQLITE_TRANSIENT);
}

static int chun_sqlite_bind_blob(sqlite3_stmt *stmt, int index,
                                 const void *bytes, int size) {
  return sqlite3_bind_blob(stmt, index, bytes, size, SQLITE_TRANSIENT);
}

void chun_register_native(void) {
#define REGISTER(name) Sforeign_symbol(#name, (void *)name)
  REGISTER(chun_sqlite_open);
  REGISTER(chun_sqlite_bind_text);
  REGISTER(chun_sqlite_bind_blob);
  REGISTER(sqlite3_bind_double);
  REGISTER(sqlite3_bind_int64);
  REGISTER(sqlite3_bind_null);
  REGISTER(sqlite3_bind_parameter_count);
  REGISTER(sqlite3_clear_bindings);
  REGISTER(sqlite3_close);
  REGISTER(sqlite3_column_blob);
  REGISTER(sqlite3_column_bytes);
  REGISTER(sqlite3_column_count);
  REGISTER(sqlite3_column_double);
  REGISTER(sqlite3_column_int64);
  REGISTER(sqlite3_column_name);
  REGISTER(sqlite3_column_text);
  REGISTER(sqlite3_column_type);
  REGISTER(sqlite3_errmsg);
  REGISTER(sqlite3_errstr);
  REGISTER(sqlite3_finalize);
  REGISTER(sqlite3_get_autocommit);
  REGISTER(sqlite3_prepare_v2);
  REGISTER(sqlite3_reset);
  REGISTER(sqlite3_step);
  REGISTER(chun_uv_listen);
  REGISTER(chun_uv_port);
  REGISTER(chun_uv_next);
  REGISTER(chun_uv_kind);
  REGISTER(chun_uv_count);
  REGISTER(chun_uv_status);
  REGISTER(chun_uv_stream);
  REGISTER(chun_uv_bytes);
  REGISTER(chun_uv_event_free);
  REGISTER(chun_uv_reap);
  REGISTER(chun_uv_read);
  REGISTER(chun_uv_write);
  REGISTER(chun_uv_close);
  REGISTER(chun_uv_connect);
  REGISTER(chun_uv_timer_start);
  REGISTER(chun_uv_timer_close);
  REGISTER(uv_strerror);
  REGISTER(uv_err_name);
  REGISTER(chun_tls_client);
  REGISTER(chun_tls_server);
  REGISTER(chun_tls_error);
  REGISTER(chun_uv_tls_client);
  REGISTER(SSL_CTX_free);
  REGISTER(SHA1);
  REGISTER(EVP_EncodeBlock);
#undef REGISTER
}
