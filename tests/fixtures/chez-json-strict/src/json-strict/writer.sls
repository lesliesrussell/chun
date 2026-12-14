;; chez-json-9dt.3
;; (json-strict writer): Scheme values to JSON text.
;;
;;   (json->string value)                 compact text
;;   (json->string value 'pretty)         indented text (2 spaces; 'indent n)
;;   (json-write value port ...)          the same, to a textual port
;;   (json->bytevector value ...)         the same, as UTF-8 bytes
;;   (ndjson-write value port ...)        one compact line and a newline
;;
;; and a streaming writer, for documents too big to build first:
;;
;;   (define w (make-json-writer port 'pretty))
;;   (json-writer-start-object w)
;;   (json-writer-key w "items")
;;   (json-writer-start-array w)
;;   (json-writer-value w 1) ...
;;   (json-writer-end-array w)
;;   (json-writer-end-object w)
;;   (json-writer-finish w)
;;
;; Options: 'indent n (pretty only, default 2), 'ascii-only #t (escape every
;; non-ASCII character as \uXXXX), 'non-finite 'error|'null (what NaN and
;; the infinities become), 'encoder proc (D9), 'max-depth n (default 512;
;; this also stops a value that contains itself).
(library (json-strict writer)
  (export json->string json-write json->bytevector ndjson-write
          make-json-writer json-writer?
          json-writer-start-object json-writer-end-object
          json-writer-start-array json-writer-end-array
          json-writer-key json-writer-value json-writer-finish
          flonum->json-string)
  (import (chezscheme) (json-strict core))

  ;; --- configuration --------------------------------------------------------

  (define write-spec
    `((indent 2 ,check-index)
      (ascii-only #f ,check-boolean)
      (non-finite error ,(check-one-of 'error 'null))
      (encoder #f ,check-procedure)
      (max-depth 512 ,check-limit)))

  ;; Everything a write needs, made once per call.
  (define-record-type config
    (fields (mutable who) port pretty? indent ascii? non-finite encoder max-depth
            (mutable spaces)       ; cached indentation strings, by level
            digits))               ; scratch for write-fixnum

  (define (make-config* who port args)
    (let-values ([(style rest) (split-style args 'compact)])
      (let ([o (parse-options who rest write-spec)])
        (unless (and (output-port? port) (textual-port? port))
          (assertion-violation who "not a textual output port" port))
        (make-config who port (eq? style 'pretty) (option-ref o 'indent)
                     (option-ref o 'ascii-only) (option-ref o 'non-finite)
                     (option-ref o 'encoder) (option-ref o 'max-depth)
                     (vector "")
                     (make-string (+ 2 (string-length (number->string (most-negative-fixnum)))))))))

  (define (fail cfg type message value)
    (raise-serialize-error (config-who cfg) type message value))

  ;; --- layout ---------------------------------------------------------------

  ;; In pretty mode: a newline, then indentation for LEVEL. Nothing in compact.
  (define (newline-indent cfg level)
    (when (config-pretty? cfg)
      (let ([port (config-port cfg)])
        (put-char port #\newline)
        (put-string port (spaces-for cfg level)))))

  (define (spaces-for cfg level)
    (let ([v (config-spaces cfg)])
      (if (fx< level (vector-length v))
          (vector-ref v level)
          (let ([nv (make-vector (fx* 2 (fx+ level 1)) #f)])
            (do ([i 0 (fx+ i 1)]) ((fx= i (vector-length nv)))
              (vector-set! nv i (make-string (fx* i (config-indent cfg)) #\space)))
            (config-spaces-set! cfg nv)
            (vector-ref nv level)))))

  (define (check-depth cfg depth value)
    (let ([max (config-max-depth cfg)])
      (when (and max (> depth max))
        (fail cfg 'depth-limit
              (format "more than ~a arrays and objects nested (does the value contain itself?)" max)
              value))))

  ;; --- values ---------------------------------------------------------------

  ;; Writes V, which is inside DEPTH open arrays and objects. ENCODE? is #f
  ;; for a value the encoder just returned, so a bad encoder can't loop.
  (define (write-value cfg v depth encode?)
    (let ([port (config-port cfg)])
      (cond
        [(string? v) (write-string-literal cfg v)]
        [(fixnum? v) (write-fixnum cfg v)]
        [(eq? v #t) (put-string port "true")]
        [(eq? v #f) (put-string port "false")]
        [(eq? v 'null) (put-string port "null")]
        [(flonum? v) (write-flonum cfg v)]
        [(vector? v) (write-array cfg v depth)]
        [(null? v) (put-string port "{}")]
        [(pair? v) (write-alist cfg v depth)]
        [(hashtable? v) (write-hashtable cfg v depth)]
        [(and (integer? v) (exact? v)) (put-string port (number->string v))]
        [(and encode? (config-encoder cfg))
         => (lambda (encoder) (write-value cfg (encoder v) depth #f))]
        [(number? v)
         (fail cfg 'unsupported-value
               "JSON numbers are exact integers or flonums; convert with inexact" v)]
        [(symbol? v)
         (fail cfg 'unsupported-value "the only symbol JSON has is null" v)]
        [else (fail cfg 'unsupported-value "no JSON representation" v)])))

;; chez-json-9dt.8
  ;; Digits straight into a scratch string, about 3x faster than
  ;; number->string. Works on the negative value, so the most negative
  ;; fixnum, whose negation isn't a fixnum, is fine.
  (define (write-fixnum cfg n)
    (let* ([buf (config-digits cfg)] [end (string-length buf)])
      (let loop ([m (if (fx< n 0) n (fx- 0 n))] [k end])
        (let ([k (fx- k 1)])
          (string-set! buf k (integer->char (fx- 48 (fxremainder m 10))))
          (let ([m (fxquotient m 10)])
            (if (fx= m 0)
                (if (fx< n 0)
                    (let ([k (fx- k 1)])
                      (string-set! buf k #\-)
                      (put-string (config-port cfg) buf k (fx- end k)))
                    (put-string (config-port cfg) buf k (fx- end k)))
                (loop m k)))))))

  (define (write-flonum cfg x)
    (let ([port (config-port cfg)])
      (cond
        [(flfinite? x) (put-string port (flonum->json-string x))]
        [(eq? (config-non-finite cfg) 'null) (put-string port "null")]
        [else (fail cfg 'non-finite-number
                    "JSON has no NaN or infinities (option 'non-finite 'null writes null)" x)])))

  ;; The shortest text that reads back as X. Chez's number->string already
  ;; gives that, but writes subnormals with a precision suffix, as in
  ;; 5e-324|1, which isn't JSON; the digits before the bar are the shortest
  ;; ones, so the suffix is dropped.
  (define (flonum->json-string x)
    (let* ([s (number->string x)] [n (string-length s)])
      (let loop ([i 0])
        (cond
          [(fx= i n) s]
          [(char=? (string-ref s i) #\|) (substring s 0 i)]
          [else (loop (fx+ i 1))]))))

  (define (write-array cfg v depth)
    (let ([port (config-port cfg)] [n (vector-length v)] [inner (fx+ depth 1)])
      (check-depth cfg inner v)
      (if (fx= n 0)
          (put-string port "[]")
          (begin
            (put-char port #\[)
            (do ([i 0 (fx+ i 1)]) ((fx= i n))
              (unless (fx= i 0) (put-char port #\,))
              (newline-indent cfg inner)
              (write-value cfg (vector-ref v i) inner #t))
            (newline-indent cfg depth)
            (put-char port #\])))))

  ;; A list is an object: every element must be a (key . value) pair.
  (define (write-alist cfg v depth)
    (unless (list? v)
      (fail cfg 'unsupported-value "an object's association list must be a proper list" v))
    (write-members cfg v depth v))

  ;; MEMBERS is a list of (key . value) pairs; ORIGINAL is for error messages.
  (define (write-members cfg members depth original)
    (let ([port (config-port cfg)] [inner (fx+ depth 1)])
      (check-depth cfg inner original)
      (put-char port #\{)
      (let loop ([ms members] [first? #t])
        (unless (null? ms)
          (let ([m (car ms)])
            (unless (pair? m)
              (fail cfg 'unsupported-value
                    "a list is written as an object, so each element must be a (key . value) pair; use a vector for an array"
                    m))
            (unless first? (put-char port #\,))
            (newline-indent cfg inner)
            (write-key cfg (car m))
            (write-value cfg (cdr m) inner #t)
            (loop (cdr ms) #f))))
      ;; chez-json-9dt.10
      (unless (null? members) (newline-indent cfg depth))
      (put-char port #\})))

  (define (key->string cfg k)
    (cond
      [(string? k) k]
      [(symbol? k) (symbol->string k)]
      [else (fail cfg 'invalid-key "an object key must be a string or a symbol" k)]))

  ;; A key and its colon (and a space, when pretty).
  (define (write-key cfg k)
    (write-string-literal cfg (key->string cfg k))
    (put-char (config-port cfg) #\:)
    (when (config-pretty? cfg) (put-char (config-port cfg) #\space)))

  ;; Hashtables have no order, so keys are written sorted: the same table
  ;; always gives the same text.
  (define (write-hashtable cfg h depth)
    (let-values ([(keys values) (hashtable-entries h)])
      (let* ([members (map (lambda (k v) (cons (key->string cfg k) v))
                           (vector->list keys) (vector->list values))]
             [sorted (list-sort (lambda (a b) (string<? (car a) (car b))) members)])
        (let loop ([ms sorted])
          (when (and (pair? ms) (pair? (cdr ms)))
            (when (string=? (caar ms) (caadr ms))
              (fail cfg 'duplicate-key "two keys of a hashtable have the same text" (caar ms)))
            (loop (cdr ms))))
        (write-members cfg sorted depth h))))

  ;; --- strings --------------------------------------------------------------

  ;; Writes S in quotes. Runs of characters that need no escape go out with
  ;; one put-string.
  (define (write-string-literal cfg s)
    (let ([port (config-port cfg)] [n (string-length s)] [ascii? (config-ascii? cfg)])
      (put-char port #\")
      (let loop ([start 0] [i 0])
        (if (fx= i n)
            (put-string port s start (fx- i start))
            (let* ([c (string-ref s i)] [code (char->integer c)])
              (if (or (fx< code #x20) (char=? c #\") (char=? c #\\)
                      (and ascii? (fx>= code #x7f)))
                  (begin
                    (put-string port s start (fx- i start))
                    (write-escape port c code)
                    (loop (fx+ i 1) (fx+ i 1)))
                  (loop start (fx+ i 1))))))
      (put-char port #\")))

  (define (write-escape port c code)
    (case c
      [(#\") (put-string port "\\\"")]
      [(#\\) (put-string port "\\\\")]
      [(#\backspace) (put-string port "\\b")]
      [(#\page) (put-string port "\\f")]
      [(#\newline) (put-string port "\\n")]
      [(#\return) (put-string port "\\r")]
      [(#\tab) (put-string port "\\t")]
      [else
       (if (fx< code #x10000)
           (write-u-escape port code)
           ;; Outside the Basic Multilingual Plane: a UTF-16 surrogate pair.
           (let ([v (fx- code #x10000)])
             (write-u-escape port (fx+ #xD800 (fxsrl v 10)))
             (write-u-escape port (fx+ #xDC00 (fxand v #x3FF)))))]))

  (define hex-digits "0123456789abcdef")
  (define (write-u-escape port code)
    (put-string port "\\u")
    (do ([shift 12 (fx- shift 4)]) ((fx< shift 0))
      (put-char port (string-ref hex-digits (fxand (fxsrl code shift) #xF)))))

  ;; --- whole values ---------------------------------------------------------

  (define (json-write value port . options)
    (write-value (make-config* 'json-write port options) value 0 #t))

  (define (json->string value . options)
    (let-values ([(port extract) (open-string-output-port)])
      (write-value (make-config* 'json->string port options) value 0 #t)
      (extract)))

  (define (json->bytevector value . options)
    (string->utf8 (apply json->string value options)))

  ;; One value as one line of newline-delimited JSON: always compact, then LF.
  (define (ndjson-write value port . options)
    (when (and (pair? options) (memq (car options) '(compact pretty)))
      (assertion-violation 'ndjson-write "an NDJSON line is always compact" (car options)))
    (write-value (make-config* 'ndjson-write port options) value 0 #t)
    (put-char port #\newline))

  ;; --- streaming writer -----------------------------------------------------

  ;; One open array or object. COUNT is how many values it holds so far;
  ;; KEY? is #t between an object's key and its value.
  (define-record-type frame
    (fields kind (mutable count) (mutable key?)))

  ;; chez-json-9dt.10
  ;; BROKEN? is set once a value fails partway: the port may already hold a
  ;; comma or part of the value, so the document can't be completed, and
  ;; later calls refuse. Misuse and bad keys are caught before anything is
  ;; written, so they leave the writer usable.
  (define-record-type (json-writer make-writer json-writer?)
    (fields config (mutable stack) (mutable done?) (mutable broken?)))

  (define (make-json-writer port . options)
    (make-writer (make-config* 'make-json-writer port options) '() #f #f))

  (define (check-usable! w who)
    (when (json-writer-broken? w)
      (misuse who "an earlier value failed partway, so this writer's output is incomplete"))
    (config-who-set! (json-writer-config w) who))

  ;; Runs BODY as the call WHO; an error other than misuse breaks the writer.
  (define-syntax with-writer
    (syntax-rules ()
      [(_ w who body ...)
       (begin
         (check-usable! w who)
         (guard (e [(not (assertion-violation? e)) (json-writer-broken?-set! w #t) (raise e)])
           body ...))]))

  (define (misuse who message . irritants)
    (apply assertion-violation who message irritants))

  (define (depth-of w) (length (json-writer-stack w)))

  ;; Writes what goes before a value at the current position: a comma and
  ;; indentation inside an array, nothing after an object's key.
  (define (before-value! w who)
    (let ([stack (json-writer-stack w)] [cfg (json-writer-config w)])
      (cond
        [(null? stack)
         (when (json-writer-done? w) (misuse who "the document already has its value"))]
        [(eq? (frame-kind (car stack)) 'array)
         (let ([f (car stack)])
           (unless (fx= (frame-count f) 0) (put-char (config-port cfg) #\,))
           (newline-indent cfg (length stack))
           (frame-count-set! f (fx+ (frame-count f) 1)))]
        [else
         (let ([f (car stack)])
           (unless (frame-key? f) (misuse who "a value inside an object needs a key first"))
           (frame-key?-set! f #f)
           (frame-count-set! f (fx+ (frame-count f) 1)))])))

  (define (after-value! w)
    (when (null? (json-writer-stack w)) (json-writer-done?-set! w #t)))

  (define (start! w who kind open)
    (before-value! w who)
    (let ([cfg (json-writer-config w)] [depth (fx+ (depth-of w) 1)])
      (check-depth cfg depth kind)
      (put-char (config-port cfg) open)
      (json-writer-stack-set! w (cons (make-frame kind 0 #f) (json-writer-stack w)))))

  (define (end! w who kind close)
    (let ([stack (json-writer-stack w)] [cfg (json-writer-config w)])
      (unless (and (pair? stack) (eq? (frame-kind (car stack)) kind))
        (misuse who (format "no open ~a to end" kind)))
      (when (frame-key? (car stack)) (misuse who "the last key has no value"))
      (json-writer-stack-set! w (cdr stack))
      (unless (fx= (frame-count (car stack)) 0)
        (newline-indent cfg (length (cdr stack))))
      (put-char (config-port cfg) close)
      (after-value! w)))

  ;; chez-json-9dt.10
  (define (json-writer-start-object w)
    (with-writer w 'json-writer-start-object (start! w 'json-writer-start-object 'object #\{)))
  (define (json-writer-start-array w)
    (with-writer w 'json-writer-start-array (start! w 'json-writer-start-array 'array #\[)))
  (define (json-writer-end-object w)
    (with-writer w 'json-writer-end-object (end! w 'json-writer-end-object 'object #\})))
  (define (json-writer-end-array w)
    (with-writer w 'json-writer-end-array (end! w 'json-writer-end-array 'array #\])))

  ;; chez-json-9dt.10
  ;; The key is checked before anything is written.
  (define (json-writer-key w key)
    (check-usable! w 'json-writer-key)
    (let ([stack (json-writer-stack w)] [cfg (json-writer-config w)])
      (unless (and (pair? stack) (eq? (frame-kind (car stack)) 'object))
        (misuse 'json-writer-key "a key must be inside an object" key))
      (let ([f (car stack)] [text (key->string cfg key)])
        (when (frame-key? f) (misuse 'json-writer-key "the last key has no value" key))
        (unless (fx= (frame-count f) 0) (put-char (config-port cfg) #\,))
        (newline-indent cfg (length stack))
        (write-key cfg text)
        (frame-key?-set! f #t))))

  ;; Any JSON value, including whole arrays and objects.
  (define (json-writer-value w value)
    (with-writer w 'json-writer-value
      (before-value! w 'json-writer-value)
      (write-value (json-writer-config w) value (depth-of w) #t)
      (after-value! w)))

  ;; Checks that the document is complete, and flushes the port.
  (define (json-writer-finish w)
    (check-usable! w 'json-writer-finish)
    (unless (null? (json-writer-stack w))
      (misuse 'json-writer-finish "arrays or objects are still open"))
    (unless (json-writer-done? w)
      (misuse 'json-writer-finish "nothing was written"))
    (flush-output-port (config-port (json-writer-config w)))))
