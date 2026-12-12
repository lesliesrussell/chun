;; chun-il6
;; Start-up code for executables produced by `chun build`. Compiled into
;; launcher.boot; loading it (during Sbuild_heap) only installs `scheme-start`,
;; which loads the embedded whole-program-compiled app (see app_main.c).
(suppress-greeting #t)

(let ()
  (define app-bytes (lambda () ((foreign-procedure "chun_app_bytes" () scheme-object))))
  (define app-name (lambda () ((foreign-procedure "chun_app_name" () string))))
  (define (flush-all)
    (flush-output-port (current-output-port))
    (flush-output-port (current-error-port)))
  (scheme-start
    (lambda args
      ;; Same semantics as `chun run` (DECISIONS.md D5): flush on every exit,
      ;; uncaught error -> message on stderr + exit 1, Ctrl-C -> 130.
      (let ([exit/orig (exit-handler)])
        (exit-handler (lambda args (flush-all) (apply exit/orig args))))
      (base-exception-handler
        (lambda (c)
          (fresh-line (current-output-port))
          (flush-output-port (current-output-port))
          (display-condition c (current-error-port))
          (newline (current-error-port))
          (unless (and (warning? c) (not (serious-condition? c)))
            (exit 1))))
      (reset-handler (lambda () (exit 1)))
      (keyboard-interrupt-handler (lambda () (exit 130)))
      (command-line (cons (app-name) args))
      (command-line-arguments args)
      (load-compiled-from-port (open-bytevector-input-port (app-bytes)))
      (exit 0))))
