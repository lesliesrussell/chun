(library (chun tls)
  (export tls-client-context tls-server-context tls-context? tls-context-close!
          tls-context-handle)
  (import (chezscheme))

  (define-record-type tls-context (fields kind (mutable pointer)))
  (define client (foreign-procedure "chun_tls_client" (string) void*))
  (define server (foreign-procedure "chun_tls_server" (string string) void*))
  (define tls-error (foreign-procedure "chun_tls_error" () string))
  (define close-context (foreign-procedure "SSL_CTX_free" (void*) void))

  (define (check-path who path)
    (unless (and (string? path) (positive? (string-length path))
                 (not (memv #\nul (string->list path))))
      (assertion-violation who "expected a nonempty file path without NUL characters" path)))

  (define (checked-context who kind pointer)
    (when (zero? pointer) (error who (tls-error)))
    (make-tls-context kind pointer))

  (define tls-client-context
    (case-lambda
      [() (checked-context 'tls-client-context 'client (client ""))]
      [(ca-file)
       (check-path 'tls-client-context ca-file)
       (checked-context 'tls-client-context 'client (client ca-file))]))

  (define (tls-server-context cert-chain private-key)
    (check-path 'tls-server-context cert-chain)
    (check-path 'tls-server-context private-key)
    (checked-context 'tls-server-context 'server (server cert-chain private-key)))

  (define (tls-context-handle who context kind)
    (unless (and (tls-context? context) (tls-context-pointer context)
                 (eq? kind (tls-context-kind context)))
      (assertion-violation who "expected an open TLS context" kind context))
    (tls-context-pointer context))

  (define (tls-context-close! context)
    (unless (and (tls-context? context) (tls-context-pointer context))
      (assertion-violation 'tls-context-close! "expected an open TLS context" context))
    (close-context (tls-context-pointer context))
    (tls-context-pointer-set! context #f)))
