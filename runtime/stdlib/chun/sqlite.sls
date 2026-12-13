(library (chun sqlite)
  (export sqlite-open sqlite-close sqlite-prepare sqlite-finalize
          sqlite-bind! sqlite-query sqlite-execute sqlite-transaction
          sqlite-null sqlite-null?)
  (import (except (chezscheme) reset))

  (define sqlite-null 'null)
  (define (sqlite-null? value) (eq? value sqlite-null))

  (define-record-type database (fields (mutable pointer)))
  (define-record-type statement (fields database (mutable pointer)))

  (define-syntax define-ffi
    (syntax-rules ()
      [(_ (name symbol arguments result) ...)
       (begin (define name (foreign-procedure symbol arguments result)) ...)]))

  (define-ffi
    (open "chun_sqlite_open" (string void*) int)
    (close "sqlite3_close" (void*) int)
    (error-string "sqlite3_errstr" (int) string)
    (error-message "sqlite3_errmsg" (void*) string)
    (autocommit "sqlite3_get_autocommit" (void*) int)
    (prepare "sqlite3_prepare_v2" (void* void* int void* void*) int)
    (finalize "sqlite3_finalize" (void*) int)
    (reset "sqlite3_reset" (void*) int)
    (parameter-count "sqlite3_bind_parameter_count" (void*) int)
    (clear-bindings "sqlite3_clear_bindings" (void*) int)
    (bind-null "sqlite3_bind_null" (void* int) int)
    (bind-integer "sqlite3_bind_int64" (void* int integer-64) int)
    (bind-real "sqlite3_bind_double" (void* int double) int)
    (bind-text "chun_sqlite_bind_text" (void* int void* int) int)
    (bind-blob "chun_sqlite_bind_blob" (void* int void* int) int)
    (step "sqlite3_step" (void*) int)
    (column-count "sqlite3_column_count" (void*) int)
    (column-name "sqlite3_column_name" (void* int) string)
    (column-type "sqlite3_column_type" (void* int) int)
    (column-integer "sqlite3_column_int64" (void* int) integer-64)
    (column-real "sqlite3_column_double" (void* int) double)
    (column-blob "sqlite3_column_blob" (void* int) void*)
    (column-text "sqlite3_column_text" (void* int) void*)
    (column-bytes "sqlite3_column_bytes" (void* int) int))

  (define (db-address who db)
    (unless (and (database? db) (database-pointer db))
      (assertion-violation who "expected an open SQLite database" db))
    (database-pointer db))

  (define (stmt-address who stmt)
    (unless (and (statement? stmt) (statement-pointer stmt))
      (assertion-violation who "expected an open SQLite statement" stmt))
    (statement-pointer stmt))

  (define (check who db status)
    (unless (zero? status)
      (error who (if (zero? db) (error-string status) (error-message db)) status)))

  (define (with-memory size procedure)
    (let ([address #f])
      (dynamic-wind
        (lambda () (set! address (foreign-alloc size)))
        (lambda () (procedure address))
        (lambda () (foreign-free address)))))

  (define (with-bytes bytes procedure)
    (let ([length (bytevector-length bytes)])
      (when (>= length (expt 2 31))
        (error 'sqlite "buffer is too large" length))
      (with-memory (+ length 1)
        (lambda (address)
          (do ([i 0 (+ i 1)]) ((= i length))
            (foreign-set! 'unsigned-8 address i (bytevector-u8-ref bytes i)))
          (foreign-set! 'unsigned-8 address length 0)
          (procedure address length)))))

  (define (read-bytes address length)
    (let ([bytes (make-bytevector length)])
      (do ([i 0 (+ i 1)]) ((= i length) bytes)
        (bytevector-u8-set! bytes i (foreign-ref 'unsigned-8 address i)))))

  (define (check-string who value)
    (unless (and (string? value)
                 (not (exists (lambda (ch) (char=? ch #\nul)) (string->list value))))
      (assertion-violation who "expected a string without NUL characters" value)))

  (define (sqlite-open path)
    (check-string 'sqlite-open path)
    (with-memory (foreign-sizeof 'void*)
      (lambda (slot)
        (foreign-set! 'void* slot 0 0)
        (let* ([status (open path slot)] [db (foreign-ref 'void* slot 0)])
          (unless (zero? status)
            (let ([message (if (zero? db) (error-string status) (error-message db))])
              (unless (zero? db) (close db))
              (error 'sqlite-open message status)))
          (make-database db)))))

  (define (sqlite-close db)
    (let ([address (db-address 'sqlite-close db)])
      (check 'sqlite-close address (close address))
      (database-pointer-set! db #f)))

  (define (sqlite-prepare db sql)
    (check-string 'sqlite-prepare sql)
    (let ([db-pointer (db-address 'sqlite-prepare db)]
          [pointer-size (foreign-sizeof 'void*)])
      (with-bytes (string->utf8 sql)
        (lambda (sql-address length)
          (with-memory (* 2 pointer-size)
            (lambda (slots)
              (let ([tail-slot (+ slots pointer-size)])
                (check 'sqlite-prepare db-pointer
                       (prepare db-pointer sql-address (+ length 1) slots tail-slot))
                (let ([stmt (foreign-ref 'void* slots 0)]
                      [tail (foreign-ref 'void* tail-slot 0)])
                  (when (zero? stmt)
                    (error 'sqlite-prepare "expected an SQL statement"))
                  (unless (for-all (lambda (byte) (memv byte '(9 10 12 13 32)))
                                   (bytevector->u8-list
                                     (read-bytes tail (- (+ sql-address length) tail))))
                    (finalize stmt)
                    (error 'sqlite-prepare "expected one SQL statement"))
                  (make-statement db stmt)))))))))

  (define (sqlite-finalize stmt)
    (let ([address (stmt-address 'sqlite-finalize stmt)])
      (statement-pointer-set! stmt #f)
      (check 'sqlite-finalize (database-pointer (statement-database stmt))
             (finalize address))))

  (define (bind! address index value)
    (cond
      [(sqlite-null? value) (bind-null address index)]
      [(and (integer? value) (exact? value) (<= (- (expt 2 63)) value (- (expt 2 63) 1)))
       (bind-integer address index value)]
      [(and (flonum? value) (finite? value)) (bind-real address index value)]
      [(string? value)
       (with-bytes (string->utf8 value)
         (lambda (bytes length) (bind-text address index bytes length)))]
      [(bytevector? value)
       (with-bytes value (lambda (bytes length) (bind-blob address index bytes length)))]
      [else (assertion-violation 'sqlite-bind! "unsupported parameter value" value)]))

  (define (sqlite-bind! stmt . values)
    (let ([address (stmt-address 'sqlite-bind! stmt)]
          [db (database-pointer (statement-database stmt))])
      (unless (= (length values) (parameter-count address))
        (error 'sqlite-bind! "incorrect number of parameters" (parameter-count address)))
      (check 'sqlite-bind! db (clear-bindings address))
      (guard (ex [else (clear-bindings address) (raise ex)])
        (let loop ([rest values] [index 1])
          (unless (null? rest)
            (check 'sqlite-bind! db (bind! address index (car rest)))
            (loop (cdr rest) (+ index 1)))))))

  (define (column-value address index)
    (case (column-type address index)
      [(1) (column-integer address index)]
      [(2) (column-real address index)]
      [(3) (let ([bytes (column-text address index)])
             (utf8->string (read-bytes bytes (column-bytes address index))))]
      [(4) (let ([bytes (column-blob address index)])
             (read-bytes bytes (column-bytes address index)))]
      [(5) sqlite-null]))

  (define (sqlite-query stmt)
    (let ([address (stmt-address 'sqlite-query stmt)]
          [db (database-pointer (statement-database stmt))])
      (dynamic-wind
        (lambda () (void))
        (lambda ()
          (let loop ([rows '()])
            (let ([status (step address)])
              (case status
                [(101) (reverse rows)]
                [(100)
                 (let read-row ([index (- (column-count address) 1)] [row '()])
                   (if (negative? index)
                       (loop (cons row rows))
                       (read-row (- index 1)
                         (cons (cons (column-name address index)
                                     (column-value address index))
                               row))))]
                [else (check 'sqlite-query db status)]))))
        (lambda () (reset address)))))

  (define (sqlite-execute db sql . bindings)
    (let ([stmt #f])
      (dynamic-wind
        (lambda () (set! stmt (sqlite-prepare db sql)))
        (lambda () (apply sqlite-bind! stmt bindings) (sqlite-query stmt))
        (lambda () (sqlite-finalize stmt)))))

  (define (sqlite-transaction db procedure)
    (let ([address (db-address 'sqlite-transaction db)])
      (dynamic-wind
        (lambda ()
          (when (zero? (autocommit address))
            (error 'sqlite-transaction "a transaction is already active"))
          (sqlite-execute db "BEGIN"))
        (lambda ()
          (call-with-values procedure
            (lambda results
              (sqlite-execute db "COMMIT")
              (apply values results))))
        (lambda ()
          (when (and (database-pointer db) (zero? (autocommit address)))
            (sqlite-execute db "ROLLBACK")))))))
