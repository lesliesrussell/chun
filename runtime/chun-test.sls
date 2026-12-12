;; chun-hcy
;; (chun test): chun's built-in test library. It is compiled into chun's driver
;; boot file, so `(import (chun test))` works in any project with no files.
;;
;;   (describe "group" (test "name" body ...) ...)
;;   (assert-equal expected actual)   ; equal?
;;   (assert-true expr) (assert-false expr)
;;   (assert-raises expr)             ; passes if evaluating expr raises
;;
;; Under `chun test`, results go one line per test to the file named by
;; CHUN_TEST_REPORT:  status TAB name TAB milliseconds TAB message
;; (status is pass/fail; \ TAB and newline in fields are escaped as \\ \t \n).
;; Otherwise (e.g. `chun run x.test.ss`) results are printed for humans, and
;; the program exits 1 if any test failed.
(library (chun test)
  (export test describe assert-equal assert-true assert-false assert-raises)
  (import (chezscheme))

  ;; Raised by failed assertions; carries a ready-to-print message.
  (define-record-type assertion-failure (fields message))

  (define (fail fmt . args)
    (raise (make-assertion-failure (apply format fmt args))))

  (define-syntax assert-equal
    (syntax-rules ()
      [(_ expected actual)
       (let ([e expected] [a actual])
         (unless (equal? e a)
           (fail "assert-equal failed~%  expression: ~s~%  expected:   ~s~%  actual:     ~s"
                 'actual e a)))]))

  (define-syntax assert-true
    (syntax-rules ()
      [(_ expr)
       (let ([v expr])
         (unless v (fail "assert-true failed~%  expression: ~s~%  value:      ~s" 'expr v)))]))

  (define-syntax assert-false
    (syntax-rules ()
      [(_ expr)
       (let ([v expr])
         (when v (fail "assert-false failed~%  expression: ~s~%  value:      ~s" 'expr v)))]))

  (define-syntax assert-raises
    (syntax-rules ()
      [(_ expr)
       (let ([raised? (guard (c [#t #t]) expr #f)])
         (unless raised? (fail "assert-raises failed: no exception~%  expression: ~s" 'expr)))]))

  (define group-path (make-parameter '()))

  (define-syntax describe
    (syntax-rules ()
      [(_ name body ...)
       (parameterize ([group-path (append (group-path) (list name))]) body ... (void))]))

  (define-syntax test
    (syntax-rules ()
      [(_ name body ...) (run-test name (lambda () body ... (void)))]))

  ;; Report sink: #f means human output on stdout.
  (define report-port
    (let ([port 'unset])
      (lambda ()
        (when (eq? port 'unset)
          (set! port
            (let ([path (getenv "CHUN_TEST_REPORT")])
              (and path (not (string=? path ""))
                   (open-file-output-port path (file-options no-fail)
                     (buffer-mode line) (make-transcoder (utf-8-codec)))))))
        port)))

  (define (escape s)
    (call-with-string-output-port
      (lambda (p)
        (string-for-each
          (lambda (ch)
            (case ch
              [(#\\) (put-string p "\\\\")]
              [(#\tab) (put-string p "\\t")]
              [(#\newline) (put-string p "\\n")]
              [else (put-char p ch)]))
          s))))

  (define (condition->message c)
    (cond
      [(assertion-failure? c) (assertion-failure-message c)]
      [(condition? c)
       (call-with-string-output-port (lambda (p) (display-condition c p)))]
      [else (format "raised a non-condition: ~s" c)]))

  (define (record status name ms message)
    (let ([port (report-port)])
      (cond
        [port
         (fprintf port "~a\t~a\t~a\t~a\n" status (escape name) ms (escape message))
         (flush-output-port port)]
        [else
         (when (string=? status "fail") (note-failure!)) ; chun-v1y
         (printf "~a ~a (~ams)~%" (if (string=? status "pass") "PASS" "FAIL") name ms)
         (unless (string=? message "")
           (printf "    ~a~%" message))])))

;; chun-v1y: outside `chun test`, a failed test makes the program exit 1:
  ;; a successful exit (normal end, (exit), (exit 0)) is turned into 1.
  (define failed? #f)
  (define (note-failure!)
    (unless failed?
      (set! failed? #t)
      (let ([orig (exit-handler)])
        (exit-handler
          (lambda args
            (if (or (null? args) (eqv? (car args) 0))
                (orig 1)
                (apply orig args)))))))

  (define (elapsed-ms t0)
    (let ([d (time-difference (current-time 'time-monotonic) t0)])
      (+ (* 1000 (time-second d)) (quotient (time-nanosecond d) 1000000))))

  (define (run-test name thunk)
    (unless (string? name) (errorf 'test "test name must be a string, got ~s" name))
    (let ([full (fold-right (lambda (p acc) (string-append p " > " acc)) name (group-path))]
          [t0 (current-time 'time-monotonic)])
      (let ([message
             (guard (c [(not (and (warning? c) (not (serious-condition? c))))
                        (condition->message c)])
               (thunk)
               #f)])
        (if message
            (record "fail" full (elapsed-ms t0) message)
            (record "pass" full (elapsed-ms t0) ""))))))
