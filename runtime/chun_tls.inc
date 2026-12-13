/* TLS uses OpenSSL memory BIOs. Only libuv touches the sockets. */
#include <limits.h>

static const unsigned char *ca_bundle;
static size_t ca_size;

void chun_set_ca_bundle(const unsigned char *bytes, size_t size) {
  ca_bundle = bytes;
  ca_size = size;
  OPENSSL_init_ssl(OPENSSL_INIT_NO_LOAD_CONFIG, 0);
}

static const char *chun_tls_error(void) {
  const char *reason = ERR_reason_error_string(ERR_peek_last_error());
  return reason ? reason : "could not configure TLS context";
}

static int add_embedded_roots(SSL_CTX *context) {
  if (!ca_bundle || !ca_size || ca_size > INT_MAX)
    return 0;
  BIO *bio = BIO_new_mem_buf(ca_bundle, (int)ca_size);
  if (!bio)
    return 0;
  STACK_OF(X509_INFO) *certs = PEM_X509_INFO_read_bio(bio, 0, 0, 0);
  BIO_free(bio);
  if (!certs)
    return 0;
  X509_STORE *store = SSL_CTX_get_cert_store(context);
  int count = 0;
  for (int i = 0; i < sk_X509_INFO_num(certs); i++) {
    X509_INFO *info = sk_X509_INFO_value(certs, i);
    if (info->x509 && X509_STORE_add_cert(store, info->x509))
      count++;
  }
  sk_X509_INFO_pop_free(certs, X509_INFO_free);
  ERR_clear_error();
  return count > 0;
}

static SSL_CTX *new_context(const SSL_METHOD *method) {
  ERR_clear_error();
  SSL_CTX *context = SSL_CTX_new(method);
  if (context && !SSL_CTX_set_min_proto_version(context, TLS1_2_VERSION)) {
    SSL_CTX_free(context);
    return 0;
  }
  if (context)
    SSL_CTX_set_options(context, SSL_OP_NO_RENEGOTIATION);
  return context;
}

static SSL_CTX *chun_tls_client(const char *ca_file) {
  SSL_CTX *context = new_context(TLS_client_method());
  if (!context)
    return 0;
  SSL_CTX_set_verify(context, SSL_VERIFY_PEER, 0);
  int ok = *ca_file ? SSL_CTX_load_verify_file(context, ca_file) : add_embedded_roots(context);
  if (!ok) {
    SSL_CTX_free(context);
    return 0;
  }
  return context;
}

static int no_password(char *buffer, int size, int writing, void *data) {
  return 0;
}

static SSL_CTX *chun_tls_server(const char *cert, const char *key) {
  SSL_CTX *context = new_context(TLS_server_method());
  if (!context)
    return 0;
  SSL_CTX_set_default_passwd_cb(context, no_password);
  if (!SSL_CTX_use_certificate_chain_file(context, cert) ||
      !SSL_CTX_use_PrivateKey_file(context, key, SSL_FILETYPE_PEM) ||
      !SSL_CTX_check_private_key(context)) {
    SSL_CTX_free(context);
    return 0;
  }
  return context;
}

static void free_handshake_timer(uv_handle_t *handle) { free(handle); }

static void stop_handshake_timer(struct chun_socket *socket) {
  if (socket->handshake_timer) {
    uv_close((uv_handle_t *)socket->handshake_timer, free_handshake_timer);
    socket->handshake_timer = 0;
  }
}

static void on_handshake_timeout(uv_timer_t *timer) {
  close_socket(timer->data);
}

static int start_handshake_timer(struct chun_socket *socket) {
  uv_timer_t *timer = malloc(sizeof(*timer));
  if (!timer)
    return UV_ENOMEM;
  int status = uv_timer_init(uv_default_loop(), timer);
  if (status < 0) {
    free(timer);
    return status;
  }
  socket->handshake_timer = timer;
  timer->data = socket;
  return uv_timer_start(timer, on_handshake_timeout, 10000, 0);
}

static int tls_attach(struct chun_socket *socket, SSL_CTX *context,
                      const char *host, int ready_event) {
  ERR_clear_error();
  SSL *tls = SSL_new(context);
  BIO *incoming = BIO_new(BIO_s_mem());
  BIO *outgoing = BIO_new(BIO_s_mem());
  if (!tls || !incoming || !outgoing) {
    SSL_free(tls);
    BIO_free(incoming);
    BIO_free(outgoing);
    return UV_ENOMEM;
  }
  SSL_set_bio(tls, incoming, outgoing);
  if (host) {
    X509_VERIFY_PARAM *verify = SSL_get0_param(tls);
    X509_VERIFY_PARAM_set_hostflags(verify, X509_CHECK_FLAG_NO_PARTIAL_WILDCARDS);
    struct sockaddr_in v4;
    struct sockaddr_in6 v6;
    int numeric = uv_ip4_addr(host, 0, &v4) == 0 || uv_ip6_addr(host, 0, &v6) == 0;
    int ok = numeric ? X509_VERIFY_PARAM_set1_ip_asc(verify, host)
                     : SSL_set1_host(tls, host) && SSL_set_tlsext_host_name(tls, host);
    if (!ok) {
      SSL_free(tls);
      return UV_EPROTO;
    }
    SSL_set_connect_state(tls);
  } else {
    SSL_set_accept_state(tls);
  }
  socket->tls = tls;
  socket->tls_kind = ready_event;
  return host ? 0 : start_handshake_timer(socket);
}

