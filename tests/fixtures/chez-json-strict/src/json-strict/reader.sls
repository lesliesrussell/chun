;; chez-json-9dt.4
;; (json-strict reader): JSON text to Scheme values.
;;
;; Reading whole documents:
;;   (json-read-string string option ...)
;;   (json-read-port port option ...)        textual or binary port, read to its end
;;   (json-read-bytevector bytevector option ...)   UTF-8, one leading BOM skipped
;;   (json-read-file path option ...)        UTF-8, one leading BOM skipped
;;
;; Reading events, without building the document:
;;   (define r (make-json-reader port option ...))
;;   (json-reader-next r)   => start-object end-object start-array end-array
;;                             key value, or the eof object after the document
;;   (json-reader-value r)  => the key or the value of the last event
;;   (json-reader-read-value r) => the next whole value, as a tree
;;
;; Newline-delimited JSON, one value per call:
;;   (define r (make-ndjson-reader port option ...))
;;   (ndjson-read r)        => the next line's value, or the eof object
;;
;; HOW IT WORKS. Every input becomes a textual port. The reader scans the
;; port's own buffer directly (Chez exposes it), so a string or a file is
;; read at string-ref speed, and refills the buffer through the port when it
;; runs out, so any port works, a character at a time if need be. The port is
;; always left just after the last character read.
;;
;; next-event is a state machine: STATE says what may come next, and STACK
;; holds the open arrays and objects. read-tree builds values from those
;; events with its own stack of partly built containers, so nothing here
;; recurses: deep input can only hit 'max-depth, never the Scheme stack.
;;
;; Read on in this order: the reader record, the window onto the buffer,
;; errors, whitespace, scalars (literals, strings, numbers), next-event,
;; read-tree, and the public procedures at the end.
(library (json-strict reader)
  (export json-read-string json-read-port json-read-bytevector json-read-file
          make-json-reader json-reader? json-reader-next json-reader-value
          json-reader-read-value json-reader-depth
          json-reader-line json-reader-column json-reader-offset
          make-ndjson-reader ndjson-read)
  (import (chezscheme) (json-strict core) (json-strict utf8))

  ;; --- options --------------------------------------------------------------

  (define read-spec
    `((object alist ,(check-one-of 'alist 'hashtable))
      (duplicate-keys last ,(check-one-of 'last 'first 'error 'keep))
      (max-depth 512 ,check-limit)
      (max-string-length #f ,check-limit)
      (max-number-length 4300 ,check-limit)
      (max-input-size #f ,check-limit)
      (allow-lone-surrogates #f ,check-boolean)
      (decoder #f ,check-procedure)))

  ;; --- the reader record ----------------------------------------------------

  (define-record-type (json-reader make-reader json-reader?)
    (fields
      who port ndjson?
      ;; The window: characters buf[i..n) are read but not yet consumed.
      ;; BASE is the input offset of buf[0], so the offset of buf[i] is base+i.
      (mutable buf) (mutable i) (mutable n) (mutable base)
      ;; The current line (from 1) and the offset where it starts.
      (mutable line) (mutable line-start)
      ;; Open containers, innermost first, each 'array or 'object.
      (mutable stack) (mutable depth)
      ;; What may come next: value first-element after-element first-key
      ;; key after-member done or eof.
      (mutable state)
      ;; The key or scalar of the last event.
      (mutable value)
      ;; Where the last key began (offset, line, line start), for
      ;; duplicate-key errors: whitespace before its colon may hold a line
      ;; break, so its line may not be the current one.
      (mutable key-offset) (mutable key-line) (mutable key-line-start)
      ;; Scratch space for number text.
      (mutable scratch)
      ;; Options.
      object-kind duplicates max-depth max-string max-number max-input
      lenient-surrogates? decoder
      ;; chez-json-9dt.10
      ;; LIMIT-AT: the offset 'max-input-size stops at (per line in NDJSON).
      ;; FAILED?: set by a parse error; the reader can't go on after one.
      (mutable limit-at) (mutable failed?)))

  (define (new-reader who port options ndjson?)
    (let ([o (parse-options who options read-spec)]
          [port (textual-input who port)])
      (when (and (eq? (option-ref o 'object) 'hashtable)
                 (eq? (option-ref o 'duplicate-keys) 'keep))
        (assertion-violation who "'duplicate-keys 'keep needs 'object 'alist"))
      (let ([r (make-reader who port ndjson?
                            "" 0 0 0 1 0 '() 0 'value #f 0 1 0 (make-string 32)
                            (option-ref o 'object) (option-ref o 'duplicate-keys)
                            (option-ref o 'max-depth) (option-ref o 'max-string-length)
                            ;; chez-json-9dt.10: the number scanner compares
                            ;; lengths as fixnums; no number is longer.
                            (let ([m (option-ref o 'max-number-length)])
                              (if (and m (not (fixnum? m))) (greatest-fixnum) m))
                            (option-ref o 'max-input-size)
                            (option-ref o 'allow-lone-surrogates) (option-ref o 'decoder)
                            (option-ref o 'max-input-size) #f)])
        (load-window! r 0)
        r)))

  ;; A textual port as is; a binary port through the strict UTF-8 decoder.
  (define (textual-input who port)
    (cond
      [(not (and (port? port) (input-port? port)))
       (assertion-violation who "not an input port" port)]
      [(textual-port? port) port]
      [else (open-utf8-input-port port)]))

  ;; --- the window onto the port's buffer ------------------------------------

  ;; Points the window at the port's buffer. POS is the input offset of the
  ;; port's current index. With 'max-input-size, the window stops at the
  ;; limit, so going past it means a refill, where it is caught.
  (define (load-window! r pos)
    (let* ([p (json-reader-port r)]
           [i (textual-port-input-index p)]
           [n (textual-port-input-size p)]
           [limit (json-reader-limit-at r)])
      (json-reader-buf-set! r (textual-port-input-buffer p))
      (json-reader-i-set! r i)
      (json-reader-base-set! r (- pos i))
      (json-reader-n-set! r (if (and limit (> (+ pos (fx- n i)) limit))
                                (fx+ i (max 0 (- limit pos)))
                                n))))

  (define (offset r) (+ (json-reader-base r) (json-reader-i r)))

  ;; At the start of each public call: the program may have read from the
  ;; port since the last one, so look at the port again. Positions count
  ;; only what the reader itself consumed.
  (define (resume! r) (load-window! r (offset r)))

  ;; Hands the consumed characters back to the port, so it is positioned
  ;; just after them.
  (define (sync! r)
    (set-textual-port-input-index! (json-reader-port r) (json-reader-i r)))

  ;; Called when the window is used up. Returns #t if there is more input.
  (define (refill! r)
    (let ([pos (offset r)] [p (json-reader-port r)])
      (sync! r)
      (let ([c (guard (e [(utf8-error? e)
                          (fail r 'invalid-utf8 (condition-message e))]
                         [(i/o-decoding-error? e)
                          (fail r 'invalid-utf8 "invalid encoding in the input")])
                 (lookahead-char p))])
        (cond
          [(eof-object? c) #f]
          [(let ([limit (json-reader-limit-at r)]) (and limit (>= pos limit)))
           (if (json-reader-ndjson? r)
               (line-too-long r)
               (fail r 'input-too-large
                     (format "the input is longer than ~a characters" (json-reader-max-input r))))]
          [else (load-window! r pos) #t]))))

  ;; The next character, or #f at the end of the input. Doesn't consume it.
  (define (peek r)
    (let ([i (json-reader-i r)])
      (if (fx< i (json-reader-n r))
          (string-ref (json-reader-buf r) i)
          (and (refill! r) (string-ref (json-reader-buf r) (json-reader-i r))))))

  (define (advance! r) (json-reader-i-set! r (fx+ (json-reader-i r) 1)))

  ;; --- errors ---------------------------------------------------------------

  ;; Raises a parse error at offset AT (by default, the current character).
  ;; AT must be on the current line, which holds for every caller: strings
  ;; and numbers can't hold a line break. (Keys are the exception, handled
  ;; by fail-at-key.)
  (define fail
    (case-lambda
      [(r type message) (fail r type message (offset r))]
      [(r type message at)
       (stop! r)
       (raise-parse-error type message (json-reader-line r)
                          (+ 1 (- at (json-reader-line-start r))) at)]))

  ;; chez-json-9dt.10
  ;; Before a parse error is raised: leave the port at the character the
  ;; reader stopped at, and end the reader. (If the port failed while
  ;; refilling, its buffer may no longer be the window, so check.)
  (define (stop! r)
    (json-reader-failed?-set! r #t)
    (let ([p (json-reader-port r)])
      (when (and (eq? (textual-port-input-buffer p) (json-reader-buf r))
                 (fx<= (json-reader-i r) (textual-port-input-size p)))
        (sync! r))))

  ;; The error is at the first character past the limit.
  (define (line-too-long r)
    (fail r 'input-too-large
          (format "an NDJSON line is longer than ~a characters" (json-reader-max-input r))
          (- (json-reader-limit-at r) 1)))

  (define (check-usable! r who)
    (when (json-reader-failed? r)
      (assertion-violation who "an earlier call raised a parse error, so this reader can't go on")))

  (define (fail-at-key r type message)
    (stop! r)
    (let ([at (json-reader-key-offset r)])
      (raise-parse-error type message (json-reader-key-line r)
                         (+ 1 (- at (json-reader-key-line-start r))) at)))

  ;; At the end of the input the problem is always that it ended too soon.
  (define (fail-here r type message)
    (if (peek r)
        (fail r type message)
        (fail r 'unexpected-end (string-append "the input ended too soon: " message))))

  (define (describe c)
    (if (char<=? #\x21 c #\x7e)
        (format "'~a'" c)
        (format "U+~4,'0X" (char->integer c))))

  ;; --- whitespace -----------------------------------------------------------

  (define (newline! r)
    (advance! r)
    (json-reader-line-set! r (+ (json-reader-line r) 1))
    (json-reader-line-start-set! r (offset r)))

  ;; Skips JSON whitespace (space, tab, CR, LF) and returns the next
  ;; character, or #f at the end, without consuming it. In NDJSON a line
  ;; break inside a value is an error.
  (define (skip-whitespace r)
    (let loop ()
      (let ([c (peek r)])
        (case c
          [(#\space #\tab #\return) (advance! r) (loop)]
          [(#\newline)
           (when (and (json-reader-ndjson? r) (fx> (json-reader-depth r) 0))
             (fail r 'newline-in-value "an NDJSON value must be on one line"))
           (newline! r)
           (loop)]
          [else c]))))

  ;; The same, but stops at LF: for the end of an NDJSON line.
  (define (skip-blanks r)
    (let loop ()
      (let ([c (peek r)])
        (case c
          [(#\space #\tab #\return) (advance! r) (loop)]
          [else c]))))

  ;; --- literals -------------------------------------------------------------

  (define (read-literal r word value)
    (string-for-each
      (lambda (expected)
        (if (eqv? (peek r) expected)
            (advance! r)
            (fail-here r 'invalid-literal (format "expected ~a" word))))
      word)
    value)

  ;; --- strings --------------------------------------------------------------

  (define (check-string-length r len start)
    (let ([max (json-reader-max-string r)])
      (when (and max (> len max))
        (fail r 'string-too-long (format "a string is longer than ~a characters" max) start))))

  ;; Reads a string; the reader is at its opening quote. The fast path finds
  ;; the closing quote in the window with no escape on the way and returns a
  ;; substring. Anything else goes to read-string-slowly.
  (define (read-string r)
    (let ([start (offset r)])
      (advance! r)
      (let ([buf (json-reader-buf r)] [from (json-reader-i r)] [n (json-reader-n r)])
        (let scan ([j from])
          (if (fx< j n)
              (let ([c (string-ref buf j)])
                (cond
                  [(char=? c #\")
                   (check-string-length r (fx- j from) start)
                   (json-reader-i-set! r (fx+ j 1))
                   (substring buf from j)]
                  [(or (char=? c #\\) (char<? c #\space))
                   (read-string-slowly r start from j)]
                  [else (scan (fx+ j 1))]))
              (read-string-slowly r start from j))))))

  ;; Characters buf[from..j) are plain text already scanned. Builds the
  ;; string in a string port, a run of plain characters at a time.
  (define (read-string-slowly r start from j)
    (let-values ([(out extract) (open-string-output-port)])
      (put-string out (json-reader-buf r) from (fx- j from))
      (json-reader-i-set! r j)
      (let loop ()
        (check-string-length r (port-position out) start)
        (let ([c (peek r)])
          (cond
            [(not c) (fail r 'unexpected-end "the input ended inside a string")]
            [(char=? c #\") (advance! r) (extract)]
            [(char=? c #\\) (read-escape r out) (loop)]
            [(char<? c #\space)
             (fail r 'control-character
                   (format "control character ~a must be escaped in a string" (describe c)))]
            [else
             ;; Copy the run of plain characters that starts here.
             (let ([buf (json-reader-buf r)] [i (json-reader-i r)] [n (json-reader-n r)])
               (let scan ([j (fx+ i 1)])
                 (if (and (fx< j n)
                          (let ([c (string-ref buf j)])
                            (not (or (char=? c #\") (char=? c #\\) (char<? c #\space)))))
                     (scan (fx+ j 1))
                     (begin
                       (put-string out buf i (fx- j i))
                       (json-reader-i-set! r j)))))
             (loop)])))))

  ;; The reader is at a backslash.
  (define (read-escape r out)
    (let ([at (offset r)])
      (advance! r)
      (read-escape-body r out at)))

  ;; The backslash at offset AT has been consumed.
  (define (read-escape-body r out at)
    (let ([c (peek r)])
        (define (simple ch) (advance! r) (put-char out ch))
        (case c
          [(#\") (simple #\")]
          [(#\\) (simple #\\)]
          [(#\/) (simple #\/)]
          [(#\b) (simple #\backspace)]
          [(#\f) (simple #\page)]
          [(#\n) (simple #\newline)]
          [(#\r) (simple #\return)]
          [(#\t) (simple #\tab)]
          [(#\u) (advance! r) (read-unicode-escape r out at (read-hex4 r))]
          [(#f) (fail r 'unexpected-end "the input ended inside a string")]
          [else (fail r 'invalid-escape (format "\\~a is not a JSON escape" c) at)])))

  (define (read-hex4 r)
    (let loop ([k 0] [v 0])
      (if (fx= k 4)
          v
          (let* ([c (peek r)]
                 [d (and c (cond
                             [(char<=? #\0 c #\9) (fx- (char->integer c) 48)]
                             [(char<=? #\a c #\f) (fx- (char->integer c) 87)]
                             [(char<=? #\A c #\F) (fx- (char->integer c) 55)]
                             [else #f]))])
            (unless d (fail-here r 'invalid-escape "\\u needs four hexadecimal digits"))
            (advance! r)
            (loop (fx+ k 1) (fx+ (fx* v 16) d))))))

  ;; U is the value of the \u escape that started at offset AT. A high
  ;; surrogate must be followed by a \u escape holding a low one; the pair
  ;; makes one code point. A surrogate on its own is an error, or U+FFFD
  ;; with 'allow-lone-surrogates.
  (define (read-unicode-escape r out at u)
    (define (lone)
      (if (json-reader-lenient-surrogates? r)
          (put-char out #\xFFFD)
          (fail r 'lone-surrogate
                (format "\\u~4,'0X is half of a surrogate pair, without the other half" u)
                at)))
    (cond
      [(fx<= #xD800 u #xDBFF)
       (if (eqv? (peek r) #\\)
           (let ([at2 (offset r)])
             (advance! r)
             (if (eqv? (peek r) #\u)
                 (begin
                   (advance! r)
                   (let ([u2 (read-hex4 r)])
                     (if (fx<= #xDC00 u2 #xDFFF)
                         (put-char out (integer->char
                                         (fx+ #x10000 (fxsll (fx- u #xD800) 10) (fx- u2 #xDC00))))
                         (begin (lone) (read-unicode-escape r out at2 u2)))))
                 ;; Another escape follows: handle it as usual.
                 (begin (lone) (read-escape-body r out at2))))
           (lone))]
      [(fx<= #xDC00 u #xDFFF) (lone)]
      [else (put-char out (integer->char u))]))

  ;; --- numbers --------------------------------------------------------------

  ;; RFC 8259:  -? (0 | [1-9][0-9]*) (. [0-9]+)? ([eE] [+-]? [0-9]+)?
  ;;
  ;; The text is collected in the reader's scratch string, and the digits
  ;; are added up as they go by: the mantissa (all the digits before the
  ;; exponent, while it fits in a fixnum), how many of them follow the
  ;; point, and the exponent.
  ;;
  ;; - No fraction or exponent: an exact integer. A short one is the
  ;;   mantissa itself; a long one goes to string->number.
  ;; - Otherwise a flonum. When the mantissa has at most 15 digits and the
  ;;   power of ten is within 22 of zero, both are exact flonums, so one
  ;;   IEEE multiply or divide gives the correctly rounded result (Clinger's
  ;;   fast path). Anything else goes to string->number, which Chez also
  ;;   rounds correctly. Most real numbers take the fast path.
;; chez-json-9dt.8
  ;; Numbers have two paths. scan-number handles the usual case, a valid
  ;; number that lies wholly in the window, with plain indexes into the
  ;; buffer. When anything is unusual (the number reaches the window's
  ;; end, has too many digits, or breaks the grammar), it returns #f without
  ;; consuming anything, and read-number-carefully reads the number again a
  ;; character at a time and raises the precise error.
  (define (read-number r)
    (or (scan-number r) (read-number-carefully r)))

  (define (scan-number r)
    (let* ([buf (json-reader-buf r)] [n (json-reader-n r)] [start (json-reader-i r)]
           [neg? (char=? (string-ref buf start) #\-)])
      (define (digit-at j)
        (and (fx< j n)
             (let ([c (string-ref buf j)])
               (and (char<=? #\0 c #\9) (fx- (char->integer c) 48)))))
      ;; Digits from J on, added to M, while COUNT (the digits so far) stays
      ;; below fixnum-digits. Returns (values end m count).
      (define (run j m count)
        (let loop ([j j] [m m] [count count])
          (let ([d (digit-at j)])
            (if (and d (fx< count fixnum-digits))
                (loop (fx+ j 1) (fx+ (fx* m 10) d) (fx+ count 1))
                (values j m count)))))
      (let ([j0 (if neg? (fx+ start 1) start)])
        (let ([d0 (digit-at j0)])
          (and d0
               (not (and (fx= d0 0) (digit-at (fx+ j0 1))))   ; leading zero
               (let*-values ([(j m int-digits) (run j0 0 0)]
                             [(frac? j m frac-digits)
                              (if (and (fx< j n) (char=? (string-ref buf j) #\.))
                                  (let-values ([(j2 m2 total) (run (fx+ j 1) m int-digits)])
                                    (values #t j2 m2 (fx- total int-digits)))
                                  (values #f j m 0))])
                 (let ([digits (fx+ int-digits frac-digits)])
                   (and (fx<= digits fixnum-digits)
                        (not (digit-at j))                    ; more digits than counted
                        (not (and frac? (fx= frac-digits 0)))
                        (let-values ([(exp? j e)
                                      (if (and (fx< j n) (memv (string-ref buf j) '(#\e #\E)))
                                          (let* ([sign (and (fx< (fx+ j 1) n) (string-ref buf (fx+ j 1)))]
                                                 [k (if (memv sign '(#\+ #\-)) (fx+ j 2) (fx+ j 1))])
                                            ;; At most 4 exponent digits: the count
                                            ;; starts 4 below run's cap.
                                            (let-values ([(j2 e count) (run k 0 (fx- fixnum-digits 4))])
                                              (if (fx> count (fx- fixnum-digits 4))
                                                  (values #t j2 (if (eqv? sign #\-) (fx- 0 e) e))
                                                  (values #t #f 0))))
                                          (values #f j 0))])
                          (and j
                               (fx< j n)                      ; it may go on after a refill
                               (not (digit-at j))
                               (let ([max (json-reader-max-number r)])
                                 (or (not max) (fx<= (fx- j start) max)))
                               (let ([v (number-value buf start j neg? (or frac? exp?)
                                                      digits m (fx- e frac-digits))])
                                 (and v
                                      (begin (json-reader-i-set! r j) v)))))))))))))

  ;; The value of the number text buf[start..end), given its digits and the
  ;; power of ten that applies to the mantissa M. #f for a flonum that
  ;; overflows (read-number-carefully raises the error).
  (define (number-value buf start end neg? float? digits m power)
    (cond
      [(not float?) (if neg? (fx- 0 m) m)]
      [(and (fx<= digits 15) (fx<= -22 power 22))
       (let* ([x (fixnum->flonum m)]
              [x (if (fx>= power 0)
                     (fl* x (vector-ref exact-powers-of-ten power))
                     (fl/ x (vector-ref exact-powers-of-ten (fx- 0 power))))])
         (if neg? (fl- x) x))]
      [else
       (let ([x (string->number (substring buf start end))])
         (and (flfinite? x) x))]))

  (define (read-number-carefully r)
    (let ([start (offset r)] [len 0] [neg? #f] [float? #f]
          [digits 0] [mantissa 0] [fraction-digits 0] [exponent 0] [exponent-neg? #f])
      (define (take! c)
        (let ([s (json-reader-scratch r)] [max (json-reader-max-number r)])
          (when (and max (fx>= len max))
            (fail r 'number-too-long (format "a number is longer than ~a characters" max) start))
          (when (fx= len (string-length s))
            (let ([bigger (make-string (fx* 2 len))])
              (string-copy! s 0 bigger 0 len)
              (json-reader-scratch-set! r bigger)))
          (string-set! (json-reader-scratch r) len c)
          (set! len (fx+ len 1))
          (advance! r)))
      (define (digit? c) (and c (char<=? #\0 c #\9)))
      (define (digit-value c) (fx- (char->integer c) 48))
      ;; Takes a run of one or more digits; ADD! sees each one.
      (define (digits! what add!)
        (unless (digit? (peek r))
          (fail-here r 'invalid-number (format "expected a digit ~a" what)))
        (let loop ()
          (let ([c (peek r)])
            (when (digit? c) (add! c) (take! c) (loop)))))
      (define (mantissa-digit! c)
        (when (fx< digits fixnum-digits)
          (set! mantissa (fx+ (fx* mantissa 10) (digit-value c))))
        (set! digits (fx+ digits 1)))
      (define (exponent-digit! c)
        ;; Past 100000 the exact value no longer matters: the fast path
        ;; can't apply, and string->number sees the text.
        (when (fx< exponent 100000)
          (set! exponent (fx+ (fx* exponent 10) (digit-value c)))))
      (when (eqv? (peek r) #\-) (set! neg? #t) (take! #\-))
      (let ([c (peek r)])
        (cond
          [(eqv? c #\0)
           (mantissa-digit! c)
           (take! c)
           (when (digit? (peek r))
             (fail r 'leading-zero "a number can't start with 0 followed by more digits" start))]
          [else (digits! "after the minus sign" mantissa-digit!)]))
      (when (eqv? (peek r) #\.)
        (take! #\.)
        (digits! "after the decimal point"
                 (lambda (c) (mantissa-digit! c) (set! fraction-digits (fx+ fraction-digits 1))))
        (set! float? #t))
      (when (memv (peek r) '(#\e #\E))
        (take! (peek r))
        (when (memv (peek r) '(#\+ #\-))
          (set! exponent-neg? (eqv? (peek r) #\-))
          (take! (peek r)))
        (digits! "in the exponent" exponent-digit!)
        (set! float? #t))
      (let ([power (fx- (if exponent-neg? (fx- 0 exponent) exponent) fraction-digits)])
        (cond
          [(not float?)
           (if (fx<= digits fixnum-digits)
               (if neg? (fx- 0 mantissa) mantissa)
               (string->number (substring (json-reader-scratch r) 0 len)))]
          [(and (fx<= digits 15) (fx<= digits fixnum-digits) (fx<= -22 power 22))
           (let* ([m (fixnum->flonum mantissa)]
                  [x (if (fx>= power 0)
                         (fl* m (vector-ref exact-powers-of-ten power))
                         (fl/ m (vector-ref exact-powers-of-ten (fx- 0 power))))])
             (if neg? (fl- x) x))]
          [else
           (let ([x (string->number (substring (json-reader-scratch r) 0 len))])
             (unless (flfinite? x)
               (fail r 'number-out-of-range "the number is too large for a flonum" start))
             x)]))))

  ;; How many decimal digits always fit in a fixnum: 18 on 64-bit Chez.
  (define fixnum-digits
    (let loop ([d 0] [p 10])
      (if (> (- p 1) (most-positive-fixnum)) d (loop (+ d 1) (* p 10)))))

  ;; 1e0 ... 1e22: every one is exactly a flonum.
  (define exact-powers-of-ten
    (list->vector (map (lambda (k) (inexact (expt 10 k))) (iota 23))))

  ;; --- events ---------------------------------------------------------------

  (define (push! r kind)
    (let ([depth (fx+ (json-reader-depth r) 1)] [max (json-reader-max-depth r)])
      (when (and max (> depth max))
        (fail r 'depth-limit (format "more than ~a arrays and objects nested" max)))
      (advance! r)
      (json-reader-depth-set! r depth)
      (json-reader-stack-set! r (cons kind (json-reader-stack r)))))

  (define (pop! r)
    (advance! r)
    (json-reader-depth-set! r (fx- (json-reader-depth r) 1))
    (json-reader-stack-set! r (cdr (json-reader-stack r)))
    (value-done! r))

  ;; After a whole value: what may come next depends on what holds it.
  (define (value-done! r)
    (let ([stack (json-reader-stack r)])
      (json-reader-state-set! r
        (cond
          [(null? stack) 'done]
          [(eq? (car stack) 'array) 'after-element]
          [else 'after-member]))))

  (define (scalar! r v)
    (json-reader-value-set! r v)
    (value-done! r)
    'value)

  ;; A value starts at C (the next character, not consumed; #f at the end).
  (define (start-value r c)
    (case c
      [(#\{) (push! r 'object) (json-reader-state-set! r 'first-key) 'start-object]
      [(#\[) (push! r 'array) (json-reader-state-set! r 'first-element) 'start-array]
      [(#\") (scalar! r (read-string r))]
      [(#\t) (scalar! r (read-literal r "true" #t))]
      [(#\f) (scalar! r (read-literal r "false" #f))]
      [(#\n) (scalar! r (read-literal r "null" 'null))]
      [(#\- #\0 #\1 #\2 #\3 #\4 #\5 #\6 #\7 #\8 #\9) (scalar! r (read-number r))]
      [(#f) (fail r 'unexpected-end "the input ended where a value should be")]
      [(#\') (fail r 'unexpected-character "JSON strings use double quotes, not single quotes")]
      [(#\/) (fail r 'unexpected-character "JSON has no comments")]
      [else (fail r 'unexpected-character
                  (format "unexpected ~a where a value should be" (describe c)))]))

  ;; A key starts at C. Reads it and the colon after it.
  (define (start-key r c)
    (case c
      [(#\")
       (json-reader-key-offset-set! r (offset r))
       (json-reader-key-line-set! r (json-reader-line r))
       (json-reader-key-line-start-set! r (json-reader-line-start r))
       (let ([key (read-string r)])
         (unless (eqv? (skip-whitespace r) #\:)
           (fail-here r 'unexpected-character "expected ':' after the key"))
         (advance! r)
         (json-reader-value-set! r key)
         (json-reader-state-set! r 'value)
         'key)]
      [(#\}) (fail r 'unexpected-character "a comma must be followed by another member")]
      [(#f) (fail r 'unexpected-end "the input ended inside an object")]
      [(#\') (fail r 'unexpected-character "JSON keys use double quotes, not single quotes")]
      [else (fail r 'unexpected-character
                  (format "unexpected ~a where a key should be" (describe c)))]))

  ;; After a value inside a container: a comma or the closing bracket.
  (define (after-value r c close what)
    (cond
      [(eqv? c #\,)
       (advance! r)
       (let ([c (skip-whitespace r)])
         (if (eqv? close #\])
             (if (eqv? c #\])
                 (fail r 'unexpected-character "a comma must be followed by another element")
                 (start-value r c))
             (start-key r c)))]
      [(eqv? c close) (pop! r) (if (eqv? close #\]) 'end-array 'end-object)]
      [(not c) (fail r 'unexpected-end (format "the input ended inside ~a" what))]
      [else (fail r 'unexpected-character
                  (format "expected ',' or '~a', not ~a" close (describe c)))]))

  ;; Consumes the end of an NDJSON line: blanks, then LF or the end.
  ;; chez-json-9dt.10
  ;; With 'max-input-size, ndjson-read lets the window run one character
  ;; past the line's limit, for the LF (or whatever ends a number at the
  ;; limit); this checks the line itself.
  (define (finish-line! r)
    (let ([c (skip-blanks r)] [limit (json-reader-limit-at r)])
      (when (and limit (> (offset r) (- limit 1)))
        (line-too-long r))
      (cond
        [(not c) (void)]
        [(char=? c #\newline) (newline! r)]
        [else (fail r 'trailing-characters "an NDJSON line must hold exactly one value")]))
    (json-reader-state-set! r 'value))

  ;; The next event. Doesn't sync the port: the public procedures do.
  (define (next-event r)
    (case (json-reader-state r)
      [(value)
       (let ([c (skip-whitespace r)])
         (if (and (not c) (json-reader-ndjson? r) (fx= (json-reader-depth r) 0))
             (begin (json-reader-state-set! r 'eof) (eof-object))
             (start-value r c)))]
      [(first-element)
       (let ([c (skip-whitespace r)])
         (if (eqv? c #\])
             (begin (pop! r) 'end-array)
             (start-value r c)))]
      [(after-element) (after-value r (skip-whitespace r) #\] "an array")]
      [(first-key)
       (let ([c (skip-whitespace r)])
         (if (eqv? c #\})
             (begin (pop! r) 'end-object)
             (start-key r c)))]
      [(after-member) (after-value r (skip-whitespace r) #\} "an object")]
      [(done)
       (if (json-reader-ndjson? r)
           (begin (finish-line! r) (next-event r))
           (let ([c (skip-whitespace r)])
             (when c
               (fail r 'trailing-characters
                     (format "unexpected ~a after the JSON value" (describe c))))
             (json-reader-state-set! r 'eof)
             (eof-object)))]
      [else (eof-object)]))

  ;; --- building values ------------------------------------------------------

  ;; A container being built. ITEMS: for an array, the elements so far,
  ;; last first; for an alist object, the (key . value) pairs, last first;
  ;; for a hashtable object, the hashtable. KEY is the key waiting for its
  ;; value, and SEEN what the duplicate check found for it: #f, or the pair
  ;; (alist) or #t (hashtable) already holding the key. INDEX maps keys to
  ;; their pairs once an alist object grows past a few members.
  (define-record-type frame
    (fields kind (mutable items) (mutable count) (mutable key) (mutable seen) (mutable index)))

  (define small-object 8)

  (define (new-frame r kind)
    (make-frame kind
                (if (and (eq? kind 'object) (eq? (json-reader-object-kind r) 'hashtable))
                    (make-hashtable string-hash string=?)
                    '())
                0 #f #f #f))

  ;; A key arrived: check it against the members so far.
  (define (note-key! r f key)
    (let* ([policy (json-reader-duplicates r)]
           [items (frame-items f)]
           [seen (cond
                   [(eq? policy 'keep) #f]
                   [(hashtable? items) (hashtable-contains? items key)]
                   [(frame-index f) => (lambda (index) (hashtable-ref index key #f))]
                   [else (assoc key items)])])
      (when (and seen (eq? policy 'error))
        (fail-at-key r 'duplicate-key (format "the key ~s appears twice in an object" key)))
      (frame-key-set! f key)
      (frame-seen-set! f seen)))

  (define (add! r f v)
    (let ([items (frame-items f)] [seen (frame-seen f)])
      (cond
        [(eq? (frame-kind f) 'array)
         (frame-items-set! f (cons v items))
         (frame-count-set! f (fx+ (frame-count f) 1))]
        [(hashtable? items)
         (unless (and seen (eq? (json-reader-duplicates r) 'first))
           (hashtable-set! items (frame-key f) v))]
        [seen
         ;; 'last keeps the first position and takes the new value.
         (when (eq? (json-reader-duplicates r) 'last) (set-cdr! seen v))]
        [else
         (let ([pair (cons (frame-key f) v)] [count (fx+ (frame-count f) 1)])
           (frame-items-set! f (cons pair items))
           (frame-count-set! f count)
           (unless (eq? (json-reader-duplicates r) 'keep)
             (cond
               [(frame-index f) => (lambda (index) (hashtable-set! index (car pair) pair))]
               [(fx> count small-object)
                (let ([index (make-hashtable string-hash string=?)])
                  (for-each (lambda (p) (hashtable-set! index (car p) p)) (frame-items f))
                  (frame-index-set! f index))])))])))

  (define (finish-frame f)
    (let ([items (frame-items f)])
      (cond
        [(eq? (frame-kind f) 'array)
         ;; The elements are last first: fill the vector from the end.
         (let ([v (make-vector (frame-count f))])
           (let loop ([k (fx- (frame-count f) 1)] [items items])
             (unless (null? items)
               (vector-set! v k (car items))
               (loop (fx- k 1) (cdr items))))
           v)]
        [(hashtable? items) items]
        [else (reverse items)])))

  (define (decode r v)
    (let ([decoder (json-reader-decoder r)])
      (if decoder (decoder v) v)))

  ;; Reads the next whole value from the events.
  (define (read-tree r) (build r '()))

  ;; FRAMES are the containers being built, innermost first. build and
  ;; complete call each other in tail position, so the Scheme stack stays
  ;; flat however deep the input is.
  (define (build r frames)
    (let ([event (next-event r)])
      (case event
        [(start-array start-object)
         (build r (cons (new-frame r (if (eq? event 'start-array) 'array 'object)) frames))]
        [(key)
         (when (null? frames) (not-at-value))
         (note-key! r (car frames) (json-reader-value r))
         (build r frames)]
        [(value) (complete r (decode r (json-reader-value r)) frames)]
        [(end-array end-object)
         (when (null? frames) (not-at-value))
         (complete r (decode r (finish-frame (car frames))) (cdr frames))]
        [else (fail r 'unexpected-end "the input ended where a value should be")])))

  ;; V is a whole value: add it to the innermost container, or return it.
  (define (complete r v frames)
    (if (null? frames)
        v
        (begin (add! r (car frames) v) (build r frames))))

  ;; json-reader-read-value was called where an array or object ends.
  (define (not-at-value)
    (assertion-violation 'json-reader-read-value
      "the reader is not at the start of a value"))

  ;; --- public procedures ----------------------------------------------------

  (define (make-json-reader port . options)
    (new-reader 'make-json-reader port options #f))

  (define (json-reader-next r)
    (check-usable! r 'json-reader-next) ; chez-json-9dt.10
    (resume! r)
    (let ([event (next-event r)])
      (sync! r)
      event))

  ;; Reads the next whole value. Between events, it reads the value that
  ;; starts next: after a key, that key's value.
  ;; chez-json-9dt.10
  ;; Where an array or object ends, or an object needs a key, there is no
  ;; value to read: refuse before consuming anything.
  (define (json-reader-read-value r)
    (check-usable! r 'json-reader-read-value)
    (resume! r)
    (case (json-reader-state r)
      [(first-key after-member) (sync! r) (not-at-value)]
      [(first-element after-element)
       (when (eqv? (skip-whitespace r) #\]) (sync! r) (not-at-value))])
    (let ([v (read-tree r)])
      (sync! r)
      v))

  (define (json-reader-column r) (+ 1 (- (offset r) (json-reader-line-start r))))
  (define (json-reader-offset r) (offset r))

  ;; One whole document, then only whitespace to the end.
  (define (read-document r)
    (let ([v (read-tree r)])
      (next-event r)
      (sync! r)
      v))

  (define (json-read-port port . options)
    (read-document (new-reader 'json-read-port port options #f)))

  (define (json-read-string s . options)
    (unless (string? s) (assertion-violation 'json-read-string "not a string" s))
    (read-document (new-reader 'json-read-string (open-string-input-port s) options #f)))

  (define (json-read-bytevector bv . options)
    (unless (bytevector? bv) (assertion-violation 'json-read-bytevector "not a bytevector" bv))
    (read-document (new-reader 'json-read-bytevector (open-bytevector-input-port bv) options #f)))

  ;; chez-json-9dt.8
  ;; The file is closed when the read returns or raises. Not with
  ;; dynamic-wind: Chez engines (which chun's test runner uses) suspend a
  ;; computation by leaving its dynamic extent, and that would close the
  ;; file in the middle of the read.
  (define (json-read-file path . options)
    (let ([port (open-file-input-port path)])
      (let ([v (guard (e [#t (close-port port) (raise e)])
                 (read-document (new-reader 'json-read-file port options #f)))])
        (close-port port)
        v)))

  (define (make-ndjson-reader port . options)
    (new-reader 'make-ndjson-reader port options #t))

  ;; The next line's value, or the eof object. Blank lines are skipped.
  ;; 'max-input-size counts each line from the end of the one before.
  (define (ndjson-read r)
    (unless (json-reader-ndjson? r)
      (assertion-violation 'ndjson-read "not an NDJSON reader" r))
    (check-usable! r 'ndjson-read)
    (let ([max (json-reader-max-input r)])
      (when max (json-reader-limit-at-set! r (+ (offset r) max 1))))
    (resume! r)
    (when (eq? (json-reader-state r) 'done) (finish-line! r))
    (let ([v (if (eq? (json-reader-state r) 'eof)
                 (eof-object)
                 (let ([c (skip-whitespace r)])
                   (if c
                       (let ([v (read-tree r)]) (finish-line! r) v)
                       (begin (json-reader-state-set! r 'eof) (eof-object)))))])
      (sync! r)
      v)))
