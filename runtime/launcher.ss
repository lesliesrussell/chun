;; chun-il6
;; Start-up code for executables produced by `chun build`. Compiled into
;; launcher.boot; loading it (during Sbuild_heap) only installs `scheme-start`,
;; which loads the embedded whole-program-compiled app (see app_main.c).
(suppress-greeting #t)

(let ()
  (define app-bytes (lambda () ((foreign-procedure "chun_app_bytes" () scheme-object))))
  (define app-name (lambda () ((foreign-procedure "chun_app_name" () string))))
  (include "ending.ss") ; chun-nwo
  (scheme-start
    (lambda args
      ;; Same semantics as `chun run` (DECISIONS.md D5).
      (install-ending! (lambda (c) #f))
      (command-line (cons (app-name) args))
      (command-line-arguments args)
      (load-compiled-from-port (open-bytevector-input-port (app-bytes)))
      (exit 0))))
