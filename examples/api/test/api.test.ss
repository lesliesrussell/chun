(import (chezscheme) (chun http) (chun json) (chun sqlite) (chun test))

(test "query results can be returned as JSON"
  (let ([db (sqlite-open ":memory:")])
    (dynamic-wind
      (lambda () (void))
      (lambda ()
        (let ([result (sqlite-execute db "select ? as message" "Hello, Chez")])
          (assert-equal "{\"message\":\"Hello, Chez\"}"
                        (response-text (json-response (make-json-object (car result)))))))
      (lambda () (sqlite-close db)))))
