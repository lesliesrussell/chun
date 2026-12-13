(import (chezscheme) (chun test) (chun http) (chun json))

(describe "HTTP"
  (test "constructs text and JSON responses"
    (let ([result (json-response (vector 42 json-null) 201)])
      (assert-equal 201 (response-status result))
      (assert-equal '(("content-type" . "application/json")) (response-headers result))
      (assert-equal "[42,null]" (response-text result))
      (assert-equal (vector 42 json-null) (response-json result))))
  (test "rejects invalid header names and line breaks"
    (assert-raises (response "hi" 200 '(("bad header" . "value"))))
    (assert-raises (response "hi" 200 '(("x-header" . "value\r\nforged: yes")))))
  (test "rejects a wildcard in the middle of a route"
    (assert-raises (route "GET" "/a/*/b" (lambda (request) (response ""))))))