static int chun_uv_tls_client(struct chun_socket *socket, SSL_CTX *context,
                              const char *host) {
  return tls_attach(socket, context, host, CHUN_CONNECT);
}

static void tls_fail(struct chun_socket *socket, int status) {
  int kind = socket->tls_ready ? CHUN_END : socket->tls_kind;
  if (kind != CHUN_ACCEPT) {
    long verify = SSL_get_verify_result(socket->tls);
    const char *message = verify == X509_V_OK
      ? chun_tls_error() : X509_verify_cert_error_string(verify);
    char *copy = strdup(message);
    enqueue(socket, kind, status, copy, copy ? (int)strlen(copy) : 0);
  }
  close_socket(socket);
}

static void tls_receive(struct chun_socket *socket, const char *bytes, int count) {
  if (count < 0 && count != UV_EOF) {
    tls_fail(socket, count);
    return;
  }
  BIO *incoming = SSL_get_rbio(socket->tls);
  if (count == UV_EOF)
    BIO_set_mem_eof_return(incoming, 0);
  else if (BIO_write(incoming, bytes, count) != count) {
    tls_fail(socket, UV_EPROTO);
    return;
  }
  tls_pump(socket);
}

static int tls_write(struct chun_socket *socket, const char *bytes, int count) {
  if (socket->tls_closing || socket->plaintext)
    return UV_EBUSY;
  socket->plaintext = malloc(count);
  if (!socket->plaintext)
    return UV_ENOMEM;
  memcpy(socket->plaintext, bytes, count);
  socket->plain_size = count;
  socket->plain_offset = 0;
  tls_pump(socket);
  return 0;
}

static void tls_pump(struct chun_socket *socket) {
  if (uv_is_closing((uv_handle_t *)&socket->tcp))
    return;
  SSL *tls = socket->tls;
  BIO *outgoing = SSL_get_wbio(tls);
  int need_read = 0;
  if (!socket->tls_ready) {
    ERR_clear_error();
    int result = SSL_do_handshake(tls);
    if (result == 1) {
      socket->tls_ready = 1;
      stop_handshake_timer(socket);
      enqueue(socket, socket->tls_kind, 0, 0, 0);
    } else {
      int failure = SSL_get_error(tls, result);
      if (failure != SSL_ERROR_WANT_READ && failure != SSL_ERROR_WANT_WRITE) {
        tls_fail(socket, UV_EPROTO);
        return;
      }
      need_read = failure == SSL_ERROR_WANT_READ;
    }
  } else if (!socket->tls_closing) {
    if (socket->plaintext && !socket->outgoing && !BIO_ctrl_pending(outgoing)) {
      int left = socket->plain_size - socket->plain_offset;
      if (!left) {
        free(socket->plaintext);
        socket->plaintext = 0;
        enqueue(socket, CHUN_WRITE, 0, 0, 0);
      } else {
        int size = left < 16384 ? left : 16384;
        ERR_clear_error();
        int result = SSL_write(tls, socket->plaintext + socket->plain_offset, size);
        if (result > 0) {
          socket->plain_offset += result;
        } else {
          int failure = SSL_get_error(tls, result);
          if (failure != SSL_ERROR_WANT_READ && failure != SSL_ERROR_WANT_WRITE) {
            tls_fail(socket, UV_EPROTO);
            return;
          }
          need_read = failure == SSL_ERROR_WANT_READ;
        }
      }
    }
    if (socket->tls_reading) {
      char *plain = malloc(16384);
      if (!plain) {
        tls_fail(socket, UV_ENOMEM);
        return;
      }
      ERR_clear_error();
      int count = SSL_read(tls, plain, 16384);
      if (count > 0) {
        socket->tls_reading = 0;
        enqueue(socket, CHUN_READ, 0, plain, count);
      } else {
        int failure = SSL_get_error(tls, count);
        free(plain);
        if (failure == SSL_ERROR_ZERO_RETURN) {
          socket->tls_reading = 0;
          enqueue(socket, CHUN_END, UV_EOF, 0, 0);
        } else if (failure == SSL_ERROR_WANT_READ) {
          need_read = 1;
        } else if (failure != SSL_ERROR_WANT_WRITE) {
          tls_fail(socket, UV_EPROTO);
          return;
        }
      }
    }
  }
  if (!socket->outgoing && BIO_ctrl_pending(outgoing)) {
    char record[16384];
    int count = BIO_read(outgoing, record, sizeof(record));
    if (count <= 0 || tcp_write(socket, record, count) < 0) {
      tls_fail(socket, UV_EPROTO);
      return;
    }
  }
  if (socket->tls_closing && !socket->outgoing)
    close_socket(socket);
  else if (need_read) {
    int status = tcp_read(socket);
    if (status < 0 && status != UV_EALREADY)
      tls_fail(socket, status);
  }
}
