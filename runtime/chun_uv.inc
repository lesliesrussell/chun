/* Translate libuv callbacks into events that Scheme can dispatch after uv_run
 * returns. Each TCP handle has at most one pending read and one pending write. */
#include <stdlib.h>
#include <string.h>
#include <uv.h>

enum {
  CHUN_ACCEPT = 1, CHUN_READ, CHUN_END, CHUN_WRITE, CHUN_CLOSE,
  CHUN_CONNECT, CHUN_TIMEOUT
};

struct chun_event {
  struct chun_event *next;
  void *stream;
  char *bytes;
  int kind, count, status;
};

struct chun_socket {
  uv_tcp_t tcp;
  uv_write_t write;
  uv_connect_t connect;
  uv_getaddrinfo_t resolve;
  int resolving, closed;
  char *outgoing;
  SSL_CTX *server;
  SSL *tls;
  uv_timer_t *handshake_timer;
  char *plaintext;
  int plain_size, plain_offset;
  int tls_ready, tls_kind, tls_reading, tls_closing;
};

static struct chun_event *first_event, *last_event;
static int tls_attach(struct chun_socket *, SSL_CTX *, const char *, int);
static void tls_pump(struct chun_socket *);
static void tls_receive(struct chun_socket *, const char *, int);
static int tls_write(struct chun_socket *, const char *, int);
static int tcp_read(struct chun_socket *);
static void stop_handshake_timer(struct chun_socket *);

static void enqueue(void *stream, int kind, int status, char *bytes, int count) {
  struct chun_event *event = malloc(sizeof(*event));
  if (!event)
    abort();
  *event = (struct chun_event){0, stream, bytes, kind, count, status};
  if (last_event)
    last_event->next = event;
  else
    first_event = event;
  last_event = event;
}

static struct chun_event *chun_uv_next(void) {
  uv_loop_t *loop = uv_default_loop();
  while (!first_event && uv_loop_alive(loop))
    uv_run(loop, UV_RUN_ONCE);
  struct chun_event *event = first_event;
  if (event) {
    first_event = event->next;
    if (!first_event)
      last_event = 0;
  }
  return event;
}

static void chun_uv_event_free(struct chun_event *event) {
  free(event->bytes);
  free(event);
}

static void chun_uv_reap(void *handle) { free(handle); }

static int chun_uv_kind(struct chun_event *event) { return event->kind; }
static int chun_uv_count(struct chun_event *event) { return event->count; }
static int chun_uv_status(struct chun_event *event) { return event->status; }
static void *chun_uv_stream(struct chun_event *event) { return event->stream; }
static void *chun_uv_bytes(struct chun_event *event) { return event->bytes; }

static void on_close(uv_handle_t *handle) {
  struct chun_socket *socket = handle->data;
  stop_handshake_timer(socket);
  SSL_free(socket->tls);
  SSL_CTX_free(socket->server);
  free(socket->plaintext);
  socket->tls = 0;
  socket->closed = 1;
  if (!socket->resolving)
    enqueue(socket, CHUN_CLOSE, 0, 0, 0);
}

static void close_socket(struct chun_socket *socket) {
  uv_handle_t *handle = (uv_handle_t *)&socket->tcp;
  if (!uv_is_closing(handle)) {
    if (socket->resolving)
      uv_cancel((uv_req_t *)&socket->resolve);
    uv_close(handle, on_close);
  }
}

static void chun_uv_close(struct chun_socket *socket) {
  if (socket->tls && socket->tls_ready && !socket->outgoing &&
      !socket->plaintext && !socket->tls_closing &&
      !uv_is_closing((uv_handle_t *)&socket->tcp)) {
    socket->tls_closing = 1;
    uv_read_stop((uv_stream_t *)&socket->tcp);
    ERR_clear_error();
    SSL_shutdown(socket->tls);
    tls_pump(socket);
  } else {
    close_socket(socket);
  }
}

static int new_socket(struct chun_socket **slot) {
  struct chun_socket *socket = calloc(1, sizeof(*socket));
  if (!socket)
    return UV_ENOMEM;
  int status = uv_tcp_init(uv_default_loop(), &socket->tcp);
  if (status < 0) {
    free(socket);
    return status;
  }
  socket->tcp.data = socket;
  socket->write.data = socket;
  *slot = socket;
  return 0;
}

static void on_connection(uv_stream_t *listener, int status) {
  if (status < 0)
    return;
  struct chun_socket *socket;
  if (new_socket(&socket) < 0)
    abort();
  status = uv_accept(listener, (uv_stream_t *)&socket->tcp);
  struct chun_socket *server = listener->data;
  if (status < 0) {
    close_socket(socket);
  } else if (server->server) {
    if (tls_attach(socket, server->server, 0, CHUN_ACCEPT) < 0)
      close_socket(socket);
    else
      tls_pump(socket);
  } else {
    enqueue(socket, CHUN_ACCEPT, 0, 0, 0);
  }
}

static int chun_uv_listen(const char *host, int port, SSL_CTX *server,
                          struct chun_socket **slot) {
  struct sockaddr_storage address;
  int status = uv_ip4_addr(host, port, (struct sockaddr_in *)&address);
  if (status < 0)
    status = uv_ip6_addr(host, port, (struct sockaddr_in6 *)&address);
  if (status < 0)
    return status;
  struct chun_socket *socket;
  status = new_socket(&socket);
  if (status < 0)
    return status;
  status = uv_tcp_bind(&socket->tcp, (struct sockaddr *)&address, 0);
  if (status == 0)
    status = uv_listen((uv_stream_t *)&socket->tcp, 128, on_connection);
  if (status < 0)
    chun_uv_close(socket);
  else {
    if (server) {
      SSL_CTX_up_ref(server);
      socket->server = server;
    }
    *slot = socket;
  }
  return status;
}

