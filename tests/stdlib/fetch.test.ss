(import (chezscheme) (chun test) (chun http))

(define origin (getenv "CHUN_TEST_HTTP_ORIGIN"))
(define idle (getenv "CHUN_TEST_HTTP_IDLE"))

(define (get path . options)
  (await-response (apply fetch (string-append origin path) options)))

(describe "fetch"
  (test "reads chunked responses and follows relative redirects"
    (let ([result (get "/redirect/first")])
      (assert-equal 200 (response-status result))
      (assert-equal "sub/pathdone" (response-text result))))
  (test "supports manual and refused redirects"
    (assert-equal 302 (response-status (get "/redirect/first" '(redirect . manual))))
    (assert-raises (get "/redirect/first" '(redirect . error))))
  (test "sends a body and headers through a preserving redirect"
    (let ([result (get "/preserve" '(method . "POST") '(body . "true")
                       '(headers ("X-Test" . "via-fetch")))])
      (assert-equal (vector "saved" "q" "via-fetch" #t) (response-json result))))
  (test "enforces a response deadline"
    (assert-true
      (guard (ex [else (string=? "request timed out" (condition-message ex))])
        (await-response (fetch idle '(timeout . 30)))
        #f))))
