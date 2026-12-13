(import (chezscheme) (chun test) (chun sqlite))

(define (with-database procedure)
  (let ([db (sqlite-open ":memory:")])
    (dynamic-wind
      (lambda () (void))
      (lambda () (procedure db))
      (lambda () (sqlite-close db)))))

(describe "SQLite"
  (test "round-trips SQLite storage classes"
    (with-database
      (lambda (db)
        (let ([text (string-append "é" (string #\nul) "tail")])
          (assert-equal
            (list (list (cons "i" -9223372036854775808) (cons "r" 1.25)
                        (cons "s" text) (cons "b" #vu8(0 255))
                        (cons "n" sqlite-null) (cons "e" #vu8())))
            (sqlite-execute db "select ? as i, ? as r, ? as s, ? as b, ? as n, ? as e"
                            -9223372036854775808 1.25 text #vu8(0 255) sqlite-null #vu8()))))))
  (test "reuses a prepared statement and guards closed handles"
    (with-database
      (lambda (db)
        (let ([stmt (sqlite-prepare db "select ? as value")])
          (assert-raises (sqlite-close db))
          (assert-raises (sqlite-bind! stmt))
          (sqlite-bind! stmt 12)
          (assert-equal '((("value" . 12))) (sqlite-query stmt))
          (sqlite-bind! stmt "second")
          (assert-equal '((("value" . "second"))) (sqlite-query stmt))
          (sqlite-finalize stmt)
          (assert-raises (sqlite-query stmt))))))
  (test "commits results and rolls back an exception or nonlocal exit"
    (with-database
      (lambda (db)
        (sqlite-execute db "create table task (id integer unique)")
        (assert-equal '(a b)
          (call-with-values
            (lambda ()
              (sqlite-transaction db
                (lambda ()
                  (sqlite-execute db "insert into task values (1)")
                  (values 'a 'b))))
            list))
        (assert-raises
          (sqlite-transaction db
            (lambda ()
              (sqlite-execute db "insert into task values (2)")
              (sqlite-execute db "insert into task values (1)"))))
        (call/cc
          (lambda (leave)
            (sqlite-transaction db
              (lambda ()
                (sqlite-execute db "insert into task values (3)")
                (leave #f)))))
        (assert-equal '((("id" . 1))) (sqlite-execute db "select id from task")))))
  (test "rejects extra SQL and keeps workers disabled"
    (with-database
      (lambda (db)
        (assert-raises (sqlite-execute db "select 1; select 2"))
        (assert-raises (sqlite-execute db "pragma threads = 2"))
        (assert-equal '((("threads" . 0))) (sqlite-execute db "pragma threads"))))))
