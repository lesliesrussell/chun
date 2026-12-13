(import (chezscheme) (chun test) (chun json))

(describe "JSON"
  (test "round-trips nested values and escapes"
    (let* ([value (json-parse "{\"message\":\"hi \\ud83d\\ude00\\n\\u0000\",\"items\":[true,false,null,-2,1.25,4e2,9007199254740993]}")]
           [entries (json-object-entries value)])
      (assert-equal (string-append "hi 😀\n" (string #\nul)) (cdar entries))
      (assert-equal (vector #t #f json-null -2 1.25 400.0 9007199254740993)
                    (cdr (assoc "items" entries)))
      (assert-equal entries (json-object-entries (json-parse (json-stringify value))))))
  (test "keeps empty objects and arrays distinct"
    (assert-equal "{}" (json-stringify (json-parse " {} ")))
    (assert-equal "[]" (json-stringify (json-parse " [] "))))
  (test "rejects malformed input"
    (for-each
      (lambda (input) (assert-raises (json-parse input)))
      '("" "[1,]" "{\"a\":1,}" "01" "1." "1e+" "true false"
        "\"\\ud800\"" "\"\\udc00\"" "\"\\q\"" "\"\n\"")))
  (test "reports the zero-based character position"
    (assert-true
      (guard (ex [else (string=? "expected a digit at character 3" (condition-message ex))])
        (json-parse "[1.]")
        #f)))
  (test "rejects unsupported Scheme numbers"
    (assert-raises (json-stringify +inf.0))
    (assert-raises (json-stringify 1/3))))
