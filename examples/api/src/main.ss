(import (chezscheme) (chun http) (chun json) (chun sqlite) (chun tls) (chun websocket))

(define db (sqlite-open ":memory:"))
(sqlite-execute db "create table visits (name text not null)")
(define (object . entries) (make-json-object entries))

(define (record-visit request)
  (let* ([name (cdr (assoc "name" (request-params request)))]
         [input (json-object-entries (request-json request))]
         [message (cdr (assoc "message" input))])
    (sqlite-execute db "insert into visits values (?)" name)
    (let ([count (sqlite-execute db "select count(*) as total from visits where name = ?" name)])
      (json-response (object (cons "name" name) (cons "message" message)
                             (cons "visits" (cdaar count)))))))

(define rooms (make-websocket-rooms))
(define (chat request)
  (websocket-upgrade request
    (cons 'rooms rooms)
    (cons 'open (lambda (socket) (websocket-subscribe! socket "chat")))
    (cons 'message (lambda (socket text) (websocket-publish! rooms "chat" text)))))

(define args (command-line-arguments))
(define tls (and (pair? args) (tls-server-context (car args) (cadr args))))
(define upstream (if tls "https://localhost:3000/source" "https://example.com/"))
(define trust (and tls (tls-client-context (car args))))
(define (relay request)
  (response-then (fetch upstream (cons 'tls trust))
    (lambda (result)
      (json-response (object (cons "status" (response-status result))
                             (cons "body" (response-text result)))))))

(serve (router
         (route "GET" "/" (lambda (request) (response "chun api")))
         (route "POST" "/visit/:name" record-visit)
         (route "GET" "/chat" chat)
         (route "GET" "/relay" relay)
         (route "GET" "/source" (lambda (request) (response "HTTPS upstream"))))
       '(host . "0.0.0.0") '(port . 3000) (cons 'tls tls))
