(library (chun io)
  (export io-listen io-port io-next io-read io-write io-close io-check
          io-connect io-tls-client! io-timer io-timer-close
          io-watch! io-forget! io-run io-running? io-eof?
          make-io-upgrade io-upgrade? io-upgrade-head io-upgrade-start
          make-io-session io-session-read io-session-write io-session-close)
  (import (chezscheme))

  (define-record-type io-upgrade (fields head start))
  (define-record-type io-session (fields read write close))
  (define handlers (make-eqv-hashtable))
  (define running? #f)

  (define-syntax define-ffi
    (syntax-rules ()
      [(_ (name symbol arguments result) ...)
       (begin (define name (foreign-procedure symbol arguments result)) ...)]))

  (define-ffi
    (listen "chun_uv_listen" (string int void* void*) int)
    (connect "chun_uv_connect" (string string void*) int)
    (timer-start "chun_uv_timer_start" (unsigned-64 void*) int)
    (io-timer-close "chun_uv_timer_close" (void*) void)
    (port "chun_uv_port" (void*) int)
    (next "chun_uv_next" () void*)
    (kind "chun_uv_kind" (void*) int)
    (count "chun_uv_count" (void*) int)
    (status "chun_uv_status" (void*) int)
    (stream "chun_uv_stream" (void*) void*)
    (bytes "chun_uv_bytes" (void*) void*)
    (free-event "chun_uv_event_free" (void*) void)
    (reap "chun_uv_reap" (void*) void)
    (read-start "chun_uv_read" (void*) int)
    (write-start "chun_uv_write" (void* u8* int) int)
    (io-close "chun_uv_close" (void*) void)
    (tls-client "chun_uv_tls_client" (void* void* string) int)
    (error-name "uv_err_name" (int) string)
    (error-string "uv_strerror" (int) string))

  (define (io-eof? status) (string=? (error-name status) "EOF"))
  (define (io-running?) running?)

  (define (io-check who result)
    (when (negative? result) (error who (error-string result)))
    result)

  (define (open-handle who start)
    (let ([slot (foreign-alloc (foreign-sizeof 'void*))])
      (dynamic-wind
        (lambda () (void))
        (lambda ()
          (io-check who (start slot))
          (foreign-ref 'void* slot 0))
        (lambda () (foreign-free slot)))))

  (define (io-listen host port context)
    (open-handle 'serve (lambda (slot) (listen host port context slot))))
  (define (io-connect host port)
    (open-handle 'fetch (lambda (slot) (connect host (number->string port) slot))))
  (define (io-tls-client! socket context host)
    (io-check 'fetch (tls-client socket context host)))
  (define (io-timer delay)
    (open-handle 'fetch (lambda (slot) (timer-start delay slot))))
  (define (io-watch! handle handler) (hashtable-set! handlers handle handler))
  (define (io-forget! handle) (hashtable-delete! handlers handle))

  (define (io-run default done?)
    (when running? (error 'io-run "the I/O loop is already active"))
    (dynamic-wind
      (lambda () (set! running? #t))
      (lambda ()
        (let loop ()
          (unless (done?)
            (let ([event (io-next)])
              (when event
                (let* ([handle (vector-ref event 1)]
                       [handler (hashtable-ref handlers handle default)])
                  (if (= (vector-ref event 0) 5)
                      (dynamic-wind
                        (lambda () (void))
                        (lambda () (handler event))
                        (lambda () (reap handle)))
                      (handler event)))
                (loop))))))
      (lambda () (set! running? #f))))

  (define (io-port listener) (io-check 'serve (port listener)))
  (define (io-read socket) (io-check 'http-read (read-start socket)))

  (define (io-write socket bytes)
    (io-check 'http-write (write-start socket bytes (bytevector-length bytes))))

  (define (io-next)
    (let ([event (next)])
      (and (not (zero? event))
           (dynamic-wind
             (lambda () (void))
             (lambda ()
               (let* ([length (count event)]
                      [data (make-bytevector length)]
                      [address (bytes event)])
                 (do ([index 0 (+ index 1)]) ((= index length))
                   (bytevector-u8-set! data index
                     (foreign-ref 'unsigned-8 address index)))
                 (vector (kind event) (stream event) (status event) data)))
             (lambda () (free-event event)))))))
