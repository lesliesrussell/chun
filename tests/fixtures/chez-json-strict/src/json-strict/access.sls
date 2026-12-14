;; chez-json-9dt.7
;; (json-strict access): small helpers for parsed values. Deliberately small:
;; a path is a list of keys (strings) and indices (exact integers), nothing
;; more. This is not a query language.
;;
;;   (json-ref v '("users" 0 "name"))            => the value, or a not-found error
;;   (json-ref v '("users" 0 "name") "anon")     => the value, or "anon"
;;   (json-ref v "id")                           ; a single key or index needs no list
;;   (json-set v '("users" 0 "name") "Ada")      => a new value; V is unchanged
;;   (json-update v '("hits") (lambda (n) (+ n 1)) 0)
;;   (json-alists->hashtables v), (json-hashtables->alists v)
(library (json-strict access)
  (export json-ref json-set json-update
          json-alists->hashtables json-hashtables->alists)
  (import (chezscheme) (json-strict core))

  (define (path->list who path)
    (let ([p (if (list? path) path (list path))])
      (for-each
        (lambda (step)
          (unless (or (string? step) (and (integer? step) (exact? step) (>= step 0)))
            (assertion-violation who "a path step must be a string key or an index" step)))
        p)
      p))

  (define (object? v) (or (null? v) (and (pair? v) (pair? (car v))) (hashtable? v)))

  ;; chez-json-9dt.10
  ;; Alist keys may be strings or, as the writer allows, symbols; a step
  ;; names a key by its text either way.
  (define (key-text k)
    (cond [(string? k) k] [(symbol? k) (symbol->string k)] [else #f]))
  (define (key=? k step) (let ([t (key-text k)]) (and t (string=? t step))))
  (define (find-member step ms)
    (cond [(null? ms) #f] [(key=? (caar ms) step) (car ms)] [else (find-member step (cdr ms))]))
  (define (text-key who k)
    (or (key-text k) (raise-json-error who 'invalid-key "an object key must be a string or symbol" k)))

  ;; The child of V at STEP, or the unique value MISSING.
  (define missing (list 'missing))
  (define (child v step)
    (cond
      [(string? step)
       (cond
         [(hashtable? v) (hashtable-ref v step missing)]
         [(and (list? v) (object? v))
          (let ([p (find-member step v)]) (if p (cdr p) missing))]
         [else missing])]
      [(and (vector? v) (< step (vector-length v))) (vector-ref v step)]
      [else missing]))

  (define (not-found who path k)
    (raise-json-error who 'not-found
      (format "nothing at ~s (stopped at step ~a of ~a)" path (+ k 1) (length path))
      path))

  (define json-ref
    (case-lambda
      [(v path) (ref 'json-ref v path #f missing)]
      [(v path default) (ref 'json-ref v path #t default)]))

  (define (ref who v path default? default)
    (let ([steps (path->list who path)])
      (let loop ([v v] [rest steps] [k 0])
        (if (null? rest)
            v
            (let ([c (child v (car rest))])
              (cond
                [(not (eq? c missing)) (loop c (cdr rest) (+ k 1))]
                [default? default]
                [else (not-found who steps k)]))))))

  ;; A new value with the value at PATH replaced by NEW. Everything off the
  ;; path is shared with V. The last step may name a key the object doesn't
  ;; have yet (it is added at the end), but every step before it must exist,
  ;; and an index must be in range.
  (define (json-set v path new)
    (let ([steps (path->list 'json-set path)])
      (let walk ([v v] [rest steps] [k 0])
        (if (null? rest)
            new
            (let* ([step (car rest)]
                   [c (child v step)]
                   [last? (null? (cdr rest))])
              (when (and (eq? c missing) (not (and last? (string? step) (object? v))))
                (not-found 'json-set steps k))
              (let ([new-child (if (eq? c missing) new (walk c (cdr rest) (+ k 1)))])
                (cond
                  [(vector? v)
                   (let ([copy (vector-copy v)]) (vector-set! copy step new-child) copy)]
                  [(hashtable? v)
                   (let ([copy (hashtable-copy v #t)]) (hashtable-set! copy step new-child) copy)]
                  [(eq? c missing) (append v (list (cons step new-child)))]
                  [else
                   ;; Replace the first member with this key, in place,
                   ;; keeping the key as it was written.
                   (let loop ([ms v])
                     (if (key=? (caar ms) step)
                         (cons (cons (caar ms) new-child) (cdr ms))
                         (cons (car ms) (loop (cdr ms)))))])))))))

  ;; (json-set v path (proc (json-ref v path [default])))
  (define json-update
    (case-lambda
      [(v path proc) (json-set v path (proc (ref 'json-update v path #f missing)))]
      [(v path proc default) (json-set v path (proc (ref 'json-update v path #t default)))]))

  ;; Every alist object in V becomes a hashtable (string-hash, string=?);
  ;; symbol keys become strings.
  ;; With a repeated key, the last value wins, as when parsing.
  (define (json-alists->hashtables v)
    (cond
      [(vector? v) (vector-map json-alists->hashtables v)]
      [(hashtable? v)
       (let ([h (make-hashtable string-hash string=?)])
         (let-values ([(keys values) (hashtable-entries v)])
           (vector-for-each
             (lambda (k x)
               (hashtable-set! h (text-key 'json-alists->hashtables k) (json-alists->hashtables x)))
             keys values))
         h)]
      [(and (list? v) (object? v))
       (let ([h (make-hashtable string-hash string=?)])
         (for-each
           (lambda (m)
             (hashtable-set! h (text-key 'json-alists->hashtables (car m)) (json-alists->hashtables (cdr m))))
           v)
         h)]
      [else v]))

  ;; Every hashtable object in V becomes an alist, its keys sorted, so the
  ;; result is the same every time.
  (define (json-hashtables->alists v)
    (cond
      [(vector? v) (vector-map json-hashtables->alists v)]
      [(hashtable? v)
       (let-values ([(keys values) (hashtable-entries v)])
         (list-sort (lambda (a b) (string<? (car a) (car b)))
                    (map (lambda (k x) (cons (text-key 'json-hashtables->alists k) (json-hashtables->alists x)))
                         (vector->list keys) (vector->list values))))]
      [(and (list? v) (object? v))
       (map (lambda (m) (cons (car m) (json-hashtables->alists (cdr m)))) v)]
      [else v])))
