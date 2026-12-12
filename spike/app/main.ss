;; chun-giv
(import (chezscheme) (greet))
(display (greet (if (null? (command-line-arguments)) "world" (car (command-line-arguments)))))
(newline)
(when (member "--fail" (command-line-arguments)) (error 'main "deliberate failure"))
(when (member "--exit7" (command-line-arguments)) (exit 7))
