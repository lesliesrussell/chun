(import (chezscheme) (chun test))

(define (contents path)
  (call-with-input-file path get-string-all))

(define (contains? text needle)
  (let ([n (string-length needle)])
    (let loop ([i 0])
      (and (<= (+ i n) (string-length text))
           (or (string=? needle (substring text i (+ i n)))
               (loop (+ i 1)))))))

(test "parses Git URLs and stores reproducible pins"
  (assert-equal 0
    (system "cd ../plain && \"$CHUN_CLI\" add --yes \"git:$GIT_FIXTURE_URL@v1\""))
  (let ([before (contents "../plain/chun.lock")])
    (assert-true (contains? before "version = 2"))
    (assert-true (contains? before (getenv "GIT_FIXTURE_COMMIT")))
    (assert-equal 0 (system "cd ../plain && \"$CHUN_CLI\" install --offline"))
    (assert-equal before (contents "../plain/chun.lock"))))

(test "expands GitHub shorthand and resolves the same commit"
  (assert-equal 0
    (system "cd ../short && \"$CHUN_CLI\" add --yes gh:fixture/example-lib@v1"))
  (let ([lock (contents "../short/chun.lock")])
    (assert-true (contains? lock "https://github.com/fixture/example-lib"))
    (assert-true (contains? lock (getenv "GIT_FIXTURE_COMMIT")))))

(test "reports both requirers in a conflict"
  (assert-false
    (zero? (system "cd ../conflict && \"$CHUN_CLI\" install --yes 2> failure.txt")))
  (let ([message (contents "../conflict/failure.txt")])
    (assert-true (contains? message "conflicting Git sources"))
    (assert-true (contains? message "required by parent"))
    (assert-true (contains? message "required by chun.toml"))))
