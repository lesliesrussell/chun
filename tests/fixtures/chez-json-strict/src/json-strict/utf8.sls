;; chez-json-9dt.4
;; (json-strict utf8): a strict UTF-8 decoding port.
;;
;;   (open-utf8-input-port binary-port) => textual input port
;;
;; Why not Chez's own transcoder: in 'raise mode it is strict, but when a
;; chunk holds a bad byte it fails the whole chunk, so the error can't say
;; where the byte is. This port hands out every good character before the
;; bad one, then raises an &utf8-error that carries the byte offset. The
;; reader turns that into a parse error with line and column.
;;
;; It refuses what RFC 3629 refuses: bytes C0, C1 and F5-FF, a continuation
;; byte where a sequence should start, overlong forms, encoded surrogates
;; (ED A0-BF), code points above U+10FFFF and sequences cut short. One byte
;; order mark (EF BB BF) at the very start is skipped. Closing the textual
;; port closes the binary port.
(library (json-strict utf8)
  (export open-utf8-input-port
          &utf8-error utf8-error? utf8-error-byte-offset)
  (import (chezscheme))

  (define-condition-type &utf8-error &error
    make-utf8-error utf8-error?
    (byte-offset utf8-error-byte-offset))

  (define chunk-size 65536)

  (define (open-utf8-input-port bin)
    (let ([buf (make-bytevector chunk-size)]
          [start 0]            ; next unread byte in buf
          [end 0]              ; end of the bytes read into buf
          [consumed 0]         ; bytes that came before buf[0]
          [eof? #f]
          [at-start? #t])

      ;; Moves the unread bytes to the front of buf and reads more.
      ;; Returns #f when the binary port has no more.
      (define (fill!)
        (unless eof?
          (let ([left (fx- end start)])
            (bytevector-copy! buf start buf 0 left)
            (set! consumed (+ consumed start))
            (set! start 0)
            (set! end left)
            (let ([got (get-bytevector-some! bin buf end (fx- chunk-size end))])
              (if (eof-object? got)
                  (set! eof? #t)
                  (set! end (fx+ end got))))))
        (not eof?))

      ;; Makes sure N bytes are unread, if the input has them.
      (define (ensure! n)
        (let loop ()
          (when (and (fx< (fx- end start) n) (not eof?))
            (fill!)
            (loop)))
        (fx>= (fx- end start) n))

      (define (fail what)
        (let ([at (+ consumed start)])
          (raise (condition
                   (make-utf8-error at)
                   (make-message-condition
                     (if (fx< start end)
                         (format "~a: byte #x~2,'0X at byte offset ~a" what
                                 (bytevector-u8-ref buf start) at)
                         (format "~a at byte offset ~a" what at)))))))

      ;; chez-json-9dt.10
      ;; Only an #xEF first byte waits for three bytes: a stream whose
      ;; first chunk is shorter must not block here.
      (define (skip-bom!)
        (set! at-start? #f)
        (when (and (ensure! 1)
                   (fx= (bytevector-u8-ref buf start) #xEF)
                   (ensure! 3)
                   (fx= (bytevector-u8-ref buf start) #xEF)
                   (fx= (bytevector-u8-ref buf (fx+ start 1)) #xBB)
                   (fx= (bytevector-u8-ref buf (fx+ start 2)) #xBF))
          (set! start (fx+ start 3))))

      (define (cont? b) (fx= (fxand b #xC0) #x80))

      ;; Decodes the sequence of length N at start, whose second byte must
      ;; lie in [LO, HI]. Returns the code point, or #f if it is invalid.
      (define (decode n lo hi)
        (let ([b0 (bytevector-u8-ref buf start)]
              [b1 (bytevector-u8-ref buf (fx+ start 1))])
          (and (fx<= lo b1 hi)
               (case n
                 [(2) (fxior (fxsll (fxand b0 #x1F) 6) (fxand b1 #x3F))]
                 [(3) (let ([b2 (bytevector-u8-ref buf (fx+ start 2))])
                        (and (cont? b2)
                             (fxior (fxsll (fxand b0 #x0F) 12) (fxsll (fxand b1 #x3F) 6)
                                    (fxand b2 #x3F))))]
                 [else (let ([b2 (bytevector-u8-ref buf (fx+ start 2))]
                             [b3 (bytevector-u8-ref buf (fx+ start 3))])
                         (and (cont? b2) (cont? b3)
                              (fxior (fxsll (fxand b0 #x07) 18) (fxsll (fxand b1 #x3F) 12)
                                     (fxsll (fxand b2 #x3F) 6) (fxand b3 #x3F))))]))))

      ;; chez-json-9dt.11
      ;; Copies the run of ASCII bytes at start into STR at S+K, stopping
      ;; at a non-ASCII byte, the end of buf, or COUNT characters. Returns
      ;; the new K. Indices stay local, and start is set once per run:
      ;; most JSON is ASCII, and this loop is where the time goes.
      ;; The three unchecked ($primitive 3) operations make it three times faster,
      ;; and each is safe by construction: j < stop <= end <= the length of
      ;; buf; the port gives STR room for S+COUNT characters and the run
      ;; writes at most COUNT-K of them from S+K; and B < #x80 is a char.
      (define (ascii-run! str s k count)
        (let ([stop (fxmin end (fx+ start (fx- count k)))] [shift (fx- (fx+ s k) start)])
          (let loop ([j start])
            (if (fx< j stop)
                (let ([b (($primitive 3 bytevector-u8-ref) buf j)])
                  (if (fx< b #x80)
                      (begin
                        (($primitive 3 string-set!) str (fx+ j shift) (($primitive 3 integer->char) b))
                        (loop (fx+ j 1)))
                      (let ([k (fx+ k (fx- j start))]) (set! start j) k)))
                (let ([k (fx+ k (fx- j start))]) (set! start j) k)))))

      ;; The custom port's read!: up to COUNT characters into STR at S.
      ;; Returns how many; 0 means the end. A bad sequence ends the batch
      ;; early, so the characters before it are delivered first, and the
      ;; next call raises.
      ;; chez-json-9dt.10
      ;; Once it has a character, it never waits on the binary port for
      ;; more: on a socket or pipe, the rest may not come until the reader
      ;; has answered. It returns what it has instead.
      (define (read! str s count)
        (when at-start? (skip-bom!))
        (let loop ([k 0])
          (cond
            [(fx= k count) k]
            [(fx= start end) (if (and (fx= k 0) (fill!)) (loop k) k)]
            [else
             (let ([b0 (bytevector-u8-ref buf start)])
               (if (fx< b0 #x80)
                   (loop (ascii-run! str s k count)) ; chez-json-9dt.11
                   (let-values ([(n lo hi)
                                 (cond
                                   [(fx<= #xC2 b0 #xDF) (values 2 #x80 #xBF)]
                                   [(fx= b0 #xE0) (values 3 #xA0 #xBF)]
                                   [(fx= b0 #xED) (values 3 #x80 #x9F)]
                                   [(fx<= #xE1 b0 #xEF) (values 3 #x80 #xBF)]
                                   [(fx= b0 #xF0) (values 4 #x90 #xBF)]
                                   [(fx<= #xF1 b0 #xF3) (values 4 #x80 #xBF)]
                                   [(fx= b0 #xF4) (values 4 #x80 #x8F)]
                                   [else (values #f 0 0)])])
                     (cond
                       [(fx> k 0) ; deliver what we have if this one is bad
                        (let ([code (and n (fx>= (fx- end start) n) (decode n lo hi))])
                          (if code
                              (begin
                                (string-set! str (fx+ s k) (integer->char code))
                                (set! start (fx+ start n))
                                (loop (fx+ k 1)))
                              k))]
                       [(not n) (fail "invalid UTF-8")]
                       [(not (ensure! n)) (fail "UTF-8 sequence cut short")]
                       [(decode n lo hi)
                        => (lambda (code)
                             (string-set! str (fx+ s k) (integer->char code))
                             (set! start (fx+ start n))
                             (loop (fx+ k 1)))]
                       [else (fail "invalid UTF-8")]))))])))

      (parameterize ([custom-port-buffer-size chunk-size])
        (make-custom-textual-input-port "utf-8" read! #f #f
          (lambda () (close-port bin)))))))
