;; chun-giv
(library (greet)
  (export greet)
  (import (chezscheme))
  (define (greet who) (format "hello, ~a" who)))
