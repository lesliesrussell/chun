(import (chezscheme) (chun test) (chun websocket))

(test "publishing to empty rooms has no recipients"
  (let ([rooms (make-websocket-rooms)])
    (assert-equal 0 (websocket-publish! rooms "news" "message"))
    (assert-equal 0 (websocket-publish! rooms "binary" #vu8(0 255)))))
