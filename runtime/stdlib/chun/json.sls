(library (chun json)
  (export json-parse json-stringify json-null json-null?
          make-json-object json-object? json-object-entries)
  (import (chezscheme))

  (define json-null 'null)
  (define (json-null? value) (eq? value json-null))
  (define-record-type json-object (fields entries))

  (define (digit? ch) (and ch (char<=? #\0 ch #\9)))

  (define (json-parse source)
    (unless (string? source)
      (assertion-violation 'json-parse "expected a string" source))
    (let ([position 0] [length (string-length source)])
      (define (fail message)
        (error 'json-parse (format "~a at character ~d" message position)))
      (define (peek)
        (and (< position length) (string-ref source position)))
      (define (advance!) (set! position (+ position 1)))
      (define (take! ch)
        (and (eqv? (peek) ch) (begin (advance!) #t)))
      (define (expect! ch)
        (unless (take! ch) (fail (format "expected ~s" ch))))
      (define (whitespace!)
        (when (memv (peek) '(#\space #\tab #\return #\newline))
          (advance!)
          (whitespace!)))
      (define (hex!)
        (let loop ([count 0] [value 0])
          (if (= count 4)
              value
              (let* ([ch (peek)]
                     [digit (cond
                              [(digit? ch) (- (char->integer ch) 48)]
                              [(and ch (char<=? #\a ch #\f)) (- (char->integer ch) 87)]
                              [(and ch (char<=? #\A ch #\F)) (- (char->integer ch) 55)]
                              [else (fail "expected a hexadecimal digit")])])
                (advance!)
                (loop (+ count 1) (+ (* value 16) digit))))))
      (define (unicode!)
        (let ([high (hex!)])
          (cond
            [(<= #xd800 high #xdbff)
             (expect! #\\)
             (expect! #\u)
             (let ([low (hex!)])
               (unless (<= #xdc00 low #xdfff) (fail "expected a low surrogate"))
               (integer->char (+ #x10000 (* (- high #xd800) #x400) (- low #xdc00))))]
            [(<= #xdc00 high #xdfff) (fail "unexpected low surrogate")]
            [else (integer->char high)])))
      (define (escape!)
        (let ([ch (peek)])
          (unless ch (fail "unterminated escape"))
          (advance!)
          (case ch
            [(#\" #\\ #\/) ch]
            [(#\b) #\backspace]
            [(#\f) #\page]
            [(#\n) #\newline]
            [(#\r) #\return]
            [(#\t) #\tab]
            [(#\u) (unicode!)]
            [else (fail "invalid escape")])))
      (define (string!)
        (expect! #\")
        (call-with-string-output-port
          (lambda (out)
            (let loop ()
              (let ([ch (peek)])
                (cond
                  [(not ch) (fail "unterminated string")]
                  [(take! #\") (void)]
                  [(take! #\\) (put-char out (escape!)) (loop)]
                  [(char<? ch #\space) (fail "unescaped control character")]
                  [else (advance!) (put-char out ch) (loop)]))))))
      (define (digits!)
        (unless (digit? (peek)) (fail "expected a digit"))
        (let loop ()
          (when (digit? (peek)) (advance!) (loop))))
      (define (number!)
        (let ([start position])
          (take! #\-)
          (unless (take! #\0) (digits!))
          (when (take! #\.) (digits!))
          (when (or (take! #\e) (take! #\E))
            (or (take! #\+) (take! #\-))
            (digits!))
          (let ([value (string->number (substring source start position))])
            (unless (and value (finite? value)) (fail "number out of range"))
            value)))
      (define (literal! word value)
        (string-for-each expect! word)
        value)
      (define (member! depth)
        (let ([name (string!)])
          (whitespace!)
          (expect! #\:)
          (cons name (value! depth))))
      (define (sequence! end read-item)
        (advance!)
        (whitespace!)
        (if (take! end)
            '()
            (let loop ([items '()])
              (let ([items (cons (read-item) items)])
                (whitespace!)
                (if (take! end)
                    (reverse items)
                    (begin (expect! #\,) (whitespace!) (loop items)))))))
      (define (value! depth)
        (when (> depth 512) (fail "maximum nesting depth exceeded"))
        (whitespace!)
        (case (peek)
          [(#\") (string!)]
          [(#\[) (list->vector (sequence! #\] (lambda () (value! (+ depth 1)))))]
          [(#\{) (make-json-object (sequence! #\} (lambda () (member! (+ depth 1)))))]
          [(#\t) (literal! "true" #t)]
          [(#\f) (literal! "false" #f)]
          [(#\n) (literal! "null" json-null)]
          [else
           (if (or (eqv? (peek) #\-) (digit? (peek)))
               (number!)
               (fail "expected a JSON value"))]))
      (let ([value (value! 0)])
        (whitespace!)
        (unless (= position length) (fail "unexpected trailing input"))
        value)))

  (define (json-stringify value)
    (call-with-string-output-port
      (lambda (out)
        (define (invalid value)
          (error 'json-stringify "expected a JSON value" value))
        (define (write-string value)
          (put-char out #\")
          (string-for-each
            (lambda (ch)
              (case ch
                [(#\") (put-string out "\\\"")]
                [(#\\) (put-string out "\\\\")]
                [else
                 (if (char<? ch #\space)
                     (fprintf out "\\u~4,'0x" (char->integer ch))
                     (put-char out ch))]))
            value)
          (put-char out #\"))
        (define (write-value value depth)
          (when (> depth 512)
            (error 'json-stringify "maximum nesting depth exceeded"))
          (cond
            [(string? value) (write-string value)]
            [(eq? value #t) (put-string out "true")]
            [(eq? value #f) (put-string out "false")]
            [(json-null? value) (put-string out "null")]
            [(or (and (integer? value) (exact? value))
                 (and (flonum? value) (finite? value)))
             (put-string out (number->string value))]
            [(vector? value)
             (put-char out #\[)
             (do ([index 0 (+ index 1)])
                 ((= index (vector-length value)))
               (unless (zero? index) (put-char out #\,))
               (write-value (vector-ref value index) (+ depth 1)))
             (put-char out #\])]
            [(json-object? value)
             (let ([entries (json-object-entries value)])
               (unless (list? entries) (invalid value))
               (put-char out #\{)
               (let loop ([rest entries])
                 (unless (null? rest)
                   (let ([entry (car rest)])
                     (unless (and (pair? entry) (string? (car entry))) (invalid entry))
                     (write-string (car entry))
                     (put-char out #\:)
                     (write-value (cdr entry) (+ depth 1)))
                   (unless (null? (cdr rest)) (put-char out #\,))
                   (loop (cdr rest))))
               (put-char out #\}))]
            [else (invalid value)]))
        (write-value value 0)))))
