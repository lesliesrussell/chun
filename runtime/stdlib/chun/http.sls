(library (chun http)
  (export fetch await-response response-then serve route router request? request-method request-target
          request-path request-query request-headers request-header
          request-body request-text request-json request-params
          response response? response-status response-headers response-body
          response-text response-json json-response)
  (import (chezscheme) (chun io) (chun json) (chun tls))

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

  (define (make-chunk-reader)
    (let ([position #f] [chunk-phase 'size] [chunk-size 0]
          [body (make-buffer #vu8() 0)])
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
      (lambda (bytes end start)
        (unless position (set! position start))
        (let ([data (read-chunks bytes end)])
          (and data (cons data position))))))

  ;; Parses incoming lines once and retains body framing across TCP reads.
  (define (make-parser)
    (let ([position 0] [request-line #f] [headers '()]
          [finish #f] [framing #f] [version #f]
          [read-chunks (make-chunk-reader)])
      (define (next-line bytes end)
        (let ([line-end (find-crlf bytes position end)])
          (and line-end
               (let ([line (latin1 (slice bytes position line-end))])
                 (set! position (+ line-end 2))
                 line))))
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
                               (let ([chunked (read-chunks bytes end position)])
                                 (and chunked
                                      (begin (set! position (cdr chunked)) (car chunked))))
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

  (define-record-type pending-response (fields start))
  (define-record-type http-url (fields scheme host port authority target))

  (define (option options key fallback)
    (let ([entry (assq key options)]) (if entry (cdr entry) fallback)))

  (define (fetch-error message)
    (condition (make-error) (make-who-condition 'fetch) (make-message-condition message)))

  (define (url-error) (error 'fetch "invalid HTTP URL"))

  (define (prefix? prefix text)
    (and (>= (string-length text) (string-length prefix))
         (string=? prefix (substring text 0 (string-length prefix)))))

  (define (parse-url url)
    (unless (string? url) (assertion-violation 'fetch "expected URL string" url))
    (let* ([secure? (prefix? "https://" (string-downcase url))]
           [scheme (if secure? "https" "http")]
           [default-port (if secure? 443 80)]
           [start (if secure? 8 7)])
      (unless (or secure? (prefix? "http://" (string-downcase url))) (url-error))
      (let-values ([(url fragment) (split-at url #\#)])
        (let* ([length (string-length url)]
               [end (let loop ([i start])
                      (if (or (= i length) (memv (string-ref url i) '(#\/ #\?))) i
                          (loop (+ i 1))))]
               [authority (substring url start end)]
               [target (if (= end length) "/"
                           (if (char=? (string-ref url end) #\?)
                               (string-append "/" (substring url end length))
                               (substring url end length)))])
          (when (or (string=? authority "")
                    (not (for-all (lambda (ch) (char<=? #\! ch #\~)) (string->list target))))
            (url-error))
          (let-values ([(host port-text)
                        (if (prefix? "[" authority)
                            (let-values ([(address suffix) (split-at authority #\])])
                              (unless (and suffix (or (string=? suffix "") (prefix? ":" suffix)))
                                (url-error))
                              (values (substring address 1 (string-length address))
                                      (and (not (string=? suffix ""))
                                           (substring suffix 1 (string-length suffix)))))
                            (split-at authority #\:))])
            (unless (and (positive? (string-length host))
                         (for-all (lambda (ch)
                                    (or (char<=? #\a ch #\z) (char<=? #\A ch #\Z)
                                        (char<=? #\0 ch #\9) (memv ch '(#\. #\- #\:))))
                                  (string->list host))
                         (or (not port-text)
                             (and (<= 1 (string-length port-text) 5)
                                  (for-all (lambda (ch) (char<=? #\0 ch #\9))
                                           (string->list port-text)))))
              (url-error))
            (let ([port (if port-text (string->number port-text) default-port)])
              (unless (<= 1 port 65535) (url-error))
              (make-http-url scheme (string-downcase host) port authority target)))))))

  (define (normalize-path path)
    (let* ([parts (cdr (split path #\/))]
           [last (car (reverse parts))]
           [normalized
            (fold-left
              (lambda (done part)
                (cond [(string=? part ".") done]
                      [(string=? part "..") (if (null? done) '() (cdr done))]
                      [else (cons part done)]))
              '() parts)])
      (string-append "/" (join-slash (reverse normalized))
        (if (and (pair? normalized) (member last '("." ".."))) "/" ""))))

  (define (redirect-url previous location)
    (let* ([scheme (http-url-scheme previous)]
           [origin (string-append scheme "://" (http-url-authority previous))])
      (let-values ([(place fragment) (split-at location #\#)])
        (cond
          [(or (prefix? "http://" (string-downcase place))
               (prefix? "https://" (string-downcase place)))
           (parse-url place)]
          [(prefix? "//" place) (parse-url (string-append scheme ":" place))]
          [else
           (let-values ([(old-path old-query) (split-at (http-url-target previous) #\?)]
                        [(new-path new-query) (split-at place #\?)])
             (when (and (not (prefix? "/" new-path))
                        (let-values ([(first rest) (split-at new-path #\/)])
                          (memv #\: (string->list first))))
               (url-error))
             (let ([path (cond
                           [(prefix? "/" new-path) new-path]
                           [(string=? "" new-path) old-path]
                           [else (string-append (join-slash (reverse (cdr (reverse (split old-path #\/)))))
                                                "/" new-path)])]
                   [query (or new-query (and (string=? new-path "") old-query))])
               (parse-url (string-append origin (normalize-path path)
                             (if query (string-append "?" query) "")))))]))))

  (define (header-values headers name)
    (map cdr (filter (lambda (entry) (string=? (car entry) name)) headers)))

  (define (response-framing status method headers)
    (let ([transfer (header-values headers "transfer-encoding")]
          [lengths (header-values headers "content-length")])
      (cond
        [(or (member status '(204 205 304)) (string=? method "HEAD")) 0]
        [(pair? transfer)
         (unless (and (null? lengths) (null? (cdr transfer)) (string-ci=? (car transfer) "chunked"))
           (error 'fetch "invalid response Transfer-Encoding"))
         'chunked]
        [(null? lengths) 'until-eof]
        [(null? (cdr lengths)) (parse-length (car lengths))]
        [else (error 'fetch "multiple response Content-Length fields")])))

  (define (make-response-parser method)
    (let ([position 0] [status #f] [headers '()] [framing #f]
          [read-chunks (make-chunk-reader)])
      (define (set-status! line)
        (let-values ([(version tail) (split-at line #\space)])
          (unless (and tail (member version '("HTTP/1.0" "HTTP/1.1")))
            (error 'fetch "invalid HTTP status line"))
          (let-values ([(digits reason) (split-at tail #\space)])
            (unless (and (= (string-length digits) 3)
                         (for-all (lambda (ch) (char<=? #\0 ch #\9)) (string->list digits)))
              (error 'fetch "invalid HTTP status code"))
            (set! status (string->number digits))
            (when (or (< status 100) (> status 599) (= status 101))
              (error 'fetch "unsupported response status" status)))))
      (lambda (buffer eof?)
        (let ([bytes (buffer-bytes buffer)] [end (buffer-length buffer)])
          (when (> end (+ body-limit 65536)) (error 'fetch "response exceeds body limit"))
          (let read-head ()
            (unless framing
              (let ([line-end (find-crlf bytes position end)])
                (when (> (or line-end end) 32768) (error 'fetch "response headers exceed limit"))
                (when line-end
                  (let ([line (latin1 (slice bytes position line-end))])
                    (set! position (+ line-end 2))
                    (cond
                      [(not status) (set-status! line) (read-head)]
                      [(not (string=? line ""))
                       (set! headers (cons (parse-header line) headers))
                       (read-head)]
                      [(< status 200)
                       (set! status #f)
                       (set! headers '())
                       (read-head)]
                      [else
                       (set! headers (reverse headers))
                       (set! framing (response-framing status method headers))]))))))
          (let ([body (case framing
                       [(#f) #f]
                       [(chunked) (let ([chunked (read-chunks bytes end position)])
                                    (and chunked (car chunked)))]
                       [(until-eof) (and eof? (slice bytes position end))]
                       [else (and (<= (+ position framing) end)
                                  (slice bytes position (+ position framing)))])])
            (cond [body (make-response status headers body)]
                  [eof? (error 'fetch "incomplete HTTP response")]
                  [else #f]))))))

  (define (request-bytes url method headers body)
    (let ([head
           (call-with-string-output-port
             (lambda (out)
               (fprintf out "~a ~a HTTP/1.1\r\nHost: ~a\r\nConnection: close\r\n"
                        method (http-url-target url) (http-url-authority url))
               (for-each (lambda (entry) (fprintf out "~a: ~a\r\n" (car entry) (cdr entry))) headers)
               (when body (fprintf out "Content-Length: ~d\r\n" (bytevector-length body)))
               (put-string out "\r\n")))])
      (let ([buffer (make-buffer (latin1-bytes head) (string-length head))])
        (when body (buffer-append! buffer body))
        (slice (buffer-bytes buffer) 0 (buffer-length buffer)))))

  (define (same-origin? first second)
    (and (string=? (http-url-scheme first) (http-url-scheme second))
         (string=? (http-url-host first) (http-url-host second))
         (= (http-url-port first) (http-url-port second))))

  (define (normalize-client-headers headers)
    (let ([validated (response "" 200 headers)])
      (filter (lambda (entry)
                (not (member (car entry) '("host" "connection" "content-length" "transfer-encoding"))))
              (response-headers validated))))

  (define (plain-client socket payload parser finish)
    (let ([buffer (make-buffer #vu8() 0)])
      (define (read-response bytes eof?)
        (unless eof? (buffer-append! buffer bytes))
        (let ([value (parser buffer eof?)])
          (if value (finish value #f) (io-read socket))))
      (lambda (event)
        (guard (ex [else (finish #f ex)])
          (let ([status (vector-ref event 2)] [detail (vector-ref event 3)])
            (when (and (negative? status) (> (bytevector-length detail) 0))
              (error 'fetch (utf8->string detail)))
            (case (vector-ref event 0)
              [(6) (io-check 'fetch status) (io-write socket payload)]
              [(4) (io-check 'fetch status) (io-read socket)]
              [(2) (read-response (vector-ref event 3) #f)]
              [(3) (io-check 'fetch (if (io-eof? status) 0 status)) (read-response #vu8() #t)]
              [(5) (finish #f (fetch-error "connection closed"))]))))))

  (define default-tls-context #f)

  (define (fetch url . options)
    (let* ([initial (parse-url url)]
           [method (option options 'method "GET")]
           [headers (normalize-client-headers (option options 'headers '()))]
           [raw-body (option options 'body #f)]
           [body (and raw-body (body-bytes raw-body))]
           [timeout (option options 'timeout 10000)]
           [tls (option options 'tls #f)]
           [redirect (option options 'redirect 'follow)])
      (unless (and (header-name? method) (not (member method '("CONNECT" "TRACE" "TRACK")))
                   (or (not body) (and (bytevector? body) (<= (bytevector-length body) body-limit)
                                       (not (member method '("GET" "HEAD")))))
                   (fixnum? timeout) (positive? timeout)
                   (memq redirect '(follow manual error)))
        (error 'fetch "invalid request options"))
      (make-pending-response
        (lambda (complete)
          (let ([socket #f] [timer #f] [done? #f])
            (define (release-socket!)
              (when socket
                (io-forget! socket)
                (io-close socket)
                (set! socket #f)))
            (define (finish result failure)
              (unless done?
                (set! done? #t)
                (release-socket!)
                (when timer
                  (io-forget! timer)
                  (io-timer-close timer)
                  (set! timer #f))
                (complete result failure)))
            (define (attempt url method headers body count)
              (let ([payload (request-bytes url method headers body)]
                    [parser (make-response-parser method)])
                (set! socket (io-connect (http-url-host url) (http-url-port url)))
                (when (string=? (http-url-scheme url) "https")
                  (unless (or tls default-tls-context)
                    (set! default-tls-context (tls-client-context)))
                  (io-tls-client! socket
                    (tls-context-handle 'fetch (or tls default-tls-context) 'client)
                    (http-url-host url)))
                (io-watch! socket
                  (plain-client socket payload parser
                    (lambda (result failure)
                      (cond
                        [failure (finish #f failure)]
                        [else
                         (let* ([status (response-status result)]
                                [location (and (memv status '(301 302 303 307 308))
                                               (header-ref (response-headers result) "location"))])
                           (cond
                             [(or (not location) (eq? redirect 'manual)) (finish result #f)]
                             [(eq? redirect 'error) (finish #f (fetch-error "redirect refused"))]
                             [(= count 20) (finish #f (fetch-error "too many redirects"))]
                             [else
                              (let* ([next (redirect-url url location)]
                                     [get? (or (and (= status 303) (not (string=? method "HEAD")))
                                               (and (memv status '(301 302)) (string=? method "POST")))]
                                     [headers
                                      (filter
                                        (lambda (entry)
                                          (and (or (not get?) (not (member (car entry) '("content-type" "content-encoding"))))
                                               (or (same-origin? url next)
                                                   (not (member (car entry) '("authorization" "cookie" "proxy-authorization"))))))
                                        headers)])
                                (release-socket!)
                                (attempt next (if get? "GET" method) headers (and (not get?) body)
                                         (+ count 1)))]))]))))))
            (guard (ex [else (finish #f ex)])
              (set! timer (io-timer timeout))
              (io-watch! timer
                (lambda (event)
                  (when (= (vector-ref event 0) 7)
                    (io-forget! timer)
                    (set! timer #f)
                    (finish #f (fetch-error "request timed out")))))
              (attempt initial method headers body 0)))))))

  (define (response-then pending procedure)
    (unless (and (pending-response? pending) (procedure? procedure))
      (assertion-violation 'response-then "expected a pending response and procedure"))
    (make-pending-response
      (lambda (complete)
        ((pending-response-start pending)
          (lambda (result failure)
            (cond [failure (complete #f failure)]
                  [else
                   (let ([next (guard (ex [else ex]) (procedure result))])
                     (cond [(condition? next) (complete #f next)]
                           [(pending-response? next) ((pending-response-start next) complete)]
                           [else (complete next #f)]))]))))))

  (define (await-response pending)
    (unless (pending-response? pending)
      (assertion-violation 'await-response "expected a pending response" pending))
    (when (io-running?)
      (error 'await-response "return the pending response from the handler instead"))
    (let ([done? #f] [response #f] [error #f])
      ((pending-response-start pending)
        (lambda (result failure)
          (set! response result)
          (set! error failure)
          (set! done? #t)))
      (io-run (lambda (event) (void)) (lambda () done?))
      (cond [error (raise error)]
            [done? response]
            [else (raise (fetch-error "request did not complete"))])))

  (define-record-type connection
    (fields buffer parser (mutable on-write) (mutable session)))

  (define (handle-request handler request)
    (guard (ex [else
                 (display-condition ex (current-error-port))
                 (newline (current-error-port))
                 (response "Internal Server Error" 500)])
      (let ([result (handler request)])
        (unless (or (response? result) (io-upgrade? result) (pending-response? result))
          (error 'serve "handler must return a response, pending response or upgrade"))
        result)))

  (define (start-response! socket connection parsed handler)
    (let* ([request (vector-ref parsed 0)]
           [protocol (vector-ref parsed 1)]
           [result (handle-request handler request)])
      (define (send! value)
        (connection-on-write-set! connection
          (cond
            [(response? value) (send-response socket request protocol value)]
            [(and (io-upgrade? value) (string=? protocol "HTTP/1.1"))
             (io-write socket (io-upgrade-head value))
             (lambda ()
               (connection-session-set! connection
                 ((io-upgrade-start value) socket (vector-ref parsed 2)))
               #f)]
            [else (send-response socket request protocol (response "Invalid response" 500))])))
      (if (pending-response? result)
          ((pending-response-start result)
            (lambda (value failure)
              (guard (ex [else (io-close socket)])
                (if failure
                    (begin
                      (display-condition failure (current-error-port))
                      (newline (current-error-port))
                      (send! (response "Bad Gateway" 502)))
                    (send! value)))))
          (send! result))))

  (define (serve handler . options)
    (unless (procedure? handler) (assertion-violation 'serve "expected a handler" handler))
    (let* ([host (or (cdr (or (assq 'host options) '(host . #f))) "127.0.0.1")]
           [port (or (cdr (or (assq 'port options) '(port . #f))) 3000)]
           [ready (or (cdr (or (assq 'ready options) '(ready . #f))) (lambda (port) (void)))]
           [tls (option options 'tls #f)]
           [connections (make-eqv-hashtable)])
      (unless (and (string? host) (fixnum? port) (<= 0 port 65535) (procedure? ready))
        (error 'serve "invalid listener options"))
      (let ([listener (io-listen host port (if tls (tls-context-handle 'serve tls 'server) 0))])
        (let* ([bound-port (io-port listener)]
               [url-host (cond [(string=? host "0.0.0.0") "127.0.0.1"]
                               [(string=? host "::") "[::1]"]
                               [(memv #\: (string->list host)) (string-append "[" host "]")]
                               [else host])]
               [out (current-error-port)])
          (fprintf out "Listening on ~a://~a:~d~%" (if tls "https" "http") url-host bound-port)
          (flush-output-port out)
          (ready bound-port))
        (io-run
          (lambda (event)
              (let* ([kind (vector-ref event 0)]
                     [socket (vector-ref event 1)]
                     [status (vector-ref event 2)]
                     [connection (hashtable-ref connections socket #f)]
                     [session (and connection (connection-session connection))])
                (when (or (= kind 1) connection)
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
                         [else (start-response! socket connection parsed handler)])))]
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
                     (when session ((io-session-close session)))])))))
          (lambda () #f))))))
