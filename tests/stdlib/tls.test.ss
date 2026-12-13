(import (chezscheme) (chun http) (chun tls) (chun test))

(define port (getenv "CHUN_TEST_TLS_PORT"))
(define (url host path)
  (string-append "https://" host ":" port path))

(describe "TLS"
  (test "verifies a private trust anchor and fetches a streamed response"
    (let ([trust (tls-client-context "localhost.pem")])
      (dynamic-wind
        (lambda () (void))
        (lambda ()
          (let ([result (await-response
                          (fetch (url "localhost" "/proxy") (cons 'tls trust)))])
            (assert-equal 200 (response-status result))
            (assert-equal "encrypted response" (response-text result))))
        (lambda () (tls-context-close! trust)))))
  (test "default trust rejects an untrusted certificate"
    (assert-raises (await-response (fetch (url "localhost" "/")))))
  (test "an explicitly trusted certificate still has to match the hostname"
    (let ([trust (tls-client-context "localhost.pem")])
      (dynamic-wind
        (lambda () (void))
        (lambda ()
          (assert-raises (await-response (fetch (url "127.0.0.1" "/") (cons 'tls trust)))))
        (lambda () (tls-context-close! trust)))))
  (test "rejects missing key or trust files"
    (assert-raises (tls-client-context "missing.pem"))
    (assert-raises (tls-server-context "localhost.pem" "missing-key.pem"))))
