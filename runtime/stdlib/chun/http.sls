(library (chun http)
  (export serve route router request? request-method request-target
          request-path request-query request-headers request-header
          request-body request-text request-json request-params
          response response? response-status response-headers response-body
          response-text response-json json-response)
  (import (chezscheme) (chun io) (chun json))

  (define-record-type request
    (fields method target path query headers body (mutable params)))
  (define-record-type (http-response make-response response?)
    (fields (immutable status response-status)
            (immutable headers response-headers)
            (immutable body response-body)))
  (define-record-type (http-route make-route route?)
    (fields (immutable method route-method)
            (immutable parts route-parts)
            (immutable handler route-handler)))

  (define (header-name? name)
    (and (string? name) (positive? (string-length name))
         (for-all
           (lambda (ch)
             (or (char<=? #\a ch #\z) (char<=? #\A ch #\Z) (char<=? #\0 ch #\9)
                 (memv ch '(#\! #\# #\$ #\% #\& #\' #\* #\+ #\- #\. #\^ #\_ #\` #\| #\~))))
           (string->list name))))

  (define (header-value? value)
    (and (string? value)
         (for-all (lambda (ch) (or (char=? ch #\tab)
                                   (and (char<=? #\space ch #\xff)
                                        (not (char=? ch #\delete)))))
                  (string->list value))))

  (define (header-ref headers name)
    (let ([entry (assoc (string-downcase name) headers)])
      (and entry (cdr entry))))

  (define (request-header request name) (header-ref (request-headers request) name))
  (define (request-text request) (utf8->string (request-body request)))
  (define (request-json request) (json-parse (request-text request)))
  (define (response-text response)
    (let ([body (response-body response)])
      (cond [(string? body) body]
            [(bytevector? body) (utf8->string body)]
            [else (error 'response-text "response is a stream")])))
  (define (response-json response) (json-parse (response-text response)))

  (define response
    (case-lambda
      [(body) (response body 200 '())]
      [(body status) (response body status '())]
      [(body status headers)
       (unless (or (string? body) (bytevector? body) (procedure? body))
         (assertion-violation 'response "expected text, bytes, or a stream procedure" body))
       (unless (and (fixnum? status) (<= 200 status 599))
         (assertion-violation 'response "status must be between 200 and 599" status))
       (unless (and (list? headers)
                    (for-all (lambda (entry)
                               (and (pair? entry) (header-name? (car entry))
                                    (header-value? (cdr entry))))
                             headers))
         (assertion-violation 'response "invalid headers" headers))
       (make-response status
         (map (lambda (entry) (cons (string-downcase (car entry)) (cdr entry))) headers)
         body)]))

  (define json-response
    (case-lambda
      [(value) (json-response value 200)]
      [(value status)
       (response (json-stringify value) status '(("content-type" . "application/json")))]))

  (define (split-at text delimiter)
    (let ([length (string-length text)])
      (let loop ([index 0])
        (cond [(= index length) (values text #f)]
              [(char=? (string-ref text index) delimiter)
               (values (substring text 0 index) (substring text (+ index 1) length))]
              [else (loop (+ index 1))]))))

  (define (split text delimiter)
    (let ([length (string-length text)])
      (let loop ([start 0] [index 0] [parts '()])
        (cond
          [(= index length) (reverse (cons (substring text start index) parts))]
          [(char=? (string-ref text index) delimiter)
           (loop (+ index 1) (+ index 1) (cons (substring text start index) parts))]
          [else (loop start (+ index 1) parts)]))))

  (define (join-slash parts)
    (call-with-string-output-port
      (lambda (out)
        (unless (null? parts)
          (put-string out (car parts))
          (for-each (lambda (part) (put-char out #\/) (put-string out part)) (cdr parts))))))

  (define (http-error message) (error 'http-request message))

  (define (hex-digit value)
    (cond
      [(<= 48 value 57) (- value 48)]
      [(<= 65 value 70) (- value 55)]
      [(<= 97 value 102) (- value 87)]
      [else #f]))

  (define (decode-url text query?)
    (let* ([bytes (string->utf8 text)] [length (bytevector-length bytes)])
      (utf8->string
        (let-values ([(out extract) (open-bytevector-output-port)])
          (let loop ([index 0])
            (unless (= index length)
              (let ([byte (bytevector-u8-ref bytes index)])
                (cond
                  [(= byte 37)
                   (unless (< (+ index 2) length) (http-error "incomplete URL escape"))
                   (let ([high (hex-digit (bytevector-u8-ref bytes (+ index 1)))]
                         [low (hex-digit (bytevector-u8-ref bytes (+ index 2)))])
                     (unless (and high low) (http-error "invalid URL escape"))
                     (put-u8 out (+ (* high 16) low))
                     (loop (+ index 3)))]
                  [else
                   (put-u8 out (if (and query? (= byte 43)) 32 byte))
                   (loop (+ index 1))]))))
          (extract)))))

  (define (parse-query raw)
    (if (or (not raw) (string=? raw ""))
        '()
        (map (lambda (entry)
               (let-values ([(key value) (split-at entry #\=)])
                 (cons (decode-url key #t) (decode-url (or value "") #t))))
             (split raw #\&))))

  (define (route method pattern handler)
    (unless (and (header-name? method) (string? pattern) (procedure? handler)
                 (positive? (string-length pattern)) (char=? (string-ref pattern 0) #\/))
      (assertion-violation 'route "expected a method, absolute path and handler"))
    (let ([parts (cdr (split pattern #\/))])
      (let loop ([parts parts])
        (unless (null? parts)
          (when (and (string=? (car parts) "*") (pair? (cdr parts)))
            (error 'route "wildcard must be the final segment" pattern))
          (loop (cdr parts))))
      (make-route method parts handler)))

  (define (match-path pattern path params)
    (cond
      [(null? pattern) (and (null? path) (reverse params))]
      [(string=? (car pattern) "*") (reverse (cons (cons "*" (join-slash path)) params))]
      [(null? path) #f]
      [else
       (let ([part (car pattern)] [value (car path)])
         (cond
           [(and (> (string-length part) 1) (char=? (string-ref part 0) #\:))
            (and (positive? (string-length value))
                 (match-path (cdr pattern) (cdr path)
                   (cons (cons (substring part 1 (string-length part)) value) params)))]
           [(string=? part value) (match-path (cdr pattern) (cdr path) params)]
           [else #f]))]))

  (define (router . routes)
    (unless (for-all route? routes) (assertion-violation 'router "expected routes" routes))
    (lambda (request)
      (let-values ([(raw-path query) (split-at (request-target request) #\?)])
        (let ([path (map (lambda (part) (decode-url part #f)) (cdr (split raw-path #\/)))])
          (let loop ([routes routes])
            (if (null? routes)
                (response "Not Found" 404)
                (let* ([route (car routes)]
                       [params (and (string=? (request-method request) (route-method route))
                                    (match-path (route-parts route) path '()))])
                  (if params
                      (begin
                        (request-params-set! request params)
                        ((route-handler route) request))
                      (loop (cdr routes))))))))))

  (define-record-type buffer (fields (mutable bytes) (mutable length)))
  (define (buffer-append! buffer bytes)
    (let* ([count (bytevector-length bytes)]
           [length (buffer-length buffer)]
           [needed (+ length count)]
           [current (buffer-bytes buffer)])
      (when (> needed (bytevector-length current))
        (let ([larger (make-bytevector (max needed (* 2 (bytevector-length current))))])
          (bytevector-copy! current 0 larger 0 length)
          (buffer-bytes-set! buffer larger)))
      (bytevector-copy! bytes 0 (buffer-bytes buffer) length count)
      (buffer-length-set! buffer needed)))

  (define (slice bytes start end)
    (let* ([size (- end start)] [copy (make-bytevector size)])
      (bytevector-copy! bytes start copy 0 size)
      copy))

  (define (find-crlf bytes start end)
    (let loop ([index start])
      (and (< (+ index 1) end)
           (if (and (= (bytevector-u8-ref bytes index) 13)
                    (= (bytevector-u8-ref bytes (+ index 1)) 10))
               index
               (loop (+ index 1))))))

  (define (latin1 bytes)
    (list->string (map integer->char (bytevector->u8-list bytes))))

  (define (latin1-bytes text)
    (u8-list->bytevector (map char->integer (string->list text))))

  (define (trim-ows text)
    (let ([length (string-length text)])
      (define (space? index) (memv (string-ref text index) '(#\space #\tab)))
      (let left ([start 0])
        (if (and (< start length) (space? start))
            (left (+ start 1))
            (let right ([end length])
              (if (and (> end start) (space? (- end 1)))
                  (right (- end 1))
                  (substring text start end)))))))

  (define (parse-header line)
    (let-values ([(name raw) (split-at line #\:)])
      (unless (and raw (header-name? name) (header-value? raw))
        (http-error "invalid header line"))
      (cons (string-downcase name) (trim-ows raw))))

  (define body-limit (* 1024 1024))

  (define (parse-length text)
    (let ([length (string-length text)])
      (unless (and (positive? length) (<= length 10)
                   (for-all (lambda (c) (char<=? #\0 c #\9)) (string->list text)))
        (http-error "invalid Content-Length"))
      (let ([size (string->number text)])
        (when (> size body-limit) (http-error "request body too large"))
        size)))

  (define (request-framing headers version)
    (define (values-for key)
      (map cdr (filter (lambda (pair) (string=? (car pair) key)) headers)))
    (let ([lengths (values-for "content-length")]
          [encodings (values-for "transfer-encoding")]
          [hosts (values-for "host")])
      (when (or (> (length hosts) 1)
                (and (string=? version "HTTP/1.1")
                     (or (null? hosts) (string=? (car hosts) ""))))
        (http-error "invalid Host header"))
      (cond
        [(pair? encodings)
         (unless (and (null? lengths) (null? (cdr encodings))
                      (string=? version "HTTP/1.1") (string-ci=? (car encodings) "chunked"))
           (http-error "invalid Transfer-Encoding"))
         'chunked]
        [(null? lengths) 0]
        [(null? (cdr lengths)) (parse-length (car lengths))]
        [else (http-error "multiple Content-Length headers")])))

  (define (parse-start line headers)
    (let ([fields (split line #\space)])
      (unless (= (length fields) 3) (http-error "invalid request line"))
      (let ([method (car fields)] [target (cadr fields)] [version (caddr fields)])
        (unless (and (header-name? method)
                     (member version '("HTTP/1.0" "HTTP/1.1"))
                     (positive? (string-length target))
                     (char=? (string-ref target 0) #\/)
                     (for-all (lambda (ch) (and (char<=? #\! ch #\~) (not (char=? ch #\#))))
                              (string->list target)))
          (http-error "invalid request line"))
        (let-values ([(path query) (split-at target #\?)])
          (values (lambda (body)
                    (make-request method target (decode-url path #f) (parse-query query)
                                  headers body '()))
                  (request-framing headers version) version)))))

  ;; Parses incoming lines once and retains body framing across TCP reads.
  (define (make-parser)
    (let ([position 0] [request-line #f] [headers '()]
          [finish #f] [framing #f] [version #f]
          [chunk-phase 'size] [chunk-size 0] [body (make-buffer #vu8() 0)])
      (define (next-line bytes end)
        (let ([line-end (find-crlf bytes position end)])
          (and line-end
               (let ([line (latin1 (slice bytes position line-end))])
                 (set! position (+ line-end 2))
                 line))))
      (define (read-chunks bytes end)
        (case chunk-phase
          [(size)
           (let ([line (next-line bytes end)])
             (and line
                  (let-values ([(size extension) (split-at line #\;)])
                    (unless (and (<= 1 (string-length size) 8)
                                 (for-all (lambda (ch) (hex-digit (char->integer ch)))
                                          (string->list size)))
                      (http-error "invalid chunk size"))
                    (set! chunk-size (string->number size 16))
                    (when (> (+ (buffer-length body) chunk-size) body-limit)
                      (http-error "request body too large"))
                    (set! chunk-phase (if (zero? chunk-size) 'trailers 'data))
                    (read-chunks bytes end))))]
          [(data)
           (let ([stop (+ position chunk-size)])
             (and (<= (+ stop 2) end)
                  (begin
                    (unless (equal? (find-crlf bytes stop (+ stop 2)) stop)
                      (http-error "invalid chunk ending"))
                    (buffer-append! body (slice bytes position stop))
                    (set! position (+ stop 2))
                    (set! chunk-phase 'size)
                    (read-chunks bytes end))))]
          [(trailers)
           (let ([line (next-line bytes end)])
             (and line
                  (if (string=? line "") (slice (buffer-bytes body) 0 (buffer-length body))
                      (begin (parse-header line) (read-chunks bytes end)))))]))
      (lambda (buffer)
        (let ([bytes (buffer-bytes buffer)] [end (buffer-length buffer)])
          (when (> end (+ body-limit 65536)) (http-error "request too large"))
          (let read-head ()
            (unless finish
              (let ([line (next-line bytes end)])
                (when (> (if line position end) 32768) (http-error "headers too large"))
                (when line
                  (cond
                    [(not request-line) (set! request-line line) (read-head)]
                    [(string=? line "")
                     (let-values ([(constructor body-framing protocol)
                                   (parse-start request-line (reverse headers))])
                       (set! finish constructor)
                       (set! framing body-framing)
                       (set! version protocol))]
                    [else (set! headers (cons (parse-header line) headers)) (read-head)])))))
          (let ([data (and finish
                           (if (eq? framing 'chunked)
                               (read-chunks bytes end)
                               (and (<= (+ position framing) end)
                                    (let ([start position])
                                      (set! position (+ start framing))
                                      (slice bytes start position)))))])
            (and data (vector (finish data) version (slice bytes position end))))))))

  (define (reason status)
    (case status
      [(200) "OK"] [(201) "Created"] [(204) "No Content"]
      [(301) "Moved Permanently"] [(302) "Found"] [(303) "See Other"]
      [(304) "Not Modified"] [(307) "Temporary Redirect"] [(308) "Permanent Redirect"]
      [(400) "Bad Request"] [(401) "Unauthorized"] [(403) "Forbidden"]
      [(404) "Not Found"] [(405) "Method Not Allowed"] [(413) "Content Too Large"]
      [(426) "Upgrade Required"]
      [(500) "Internal Server Error"] [(503) "Service Unavailable"] [else ""]))

  (define (body-bytes body) (if (string? body) (string->utf8 body) body))
  (define (send-response socket request protocol result)
    (let* ([status (response-status result)]
           [body (response-body result)]
           [stream? (procedure? body)]
           [chunked? (and stream? (string=? protocol "HTTP/1.1"))]
           [allowed? (not (memv status '(204 205 304)))]
           [send-body? (and allowed? (not (and request (string=? "HEAD" (request-method request)))))]
           [bytes (and (not stream?) (body-bytes body))]
           [head
            (call-with-string-output-port
              (lambda (out)
                (fprintf out "~a ~d ~a\r\nConnection: close\r\n" protocol status (reason status))
                (for-each
                  (lambda (pair)
                    (unless (member (car pair) '("connection" "content-length" "transfer-encoding"))
                      (fprintf out "~a: ~a\r\n" (car pair) (cdr pair))))
                  (response-headers result))
                (cond
                  [(or (= status 205) (and allowed? bytes))
                   (fprintf out "Content-Length: ~d\r\n" (if (= status 205) 0 (bytevector-length bytes)))]
                  [(and allowed? chunked?) (put-string out "Transfer-Encoding: chunked\r\n")])
                (put-string out "\r\n")))])
      (io-write socket (latin1-bytes head))
      (lambda ()
        (cond
          [(not send-body?) (io-close socket) #f]
          [stream?
           (let pull ()
             (let ([chunk (body)])
               (cond
                 [(not chunk)
                  (if chunked?
                      (begin (io-write socket (string->utf8 "0\r\n\r\n"))
                             (lambda () (io-close socket) #f))
                      (begin (io-close socket) #f))]
                 [else
                  (let ([data (body-bytes chunk)])
                    (if (zero? (bytevector-length data))
                        (pull)
                        (begin
                          (io-write socket
                            (if chunked?
                                (let ([pieces (make-buffer #vu8() 0)])
                                  (buffer-append! pieces (string->utf8 (format "~x\r\n" (bytevector-length data))))
                                  (buffer-append! pieces data)
                                  (buffer-append! pieces (string->utf8 "\r\n"))
                                  (slice (buffer-bytes pieces) 0 (buffer-length pieces)))
                                data))
                          pull)))])))]
          [(zero? (bytevector-length bytes)) (io-close socket) #f]
          [else
           (io-write socket bytes)
           (lambda () (io-close socket) #f)]))))

  (define-record-type connection
    (fields buffer parser (mutable on-write) (mutable session)))

  (define (handle-request handler request)
    (guard (ex [else
                 (display-condition ex (current-error-port))
                 (newline (current-error-port))
                 (response "Internal Server Error" 500)])
      (let ([result (handler request)])
        (unless (or (response? result) (io-upgrade? result))
          (error 'serve "handler must return a response or upgrade"))
        result)))

  (define (start-response socket connection parsed handler)
    (let* ([request (vector-ref parsed 0)]
           [protocol (vector-ref parsed 1)]
           [result (handle-request handler request)])
      (if (and (io-upgrade? result) (string=? protocol "HTTP/1.1"))
          (begin
            (io-write socket (io-upgrade-head result))
            (lambda ()
              (connection-session-set! connection
                ((io-upgrade-start result) socket (vector-ref parsed 2)))
              #f))
          (send-response socket request protocol
            (if (response? result) result (response "Upgrade requires HTTP/1.1" 400))))))

  (define (serve handler . options)
    (unless (procedure? handler) (assertion-violation 'serve "expected a handler" handler))
    (let* ([host (or (cdr (or (assq 'host options) '(host . #f))) "127.0.0.1")]
           [port (or (cdr (or (assq 'port options) '(port . #f))) 3000)]
           [ready (or (cdr (or (assq 'ready options) '(ready . #f))) (lambda (port) (void)))]
           [connections (make-eqv-hashtable)])
      (unless (and (string? host) (fixnum? port) (<= 0 port 65535) (procedure? ready))
        (error 'serve "invalid listener options"))
      (let ([listener (io-listen host port)])
        (ready (io-port listener))
        (let loop ()
          (let ([event (io-next)])
            (when event
              (let* ([kind (vector-ref event 0)]
                     [socket (vector-ref event 1)]
                     [status (vector-ref event 2)]
                     [connection (hashtable-ref connections socket #f)]
                     [session (and connection (connection-session connection))])
                (guard (ex [else (io-close socket)])
                  (case kind
                    [(1)
                     (hashtable-set! connections socket (make-connection
                       (make-buffer #vu8() 0) (make-parser) #f #f))
                     (io-read socket)]
                    [(2)
                     (if session
                         ((io-session-read session) (vector-ref event 3))
                         (let* ([buffer (connection-buffer connection)]
                            [parsed
                             (guard (ex [else 'invalid])
                               (buffer-append! buffer (vector-ref event 3))
                               ((connection-parser connection) buffer))])
                       (cond
                         [(not parsed) (io-read socket)]
                         [(eq? parsed 'invalid)
                          (connection-on-write-set! connection
                            (send-response socket #f "HTTP/1.1" (response "Bad Request" 400)))]
                         [else
                          (connection-on-write-set! connection
                            (start-response socket connection parsed handler))])))]
                    [(3) (io-close socket)]
                    [(4)
                     (cond
                       [(negative? status) (io-close socket)]
                       [session ((io-session-write session))]
                       [else
                        (let ([callback (connection-on-write connection)])
                          (when callback (connection-on-write-set! connection (callback))))])]
                    [(5)
                     (hashtable-delete! connections socket)
                     (when session ((io-session-close session)))])))
              (loop))))))))
