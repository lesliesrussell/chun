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
;; - A program's own exit-handler is called. When it raises while an error ends
;;   the program, it is passed by.
;; hint-for: (lambda (condition) text-or-#f), one more line for the message.
(define (install-ending! hint-for)
  (define exit/orig (exit-handler))
  (define lost #f)  ; why output could not be written, the first time
  (define told? #f) ; the person has been told that

  (define (ends? c) ; an error, not a mere warning
    (not (and (warning? c) (not (serious-condition? c)))))

  ;; f writes to port
  (define (write-to port f)
    (guard (c [#t (unless lost (set! lost c))
                  (guard (c [#t (void)]) (clear-output-port port))])
      (f port)
      (flush-output-port port)))

  (define (own-output? c) ; not a socket's or a file's error
    (and (i/o-write-error? c)
         (let ([port (i/o-error-port c)])
           (and (port? port) (member (port-name port) '("stdout" "stderr"))))
         #t))
  (define (reader-gone? c)
    (and (own-output? c)
         (irritants-condition? c)
         (exists (lambda (x) (and (string? x) (string-ci=? x "broken pipe")))
                 (condition-irritants c))))

  ;; Printing a condition runs the program's record writers, which may raise.
  ;; That is not lost output, so the text is made before the port is touched.
  ;; A warning there is told by itself, and the printing goes on.
  (define (message c)
    (define (text c)
      (call-with-string-output-port (lambda (p) (display-condition c p))))
    (guard (x [(ends? x) (guard (y [(ends? y) "Exception: an error whose message cannot be printed"])
                    (text x))])
      (text c)))

  (define (tell c)
    (define said (message c))
    (when (own-output? c) (set! told? #t))
    (write-to (current-error-port)
      (lambda (err)
        (display said err)
        (newline err)
        (let ([h (hint-for c)])
          (when h (fprintf err "  hint: ~a~%" h))))))

  (define (success? args) ; the system keeps only the last 8 bits
    (or (null? args)
        (eq? (car args) (void))
        (and (integer? (car args)) (exact? (car args)) (zero? (modulo (car args) 256)))))

  (define (finish . args)
    (write-to (current-output-port) values)
    (write-to (current-error-port) values)
    (when (and lost (not told?) (not (reader-gone? lost))) (tell lost))
    (cond
      [(not (and lost (success? args))) (apply exit/orig args)]
      [(reader-gone? lost) (exit/orig 141)]
      [else (exit/orig 1)]))

  ;; exit is the program's own when it has set an exit-handler. That may also
  ;; jump away and go on, as often as it likes.
  (define (fail status)
    (guard (x [(ends? x)
               (unless (reader-gone? x) (tell x))
               (finish status)])
      (exit status)))

  (exit-handler finish)
  (base-exception-handler
    (lambda (c)
      (cond
        [(reader-gone? c) (fail 141)]
        [else
         (write-to (current-output-port) fresh-line)
         (tell c)
         (when (ends? c) (fail 1))])))
  (reset-handler (lambda () (exit 1)))
  (keyboard-interrupt-handler (lambda () (exit 130))))
