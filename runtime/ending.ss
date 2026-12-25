;; chun-nwo
;; How a program ends, included by driver.ss (`chun run`) and launcher.ss
;; (executables of `chun build`): (install-ending! hint-for)
;;
;; - Every exit writes out what is buffered; Chez's own exit does not (it would
;;   be lost when stdout is a pipe). An uncaught error is told on stderr and
;;   exits 1, Ctrl-C 130.
;; - Nothing here may raise. An error raised while handling an error, or while
;;   exiting, comes back here and would go round for ever. So output that cannot
;;   be written is thrown away, and then:
;;     the reader is gone (`app | head -1`)    exit 141, silently, as for SIGPIPE
;;     another reason (a full disk)            told on stderr, exit 1
;;   A status other than 0 that the program chose is kept.
;; hint-for: (lambda (condition) text-or-#f), one more line for the message.
(define (install-ending! hint-for)
  (define exit/orig (exit-handler))
  (define lost #f) ; why output could not be written, the first time

  ;; f writes to port
  (define (write-to port f)
    (guard (c [#t (unless lost (set! lost c))
                  (guard (c [#t (void)]) (clear-output-port port))])
      (f port)
      (flush-output-port port)))

  (define (reader-gone? c)
    (and (i/o-write-error? c)
         (irritants-condition? c)
         (exists (lambda (x) (and (string? x) (string-ci=? x "broken pipe"))) (condition-irritants c))
         (let ([port (i/o-error-port c)])
           (and (port? port) (member (port-name port) '("stdout" "stderr"))))
         #t))

  (define (tell c)
    (write-to (current-error-port)
      (lambda (err)
        (display-condition c err)
        (newline err)
        (let ([h (hint-for c)])
          (when h (fprintf err "  hint: ~a~%" h))))))

  (exit-handler
    (lambda args
      (write-to (current-output-port) values)
      (write-to (current-error-port) values)
      (cond
        [(or (not lost) (not (or (null? args) (memv (car args) (list 0 (void))))))
         (apply exit/orig args)]
        [(reader-gone? lost) (exit/orig 141)]
        [else (tell lost) (exit/orig 1)])))
  (base-exception-handler
    (lambda (c)
      (cond
        [(reader-gone? c) (exit 141)]
        [else
         (write-to (current-output-port) fresh-line)
         (tell c)
         (unless (and (warning? c) (not (serious-condition? c)))
           (exit 1))])))
  (reset-handler (lambda () (exit 1)))
  (keyboard-interrupt-handler (lambda () (exit 130))))
