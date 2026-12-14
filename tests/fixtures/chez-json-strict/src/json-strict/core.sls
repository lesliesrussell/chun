;; chez-json-9dt.2
;; (json-strict core): what every part of the library shares.
;;
;;   - the condition types raised for bad input and unwritable values;
;;   - the null value;
;;   - option parsing for the trailing 'key value arguments.
;;
;; See DECISIONS.md D1 (data model), D2 (errors) and D3 (options).
(library (json-strict core)
  (export
    ;; null
    json-null json-null?
    ;; conditions
    &json-error make-json-error json-error? json-error-type
    &json-parse-error make-json-parse-error json-parse-error?
    json-error-line json-error-column json-error-offset
    &json-serialize-error make-json-serialize-error json-serialize-error?
    raise-json-error raise-parse-error raise-serialize-error
    json-error-report
    ;; options
    parse-options option-ref split-style
    check-boolean check-limit check-procedure check-index (rename (one-of check-one-of)))
  (import (chezscheme))

  ;; --- null -----------------------------------------------------------------

  ;; JSON null is the symbol null. It is distinct from #f (false), '() (the
  ;; empty object) and #() (the empty array).
  (define json-null 'null)
  (define (json-null? x) (eq? x 'null))

  ;; --- conditions -----------------------------------------------------------

  ;; Every error the library raises for bad input or an unwritable value is a
  ;; &json-error, which is an &error. TYPE is a symbol naming the problem,
  ;; such as unexpected-character or depth-limit; the README lists them all.
  (define-condition-type &json-error &error
    make-json-error json-error?
    (type json-error-type))

  ;; Raised while reading. LINE and COLUMN count from 1, OFFSET from 0, all in
  ;; characters, and all point at the character that is wrong (or the end of
  ;; the input, if it ended too soon).
  (define-condition-type &json-parse-error &json-error
    make-json-parse-error json-parse-error?
    (line json-error-line)
    (column json-error-column)
    (offset json-error-offset))

  ;; Raised while writing a value JSON can't represent. The value is the
  ;; condition's irritant.
  (define-condition-type &json-serialize-error &json-error
    make-json-serialize-error json-serialize-error?)

  ;; A plain &json-error, used by the access helpers (type not-found).
  (define (raise-json-error who type message . irritants)
    (raise (condition (make-json-error type)
                      (make-who-condition who)
                      (make-message-condition message)
                      (make-irritants-condition irritants))))

  ;; The who is "json:LINE:COLUMN", so an uncaught error prints as
  ;;   Exception in json:3:5: expected ',' or ']'
  (define (raise-parse-error type message line column offset . irritants)
    (raise (condition (make-json-parse-error type line column offset)
                      (make-who-condition (format "json:~a:~a" line column))
                      (make-message-condition message)
                      (make-irritants-condition irritants))))

  (define (raise-serialize-error who type message value)
    (raise (condition (make-json-serialize-error type)
                      (make-who-condition who)
                      (make-message-condition message)
                      (make-irritants-condition (list value)))))

  ;; "json:3:5: expected ',' or ']'" for a parse error; for others, the who
  ;; and the message. Irritants are left out: they can be large values.
  (define (json-error-report c)
    (let ([who (and (who-condition? c) (condition-who c))]
          [msg (if (message-condition? c) (condition-message c) "unknown error")])
      (if who (format "~a: ~a" who msg) msg)))

  ;; --- options --------------------------------------------------------------

  ;; R6RS has no keyword arguments, so options trail the main arguments as
  ;; alternating symbols and values: (json-read-string s 'max-depth 64).
  ;; SPEC is a list of (key default check), where check takes the value and
  ;; returns #t if it is acceptable. The result is an alist with every key in
  ;; SPEC, read with option-ref. Unknown keys and bad values are assertion
  ;; violations: they are programming errors, not bad input.
  (define (parse-options who args spec)
    (let loop ([args args] [given '()])
      (cond
        [(null? args)
         (map (lambda (s)
                (let ([g (assq (car s) given)])
                  (cons (car s) (if g (cdr g) (cadr s)))))
              spec)]
        [(null? (cdr args))
         (assertion-violation who "option has no value" (car args))]
        [else
         (let* ([key (car args)] [value (cadr args)] [s (assq key spec)])
           (unless s
             (assertion-violation who
               (format "unknown option ~s; known options: ~{~s~^ ~}" key (map car spec))
               key))
           (unless ((caddr s) value)
             (assertion-violation who (format "bad value for option ~s" key) value))
           (loop (cddr args) (cons (cons key value) given)))])))

  (define (option-ref options key)
    (let ([p (assq key options)])
      (if p (cdr p) (assertion-violation 'option-ref "no such option" key))))

  ;; The serializer takes an optional style symbol before the options:
  ;; (json->string v 'pretty 'indent 4). Returns (values style rest).
  (define (split-style args default)
    (if (and (pair? args) (memq (car args) '(compact pretty)) (odd? (length args)))
        (values (car args) (cdr args))
        (values default args)))

  (define (check-boolean x) (boolean? x))
  ;; A limit is #f (no limit) or a positive exact integer.
  (define (check-limit x) (or (not x) (and (integer? x) (exact? x) (positive? x))))
  (define (check-procedure x) (or (not x) (procedure? x)))
  (define (check-index x) (and (integer? x) (exact? x) (>= x 0)))
  (define (one-of . choices) (lambda (x) (and (memq x choices) #t))))
