;; chun-giv
;; Runs at heap build time (from a boot file): installs the start procedure.
(suppress-greeting #t)
(let ()
  (define app-bytes (foreign-procedure "chun_app_bytes" () scheme-object))
  (define app-name (foreign-procedure "chun_app_name" () string))
  (scheme-start
    (lambda args
      (command-line (cons (app-name) args))
      (command-line-arguments args)
      ;; Uncaught errors: the default handler prints the condition, then resets.
      ;; A reset in a non-interactive program means failure, not a REPL.
      (reset-handler (lambda () (exit 70)))
      (keyboard-interrupt-handler (lambda () (exit 130)))
      (load-compiled-from-port (open-bytevector-input-port (app-bytes)))
      (exit 0))))