static int chun_uv_port(struct chun_socket *socket) {
  struct sockaddr_storage address;
  int length = sizeof(address);
  int status = uv_tcp_getsockname(&socket->tcp, (struct sockaddr *)&address, &length);
  if (status < 0)
    return status;
  if (address.ss_family == AF_INET6)
    return ntohs(((struct sockaddr_in6 *)&address)->sin6_port);
  return ntohs(((struct sockaddr_in *)&address)->sin_port);
}

static void allocate_read(uv_handle_t *handle, size_t suggested, uv_buf_t *buf) {
  size_t size = suggested < 16384 ? suggested : 16384;
  buf->base = malloc(size);
  buf->len = buf->base ? size : 0;
}

static void on_read(uv_stream_t *stream, ssize_t count, const uv_buf_t *buf) {
  if (count != 0)
    uv_read_stop(stream);
  struct chun_socket *socket = stream->data;
  if (socket->tls) {
    if (count != 0)
      tls_receive(socket, buf->base, (int)count);
    free(buf->base);
  } else if (count > 0) {
    enqueue(stream->data, CHUN_READ, 0, buf->base, (int)count);
  } else {
    free(buf->base);
    if (count < 0)
      enqueue(stream->data, CHUN_END, (int)count, 0, 0);
  }
}

static int tcp_read(struct chun_socket *socket) {
  return uv_read_start((uv_stream_t *)&socket->tcp, allocate_read, on_read);
}

static int chun_uv_read(struct chun_socket *socket) {
  if (!socket->tls)
    return tcp_read(socket);
  socket->tls_reading = 1;
  tls_pump(socket);
  return 0;
}

static void on_write(uv_write_t *request, int status) {
  struct chun_socket *socket = request->data;
  free(socket->outgoing);
  socket->outgoing = 0;
  if (!socket->tls)
    enqueue(socket, CHUN_WRITE, status, 0, 0);
  else if (status < 0)
    close_socket(socket);
  else
    tls_pump(socket);
}

static int tcp_write(struct chun_socket *socket, const char *bytes, int count) {
  if (socket->outgoing)
    return UV_EBUSY;
  char *outgoing = malloc(count);
  if (!outgoing)
    return UV_ENOMEM;
  memcpy(outgoing, bytes, count);
  uv_buf_t buffer = uv_buf_init(outgoing, count);
  socket->outgoing = outgoing;
  int status = uv_write(&socket->write, (uv_stream_t *)&socket->tcp,
                        &buffer, 1, on_write);
  if (status < 0) {
    free(outgoing);
    socket->outgoing = 0;
  }
  return status;
}

static int chun_uv_write(struct chun_socket *socket, const char *bytes, int count) {
  return socket->tls ? tls_write(socket, bytes, count) : tcp_write(socket, bytes, count);
}

static void on_connect(uv_connect_t *request, int status) {
  struct chun_socket *socket = request->data;
  if (socket->tls && status == 0)
    tls_pump(socket);
  else
    enqueue(socket, CHUN_CONNECT, status, 0, 0);
}

static void on_resolved(uv_getaddrinfo_t *request, int status, struct addrinfo *results) {
  struct chun_socket *socket = request->data;
  socket->resolving = 0;
  if (uv_is_closing((uv_handle_t *)&socket->tcp)) {
    if (socket->closed)
      enqueue(socket, CHUN_CLOSE, 0, 0, 0);
  } else {
    if (!status) {
      struct addrinfo *address = results;
      for (struct addrinfo *candidate = results; candidate; candidate = candidate->ai_next) {
        if (candidate->ai_family == AF_INET) {
          address = candidate;
          break;
        }
      }
      status = address ? uv_tcp_connect(&socket->connect, &socket->tcp,
                                        address->ai_addr, on_connect) : UV_EAI_NONAME;
    }
    if (status < 0)
      enqueue(socket, CHUN_CONNECT, status, 0, 0);
  }
  if (results)
    uv_freeaddrinfo(results);
}

static int chun_uv_connect(const char *host, const char *service, struct chun_socket **slot) {
  struct chun_socket *socket;
  int status = new_socket(&socket);
  if (status < 0)
    return status;
  struct addrinfo hints = {0};
  hints.ai_family = AF_UNSPEC;
  hints.ai_socktype = SOCK_STREAM;
  hints.ai_flags = AI_NUMERICSERV;
  socket->connect.data = socket;
  socket->resolve.data = socket;
  status = uv_getaddrinfo(uv_default_loop(), &socket->resolve, on_resolved,
                          host, service, &hints);
  if (status < 0)
    enqueue(socket, CHUN_CONNECT, status, 0, 0);
  else
    socket->resolving = 1;
  *slot = socket;
  return 0;
}

static void on_timer_close(uv_handle_t *handle) {
  enqueue(handle, CHUN_CLOSE, 0, 0, 0);
}

static void chun_uv_timer_close(uv_timer_t *timer) {
  if (!uv_is_closing((uv_handle_t *)timer))
    uv_close((uv_handle_t *)timer, on_timer_close);
}

static void on_timeout(uv_timer_t *timer) {
  enqueue(timer, CHUN_TIMEOUT, 0, 0, 0);
  chun_uv_timer_close(timer);
}

static int chun_uv_timer_start(uint64_t delay, uv_timer_t **slot) {
  uv_timer_t *timer = malloc(sizeof(*timer));
  if (!timer)
    return UV_ENOMEM;
  int status = uv_timer_init(uv_default_loop(), timer);
  if (status < 0) {
    free(timer);
    return status;
  }
  status = uv_timer_start(timer, on_timeout, delay, 0);
  if (status < 0)
    chun_uv_timer_close(timer);
  else
    *slot = timer;
  return status;
}
