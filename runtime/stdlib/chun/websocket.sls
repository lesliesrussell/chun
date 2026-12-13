(library (chun websocket)
  (export websocket-upgrade websocket-send! websocket-ping! websocket-close!
          make-websocket-rooms websocket-subscribe! websocket-unsubscribe!
          websocket-publish!)
  (import (chezscheme) (chun http) (chun io))

  (define sha1 (foreign-procedure "SHA1" (u8* size_t u8*) void*))
  (define encode-base64 (foreign-procedure "EVP_EncodeBlock" (u8* u8* int) int))
  (define websocket-guid "258EAFA5-E914-47DA-95CA-C5AB0DC85B11")
  (define maximum-message (* 1024 1024))
  (define maximum-queue (* 1024 1024))

  (define-record-type websocket-rooms
    (fields (immutable members))
    (protocol (lambda (new) (lambda () (new (make-hashtable string-hash string=?))))))

  (define-record-type websocket
    (fields socket (immutable rooms websocket-room-table) on-message on-close on-drain
            (mutable phase) (mutable close-code) (mutable close-reason)
            (mutable close-timer)
            (mutable sending) (mutable queued) (mutable front) (mutable back)
            (mutable buffer) (mutable buffered) (mutable fragments) (mutable frame-type)
            (mutable fragment-bytes) (mutable topics)))

  (define-record-type websocket-error (fields code))

  (define invalid
    (case-lambda
      [() (invalid 1002)]
      [(code) (raise (make-websocket-error code))]))

  (define (header-tokens value)
    (define (trim chars)
      (if (and (pair? chars) (memv (car chars) '(#\space #\tab)))
          (trim (cdr chars))
          chars))
    (if value
        (let ([length (string-length value)])
          (let loop ([start 0] [index 0] [tokens '()])
            (cond
              [(or (= index length) (char=? (string-ref value index) #\,))
               (let* ([token (substring value start index)]
                      [chars (string->list token)]
                      [tokens (cons (list->string (reverse (trim (reverse (trim chars))))) tokens)])
                 (if (= index length) (reverse tokens) (loop (+ index 1) (+ index 1) tokens)))]
              [else (loop start (+ index 1) tokens)])))
        '()))

  (define (token? request name token)
    (exists (lambda (value) (string-ci=? value token))
            (header-tokens (request-header request name))))

  (define (key? key)
    (and key (= (string-length key) 24)
         (string=? (substring key 22 24) "==")
         (memv (string-ref key 21) '(#\A #\Q #\g #\w))
         (for-all (lambda (ch)
                    (or (char<=? #\A ch #\Z) (char<=? #\a ch #\z)
                        (char<=? #\0 ch #\9) (memv ch '(#\+ #\/))))
                  (string->list (substring key 0 21)))))

  (define (accept-key key)
    (let ([input (string->utf8 (string-append key websocket-guid))]
          [hash (make-bytevector 20)]
          [output (make-bytevector 29)])
      (when (zero? (sha1 input (bytevector-length input) hash))
        (error 'websocket-upgrade "could not make handshake digest"))
      (let ([size (encode-base64 output hash 20)])
        (unless (= size 28) (error 'websocket-upgrade "could not encode handshake digest"))
        (utf8->string (slice output 0 size)))))

  (define (slice bytes start end)
    (let ([result (make-bytevector (- end start))])
      (bytevector-copy! bytes start result 0 (- end start))
      result))

  (define (concatenate bytes size)
    (let ([result (make-bytevector size)])
      (let loop ([position 0] [pieces bytes])
        (unless (null? pieces)
          (let* ([piece (car pieces)] [size (bytevector-length piece)])
            (bytevector-copy! piece 0 result position size)
            (loop (+ position size) (cdr pieces)))))
      result))

  (define (frame opcode payload)
    (let* ([size (bytevector-length payload)]
           [offset (cond [(< size 126) 2] [(< size 65536) 4] [else 10])]
           [bytes (make-bytevector (+ offset size))])
      (bytevector-u8-set! bytes 0 (+ 128 opcode))
      (case offset
        [(2) (bytevector-u8-set! bytes 1 size)]
        [(4) (bytevector-u8-set! bytes 1 126)
             (bytevector-u16-set! bytes 2 size (endianness big))]
        [(10) (bytevector-u8-set! bytes 1 127)
              (bytevector-u64-set! bytes 2 size (endianness big))])
      (bytevector-copy! payload 0 bytes offset size)
      bytes))

  (define (flush! ws)
    (unless (or (websocket-sending ws) (eq? (websocket-phase ws) 'closed))
      (when (null? (websocket-front ws))
        (websocket-front-set! ws (reverse (websocket-back ws)))
        (websocket-back-set! ws '()))
      (let ([front (websocket-front ws)])
        (cond
          [(pair? front)
           (let ([bytes (car front)])
             (websocket-front-set! ws (cdr front))
             (io-write (websocket-socket ws) bytes)
             (websocket-sending-set! ws bytes))]
          [(eq? (websocket-phase ws) 'ending) (io-close (websocket-socket ws))]))))

  (define (enqueue! ws bytes required?)
    (let ([size (+ (websocket-queued ws) (bytevector-length bytes))])
      (cond
        [(or required? (<= size maximum-queue))
         (websocket-back-set! ws (cons bytes (websocket-back ws)))
         (websocket-queued-set! ws size)
         (flush! ws)
         #t]
        [else #f])))

  (define (message-bytes value)
    (cond [(string? value) (string->utf8 value)]
          [(bytevector? value) value]
          [else (assertion-violation 'websocket-send! "expected text or bytes" value)]))

  (define (websocket-send! ws value)
    (and (eq? (websocket-phase ws) 'open)
         (let ([bytes (message-bytes value)])
           (and (<= (+ (bytevector-length bytes) 10) maximum-queue)
                (enqueue! ws (frame (if (string? value) 1 2) bytes) #f)))))

  (define (websocket-ping! ws value)
    (let ([bytes (message-bytes value)])
      (when (> (bytevector-length bytes) 125)
        (assertion-violation 'websocket-ping! "ping payload exceeds 125 bytes"))
      (and (eq? (websocket-phase ws) 'open) (enqueue! ws (frame 9 bytes) #f))))

  (define (close-code? code)
    (and (fixnum? code)
         (or (and (<= 1000 code 1014) (not (memv code '(1004 1005 1006))))
             (<= 3000 code 4999))))

  (define (close-payload code reason)
    (let* ([bytes (string->utf8 reason)] [size (bytevector-length bytes)])
      (when (> size 123) (error 'websocket-close! "close reason exceeds 123 bytes"))
      (let ([payload (make-bytevector (+ size 2))])
        (bytevector-u16-set! payload 0 code (endianness big))
        (bytevector-copy! bytes 0 payload 2 size)
        payload)))

  (define (end! ws code reason payload)
    (let ([phase (websocket-phase ws)])
      (when (memq phase '(open closing))
        (websocket-phase-set! ws 'ending)
        (websocket-close-code-set! ws code)
        (websocket-close-reason-set! ws reason)
        (stop-close-timer! ws)
        (if (eq? phase 'open)
            (enqueue! ws (frame 8 payload) #t)
            (flush! ws)))))

  (define (stop-close-timer! ws)
    (let ([timer (websocket-close-timer ws)])
      (when timer
        (websocket-close-timer-set! ws #f)
        (io-forget! timer)
        (io-timer-close timer))))

  (define websocket-close!
    (case-lambda
      [(ws) (websocket-close! ws 1000 "")]
      [(ws code reason)
       (unless (and (close-code? code) (string? reason))
         (assertion-violation 'websocket-close! "invalid close code or reason" code reason))
       (when (eq? (websocket-phase ws) 'open)
         (let ([payload (close-payload code reason)] [timer (io-timer 5000)])
           (websocket-phase-set! ws 'closing)
           (websocket-close-timer-set! ws timer)
           (io-watch! timer
             (lambda (event)
               (when (= (vector-ref event 0) 7)
                 (stop-close-timer! ws)
                 (io-close (websocket-socket ws)))))
           (enqueue! ws (frame 8 payload) #t)))]))

  (define (websocket-subscribe! ws topic)
    (unless (string? topic) (assertion-violation 'websocket-subscribe! "expected a room name" topic))
    (when (and (eq? (websocket-phase ws) 'open) (not (member topic (websocket-topics ws))))
      (let ([members (websocket-rooms-members (websocket-room-table ws))])
        (hashtable-update! members topic (lambda (current) (cons ws current)) '())
        (websocket-topics-set! ws (cons topic (websocket-topics ws))))))

  (define (websocket-unsubscribe! ws topic)
    (let* ([members (websocket-rooms-members (websocket-room-table ws))]
           [remaining (remq ws (hashtable-ref members topic '()))])
      (if (null? remaining)
          (hashtable-delete! members topic)
          (hashtable-set! members topic remaining))
      (websocket-topics-set! ws (remove topic (websocket-topics ws)))))

  (define (websocket-publish! rooms topic value)
    (let ([members (hashtable-ref (websocket-rooms-members rooms) topic '())])
      (fold-left (lambda (sent ws) (if (websocket-send! ws value) (+ sent 1) sent))
                 0 members)))

  ;; Chez decoders can replace invalid UTF-8. The wire protocol requires
  ;; rejecting those bytes, including overlong encodings.
  (define (decode-text bytes)
    (let ([text (guard (ex [else (invalid 1007)]) (utf8->string bytes))])
      (unless (equal? bytes (string->utf8 text)) (invalid 1007))
      text))

  (define (message! ws opcode payload)
    ((websocket-on-message ws) ws (if (= opcode 1) (decode-text payload) payload)))

  (define (fragment! ws payload)
    (let ([size (+ (websocket-fragment-bytes ws) (bytevector-length payload))])
      (when (> size maximum-message) (invalid 1009))
      (websocket-fragment-bytes-set! ws size)
      (unless (zero? (bytevector-length payload))
        (websocket-fragments-set! ws (cons payload (websocket-fragments ws))))))

  (define (process-frame! ws opcode final? payload)
    (case opcode
      [(0)
       (unless (websocket-frame-type ws) (invalid))
       (fragment! ws payload)
       (when final?
         (let ([type (websocket-frame-type ws)]
               [message (concatenate (reverse (websocket-fragments ws))
                                     (websocket-fragment-bytes ws))])
           (websocket-frame-type-set! ws #f)
           (websocket-fragments-set! ws '())
           (websocket-fragment-bytes-set! ws 0)
           (message! ws type message)))]
      [(1 2)
       (when (websocket-frame-type ws) (invalid))
       (if final?
           (message! ws opcode payload)
           (begin (websocket-frame-type-set! ws opcode) (fragment! ws payload)))]
      [(8)
       (let ([size (bytevector-length payload)])
         (cond [(= size 0) (end! ws 1005 "" payload)]
               [(= size 1) (invalid)]
               [else
                (let ([code (bytevector-u16-ref payload 0 (endianness big))])
                  (unless (close-code? code) (invalid))
                  (end! ws code (decode-text (slice payload 2 size)) payload))]))]
      [(9)
       (unless (enqueue! ws (frame 10 payload) #f)
         (end! ws 1013 "" (close-payload 1013 "")))]
      [(10) (void)]
      [else (invalid)]))

  (define (consume! ws data)
    (let* ([buffered (websocket-buffered ws)]
           [old (websocket-buffer ws)]
           [length (+ buffered (bytevector-length data))]
           [bytes (if (<= length (bytevector-length old))
                      old
                      (let ([new (make-bytevector (max length (* 2 (bytevector-length old))))])
                        (bytevector-copy! old 0 new 0 buffered)
                        (websocket-buffer-set! ws new)
                        new))])
      (define (retain start)
        (let ([remaining (- length start)])
          (unless (zero? start) (bytevector-copy! bytes start bytes 0 remaining))
          (websocket-buffered-set! ws remaining)))
      (bytevector-copy! data 0 bytes buffered (bytevector-length data))
      (guard (ex [(websocket-error? ex)
                  (let ([code (websocket-error-code ex)])
                    (end! ws code "" (close-payload code "")))]
                 [else
                  (display-condition ex (current-error-port))
                  (newline (current-error-port))
                  (end! ws 1011 "" (close-payload 1011 ""))])
        (let loop ([start 0])
          (when (memq (websocket-phase ws) '(open closing))
            (if (< (- length start) 2)
                (retain start)
                (let* ([flags (bytevector-u8-ref bytes start)]
                       [size-byte (bytevector-u8-ref bytes (+ start 1))]
                       [final? (bitwise-bit-set? flags 7)]
                       [opcode (bitwise-and flags 15)]
                       [marker (bitwise-and size-byte 127)]
                       [key (cond [(< marker 126) (+ start 2)]
                                  [(= marker 126) (+ start 4)]
                                  [else (+ start 10)])])
                  (unless (and (zero? (bitwise-and flags 112)) (bitwise-bit-set? size-byte 7)
                               (memv opcode '(0 1 2 8 9 10))
                               (or (< opcode 8) (and final? (< marker 126))))
                    (invalid))
                  (if (> key length)
                      (retain start)
                      (let* ([size (case marker
                                     [(126) (bytevector-u16-ref bytes (+ start 2) (endianness big))]
                                     [(127) (bytevector-u64-ref bytes (+ start 2) (endianness big))]
                                     [else marker])]
                             [payload (+ key 4)]
                             [end (+ payload size)])
                        (when (or (and (= marker 126) (< size 126))
                                  (and (= marker 127) (or (< size 65536) (bitwise-bit-set? size 63))))
                          (invalid))
                        (when (> size maximum-message) (invalid 1009))
                        (if (> end length)
                            (retain start)
                            (let ([message (make-bytevector size)])
                              (do ([index 0 (+ index 1)]) ((= index size))
                                (bytevector-u8-set! message index
                                  (bitwise-xor (bytevector-u8-ref bytes (+ payload index))
                                               (bytevector-u8-ref bytes (+ key (modulo index 4))))))
                              (when (or (= opcode 8) (eq? (websocket-phase ws) 'open))
                                (process-frame! ws opcode final? message))
                              (loop end))))))))))))

  (define (start socket leftover rooms open message close drain)
    (let ([ws (make-websocket socket rooms message close drain
                              'open 1006 "" #f #f 0 '() '() #vu8() 0 '() #f 0 '())])
      (define (on-read bytes)
        (consume! ws bytes)
        (when (memq (websocket-phase ws) '(open closing)) (io-read socket)))
      (define (on-write)
        (let ([sent (websocket-sending ws)])
          (websocket-sending-set! ws #f)
          (websocket-queued-set! ws (- (websocket-queued ws) (bytevector-length sent)))
          (flush! ws)
          (when (and (eq? (websocket-phase ws) 'open) (zero? (websocket-queued ws)))
            ((websocket-on-drain ws) ws))))
      (define (on-close)
        (stop-close-timer! ws)
        (websocket-phase-set! ws 'closed)
        (for-each (lambda (topic) (websocket-unsubscribe! ws topic)) (websocket-topics ws))
        ((websocket-on-close ws) ws (websocket-close-code ws) (websocket-close-reason ws)))
      (guard (ex [else (end! ws 1011 "" (close-payload 1011 ""))])
        (open ws)
        (when (memq (websocket-phase ws) '(open closing)) (on-read leftover)))
      (make-io-session on-read on-write on-close)))

  (define (websocket-upgrade request . options)
    (define (option key fallback)
      (let ([pair (assq key options)]) (if pair (cdr pair) fallback)))
    (let ([key (request-header request "sec-websocket-key")])
      (cond
        [(not (equal? (request-header request "sec-websocket-version") "13"))
         (response "WebSocket version 13 required" 426 '(("sec-websocket-version" . "13")))]
        [(not (and (string=? (request-method request) "GET") (key? key)
                   (token? request "connection" "upgrade") (token? request "upgrade" "websocket")
                   (zero? (bytevector-length (request-body request)))))
         (response "Invalid WebSocket upgrade" 400)]
        [else
         (let ([rooms (option 'rooms (make-websocket-rooms))]
               [open (option 'open (lambda (ws) (void)))]
               [message (option 'message (lambda (ws value) (void)))]
               [close (option 'close (lambda (ws code reason) (void)))]
               [drain (option 'drain (lambda (ws) (void)))])
           (unless (and (websocket-rooms? rooms) (for-all procedure? (list open message close drain)))
             (assertion-violation 'websocket-upgrade "invalid WebSocket callbacks or rooms"))
           (make-io-upgrade
             (string->utf8
               (string-append "HTTP/1.1 101 Switching Protocols\r\n"
                              "Upgrade: websocket\r\nConnection: Upgrade\r\n"
                              "Sec-WebSocket-Accept: " (accept-key key) "\r\n\r\n"))
             (lambda (socket leftover) (start socket leftover rooms open message close drain))))]))))
