;; chun-bru
;; chun's in-process Scheme driver. Compiled into driver.boot at chun build
;; time; loading it (during Sbuild_heap) only installs `scheme-start`.
;;
;; Protocol (argv after the program name), built by the Rust side:
;;   <command> {--lib SRC OBJ} ... [--opt KEY VALUE] ... -- <rest>
;; Paths are absolute. Exit codes: 0 ok, 1 uncaught error in user code,
;; 2 bad driver invocation (a chun bug), 130 interrupted.

(suppress-greeting #t)

(let ()
  (define (eprintf fmt . args)
    (apply fprintf (current-error-port) fmt args))

  (define (internal-error fmt . args)
    (eprintf "chun internal error: ")
    (apply eprintf fmt args)
    (eprintf "~%")
    (exit 2))

  ;; Parse "--lib S O" / "--opt K V" pairs up to "--".
  (define (parse args k)
    (let loop ([args args] [libs '()] [opts '()])
      (cond
        [(null? args) (k (reverse libs) opts '())]
        [(string=? (car args) "--") (k (reverse libs) opts (cdr args))]
        [(and (string=? (car args) "--lib") (>= (length args) 3))
         (loop (cdddr args) (cons (cons (cadr args) (caddr args)) libs) opts)]
        [(and (string=? (car args) "--opt") (>= (length args) 3))
         (loop (cdddr args) libs (cons (cons (cadr args) (caddr args)) opts))]
        [else (internal-error "bad driver argument ~s" (car args))])))

  (define (opt opts key default)
    (cond [(assoc key opts) => cdr] [else default]))

  ;; A hint for the common, fixable failures. Returns #f when there is none.
  (define (hint-for c)
    (and (message-condition? c)
         (let ([msg (condition-message c)])
           (cond
             ;; chun-7e3
             [(and (string? msg) (irritants-condition? c)
                   (equal? msg "library ~s not found")
                   (let ([n (condition-irritants c)])
                     (and (pair? n) (pair? (car n)) (eq? (caar n) 'scheme))))
              "R7RS standard libraries such as (scheme base) come from a package: run `chun add akku-r7rs`"]
             [(and (string? msg) (irritants-condition? c)
                   (equal? msg "library ~s not found"))
              (format "check the import spelling; a library (a b c) lives at <libdir>/a/b/c.sls. ~
                       Library dirs: ~{~a~^, ~}. For a package, run `chun add <name>`."
                      (map car (library-directories)))]
             [else #f]))))

  ;; Uncaught conditions: print Chez's own message (plus a hint), exit 1.
  ;; Warnings are printed and execution continues, as in stock Chez.
  (define (flush-all)
    (flush-output-port (current-output-port))
    (flush-output-port (current-error-port)))

  (define (install-handlers)
    ;; Chez's exit does not flush buffered output (lost when stdout is a
    ;; pipe), so every exit, including one called by user code, flushes first.
    (let ([exit/orig (exit-handler)])
      (exit-handler (lambda args (flush-all) (apply exit/orig args))))
    (base-exception-handler
      (lambda (c)
        (fresh-line (current-output-port))
        (flush-output-port (current-output-port))
        (cond
          [(and (warning? c) (not (serious-condition? c)))
           (display-condition c (current-error-port))
           (newline (current-error-port))]
          [else
           (display-condition c (current-error-port))
           (newline (current-error-port))
           (let ([h (hint-for c)])
             (when h (eprintf "  hint: ~a~%" h)))
           (exit 1)])))
    (reset-handler (lambda () (exit 1)))
    (keyboard-interrupt-handler (lambda () (exit 130))))

  (define (setup-libs libs opts)
    (library-directories libs)
    (compile-imported-libraries #t)
    (compile-file-message #f)
    ;; chun-01y: compile each library to a per-process name, then rename it
    ;; into place (atomic), so concurrent chun commands in one project never
    ;; load a half-written object.
    (let ([tag (opt opts "pid" #f)])
      (when tag
        (compile-library-handler
          (lambda (src obj)
            (let* ([root (path-root obj)]
                   [tmp-root (string-append root ".tmp" tag)]
                   [tmp (string-append tmp-root "." (path-extension obj))]
                   [tmp-wpo (string-append tmp-root ".wpo")])
              (guard (c [#t (for-each (lambda (f) (when (file-exists? f) (delete-file f)))
                                      (list tmp tmp-wpo))
                            (raise c)])
                (compile-library src tmp))
              (when (file-exists? tmp-wpo)
                (rename-file tmp-wpo (string-append root ".wpo")))
              (rename-file tmp obj)))))))

  ;; run: rest = (file arg ...)
  (define (cmd-run libs opts rest)
    (when (null? rest) (internal-error "run: no file"))
    (setup-libs libs opts)
    ;; chun-01y: compile the program's imports while holding the project
    ;; lock chun passed in, then close it (releasing the lock) before the
    ;; program runs. Errors here are left for the real run to report.
    (let ([fd (opt opts "lockfd" #f)])
      (when fd
        (guard (c [#t (void)]) (compile-imports (car rest)))
        (close-port (open-fd-input-port (string->number fd)))))
    (command-line rest)
    (command-line-arguments (cdr rest))
    (load-program (car rest))
    ;; chun-icx: under `chun test`, record that the file ran to the end, so a
    ;; file that calls (exit 0) halfway is not mistaken for a pass.
    (let ([report (getenv "CHUN_TEST_REPORT")])
      (when (and report (not (string=? report "")))
        (let ([p (open-file-output-port report (file-options no-fail no-truncate append)
                   (buffer-mode block) (make-transcoder (utf-8-codec)))])
          (put-string p "done\t\t0\t\n")
          (close-port p))))
    (exit 0))

  ;; chun-il6
  ;; build: rest = (entry objdir out.so). Whole-program compiles the entry and
  ;; every library it imports into one object file. Objects (and .wpo files)
  ;; go to objdir, which must not be shared with `run`'s object tree: objects
  ;; compiled without .wpo files would be silently left out.
  (define (cmd-build libs opts rest)
    (unless (= (length rest) 3) (internal-error "build: want entry objdir out"))
    (let* ([entry (car rest)] [objdir (cadr rest)] [out (caddr rest)]
           [prog-so (string-append objdir "/" (path-root (path-last entry)) ".so")]
           [prog-wpo (string-append (path-root prog-so) ".wpo")])
      (setup-libs libs opts)
      (generate-wpo-files #t)
      (generate-inspector-information #f)
      (optimize-level (string->number (opt opts "optimize-level" "2")))
      (mkdir-p objdir)
      (compile-program entry prog-so)
      (let ([missing (compile-whole-program prog-wpo out)])
        (unless (null? missing)
          (eprintf "error: could not compile these libraries into the executable: ~{~s~^ ~}~%" missing)
          (eprintf "  hint: they have no whole-program (.wpo) form; delete .chun/obj-build and rebuild~%")
          (exit 1)))
      (exit 0)))

  (define (mkdir-p dir)
    (unless (or (string=? dir "") (file-directory? dir))
      (mkdir-p (path-parent dir))
      (mkdir dir)))

  ;; chun-01y
  (define (compile-imports file)
    (let ([form (call-with-input-file file read)])
      (when (and (pair? form) (eq? (car form) 'import))
        (apply environment (cdr form)))))

  ;; chun-hcy
  ;; test-prepare: rest = files. Compiles every library the files import, so
  ;; parallel test workers find up-to-date objects instead of racing to write
  ;; the same .so. Errors are ignored here; each worker reports its own.
  (define (cmd-test-prepare libs opts rest)
    (setup-libs libs opts)
    (for-each
      (lambda (file)
        (guard (c [#t (void)])
          (let ([form (call-with-input-file file read)])
            (when (and (pair? form) (eq? (car form) 'import))
              (apply environment (cdr form))))))
      rest)
    (exit 0))

  ;; chun-q6d
  ;; Package support: Scheme data is parsed with Chez's own reader and handed
  ;; to the Rust side as tab-separated lines.
  (define (name->string n) (if (string? n) n (format "~s" n)))
  (define (field key fields)
    (let ([e (and (list? fields) (assq key (filter pair? fields)))]) (and e (cdr e))))

  ;; akku-index: rest = (index-file). Prints, per release with a URL lock:
  ;;   P <name> <version> <url> <sha256>   then   D <dep-name> <range> ...
  (define (cmd-akku-index libs opts rest)
    (define (emit-version name vf)
      (let* ([ver (field 'version vf)]
             [lock (field 'lock vf)]
             [loc (and lock (field 'location lock))]
             [url (and loc (pair? loc) (field 'url loc))]
             [content (and lock (field 'content lock))]
             [sha (and content (pair? content) (field 'sha256 content))])
        (when (and ver url sha (string? (car ver)) (string? (car url)) (string? (car sha)))
          (printf "P\t~a\t~a\t~a\t~a~%" (name->string name) (car ver) (car url) (car sha))
          (for-each
            (lambda (d)
              ;; chun-icx: report unreadable forms instead of dropping them.
              (if (and (list? d) (= (length d) 2) (string? (cadr d))
                       (or (string? (car d)) (list? (car d))))
                  (printf "D\t~a\t~a~%" (name->string (car d)) (cadr d))
                  (printf "BAD~%")))
            (or (field 'depends vf) '())))))
    (call-with-input-file (car rest)
      (lambda (in)
        (let loop ()
          (let ([x (read in)])
            (unless (eof-object? x)
              (when (and (pair? x) (eq? (car x) 'package))
                (let ([name (field 'name (cdr x))] [versions (field 'versions (cdr x))])
                  (when (and name versions)
                    (for-each (lambda (vf) (emit-version (car name) vf)) versions))))
              (loop))))))
    (exit 0))

  ;; Read Akku.manifest as data. The import and any other top-level forms
  ;; are inert. Only the single akku-package declaration supplies metadata.
  (define (cmd-akku-manifest libs opts rest)
    (let ([decl
           (call-with-input-file (car rest)
             (lambda (in)
               (let loop ([found #f])
                 (let ([x (read in)])
                   (cond
                     [(eof-object? x) found]
                     [(and (pair? x) (eq? (car x) 'akku-package))
                      (when found (error 'Akku.manifest "multiple akku-package declarations"))
                      (loop x)]
                     [else (loop found)])))))])
      (define (safe text)
        (unless (and (string? text)
                     (> (string-length text) 0)
                     (not (exists (lambda (c) (eq? (char-general-category c) (quote Cc))) (string->list text))))
          (error 'Akku.manifest "expected a non-empty string without control characters" text))
        text)
      (unless (and (list? decl) (>= (length decl) 2)
                   (list? (cadr decl)) (= (length (cadr decl)) 2))
        (error 'Akku.manifest "expected (akku-package (name version) ...)"))
      (let ([identity (cadr decl)])
        (printf "P\t~a\t~a~%" (safe (name->string (car identity))) (safe (cadr identity))))
      (for-each
        (lambda (d)
          (unless (and (list? d) (= (length d) 2))
            (error 'Akku.manifest "expected (name range) in depends" d))
          (printf "D\t~a\t~a~%" (safe (name->string (car d))) (safe (cadr d))))
        (or (field 'depends (cddr decl)) '())))
    (exit 0))

  ;; scan-libs: rest = (root relpath ...). For each file prints
  ;;   L <relpath> <component> ...   for (library (name ...) ...)
  ;;   R7 <relpath>                  for (define-library ...)
  ;; and nothing for anything else (or unreadable files).
  (define (cmd-scan-libs libs opts rest)
    (let ([root (car rest)])
      (for-each
        (lambda (rel)
          (guard (c [#t (when (and (error? c) (message-condition? c)
                                   (equal? (condition-message c) "library name part contains a tab or line break"))
                          (printf "E\t~a\t~a~%" rel (condition-message c)))])
            (let ([form (let ([f (string-append root "/" rel)])
                          ;; chun-ul5: retry with the R7RS spellings rewritten
                          (guard (c [#t (let ([in (open-input-string
                                                    (r7-text->chez (call-with-input-file f get-string-all)))])
                                          (read in))])
                            (call-with-input-file f read)))])
              (when (pair? form)
                (case (car form)
                  [(library)
                   (let ([parts (filter (lambda (x) (or (symbol? x) (string? x)))
                                        (if (pair? (cdr form)) (cadr form) '()))])
                     (unless (null? parts)
                       (check-name-parts parts) ; chun-3ie: caught below as E
                       (printf "L\t~a~{\t~a~}~%" rel
                               (map (lambda (x) (if (symbol? x) (symbol->string x) x)) parts))))]
                  [(define-library) (printf "R7\t~a~%" rel)])))))
        (cdr rest)))
    (exit 0))

  ;; chun-ul5
  ;; R7RS define-library -> R6RS library, after Akku's (akku lib r7rs):
  ;; numeric name parts become :N, (srfi N ...) imports become (srfi :N ...),
  ;; export renames are rewritten, cond-expand is decided for Chez at install
  ;; time, and library-level include/include-ci/include-library-declarations
  ;; are inlined (so no asset bookkeeping is needed for them).

  ;; Chez's reader lacks a few R7RS spellings; rewrite them outside strings,
  ;; comments and |symbols|.
  (define (r7-text->chez s)
    (let ([n (string-length s)] [out (open-output-string)])
      (define (at? i lit)
        (let ([m (string-length lit)])
          (and (<= (+ i m) n) (string-ci=? (substring s i (+ i m)) lit))))
      (define (delim? i)
        (or (>= i n) (memv (string-ref s i) '(#\space #\tab #\newline #\return #\( #\) #\" #\; #\'))))
      (let loop ([i 0])
        (when (< i n)
          (let ([c (string-ref s i)])
            (cond
              [(char=? c #\")
               (write-char c out)
               (let str ([j (+ i 1)])
                 (cond
                   [(>= j n) (loop j)]
                   [(char=? (string-ref s j) #\\)
                    (write-char #\\ out)
                    (when (< (+ j 1) n) (write-char (string-ref s (+ j 1)) out))
                    (str (+ j 2))]
                   [(char=? (string-ref s j) #\") (write-char #\" out) (loop (+ j 1))]
                   [else (write-char (string-ref s j) out) (str (+ j 1))]))]
              [(char=? c #\|)
               ;; |sym| with R7RS escapes -> an R6RS identifier using \xHH;
               ;; (Chez has no \| inside |...|, and #!r6rs mode no |...|).
               (let sym ([j (+ i 1)] [acc '()])
                 (define (emit chars)
                   (let ([cs (reverse chars)])
                     (if (null? cs)
                         (display "||" out)
                         (let each ([cs cs] [first? #t])
                           (unless (null? cs)
                             (let ([ch (car cs)])
                               (if (or (char-alphabetic? ch)
                                       (memv ch (string->list "!$%&*/:<=>?^_~"))
                                       (and (not first?)
                                            (or (char-numeric? ch) (memv ch '(#\+ #\- #\. #\@)))))
                                   (if (< (char->integer ch) 128)
                                       (write-char ch out)
                                       (fprintf out "\\x~x;" (char->integer ch)))
                                   (fprintf out "\\x~x;" (char->integer ch))))
                             (each (cdr cs) #f))))))
                 (cond
                   [(>= j n) (emit acc) (loop j)]
                   [(char=? (string-ref s j) #\|) (emit acc) (loop (+ j 1))]
                   [(and (char=? (string-ref s j) #\\) (< (+ j 1) n))
                    (let ([e (string-ref s (+ j 1))])
                      (case e
                        [(#\x #\X)
                         (let ([semi (let f ([k (+ j 2)]) (cond [(>= k n) #f] [(char=? (string-ref s k) #\;) k] [else (f (+ k 1))]))])
                           (let ([v (and semi (string->number (substring s (+ j 2) semi) 16))])
                             (if v
                                 (sym (+ semi 1) (cons (integer->char v) acc))
                                 (sym (+ j 2) (cons e acc)))))]
                        [(#\a) (sym (+ j 2) (cons #\alarm acc))]
                        [(#\b) (sym (+ j 2) (cons #\backspace acc))]
                        [(#\t) (sym (+ j 2) (cons #\tab acc))]
                        [(#\n) (sym (+ j 2) (cons #\newline acc))]
                        [(#\r) (sym (+ j 2) (cons #\return acc))]
                        [else (sym (+ j 2) (cons e acc))]))]
                   [else (sym (+ j 1) (cons (string-ref s j) acc))]))]
              ;; chun-3ie: datum comment; not a line comment
              [(at? i "#;") (display "#;" out) (loop (+ i 2))]
              [(char=? c #\;)
               (let cmt ([j i])
                 (cond
                   [(or (>= j n) (char=? (string-ref s j) #\newline)) (loop j)]
                   [else (write-char (string-ref s j) out) (cmt (+ j 1))]))]
              [(at? i "#|")
               (let blk ([j i] [depth 0])
                 (cond
                   [(>= j n) (loop j)]
                   [(at? j "#|") (display "#|" out) (blk (+ j 2) (+ depth 1))]
                   [(at? j "|#")
                    (display "|#" out)
                    (if (= depth 1) (loop (+ j 2)) (blk (+ j 2) (- depth 1)))]
                   [else (write-char (string-ref s j) out) (blk (+ j 1) depth)]))]
              [(and (at? i "#\\null") (delim? (+ i 6))) (display "#\\nul" out) (loop (+ i 6))]
              [(and (at? i "#\\escape") (delim? (+ i 8))) (display "#\\esc" out) (loop (+ i 8))]
              [(at? i "#\\")
               ;; any other character literal, e.g. #\( or #\" or #\;
               (display "#\\" out)
               (when (< (+ i 2) n) (write-char (string-ref s (+ i 2)) out))
               (loop (+ i 3))]
              [(at? i "#u8(") (display "#vu8(" out) (loop (+ i 4))]
              [else (write-char c out) (loop (+ i 1))]))))
      (get-output-string out)))

  (define (split-path-string s)
    (let loop ([cs (string->list s)] [cur '()] [acc '()])
      (cond
        [(null? cs) (reverse (cons (list->string (reverse cur)) acc))]
        [(memv (car cs) '(#\/ #\\)) (loop (cdr cs) '() (cons (list->string (reverse cur)) acc))]
        [else (loop (cdr cs) (cons (car cs) cur) acc)])))

  ;; chun-3ie: name parts travel to the Rust side as tab-separated lines.
  (define (check-name-parts parts)
    (for-each
      (lambda (x)
        (let ([str (format "~a" x)])
          (when (exists (lambda (c) (memv c '(#\tab #\newline #\return))) (string->list str))
            (error 'library "library name part contains a tab or line break" str))))
      parts))

  (define (one-line str)
    (list->string (map (lambda (c) (if (memv c '(#\tab #\newline #\return)) #\space c))
                       (string->list str))))

  (define (cyclic? x)
    (let ([open (make-eq-hashtable)] [done (make-eq-hashtable)])
      (let walk ([x x])
        (cond
          [(not (or (pair? x) (vector? x))) #f]
          [(hashtable-ref open x #f) #t]
          [(hashtable-ref done x #f) #f]
          [else
           (hashtable-set! open x #t)
           (let ([r (if (pair? x)
                        (or (walk (car x)) (walk (cdr x)))
                        (exists walk (vector->list x)))])
             (hashtable-delete! open x)
             (hashtable-set! done x #t)
             r)]))))

  (define (read-r7-forms file fold-case?)
    (let* ([text (call-with-input-file file get-string-all)]
           [in (open-input-string (r7-text->chez (if (eof-object? text) "" text)))])
      (parameterize ([case-sensitive (not fold-case?)])
        (let loop ([acc '()])
          (let ([x (read in)])
            (if (eof-object? x) (reverse acc) (loop (cons x acc))))))))

  (define r7-features
    '(r7rs exact-closed exact-complex ieee-float full-unicode ratios r6rs syntax-case chezscheme))

  (define r7-builtin-libraries
    '((scheme base) (scheme case-lambda) (scheme char) (scheme complex) (scheme cxr)
      (scheme eval) (scheme file) (scheme inexact) (scheme lazy) (scheme load)
      (scheme process-context) (scheme read) (scheme repl) (scheme time) (scheme write)
      (scheme r5rs) (scheme)))

  (define (r7-library-available? name)
    (and (list? name) (pair? name)
         (or (member name r7-builtin-libraries)
             (memq (car name) '(rnrs chezscheme srfi)))))

  (define (r7-feature? req)
    (cond
      [(symbol? req) (and (memq req r7-features) #t)]
      [(and (pair? req) (eq? (car req) 'library) (pair? (cdr req)))
       (r7-library-available? (cadr req))]
      [(and (pair? req) (eq? (car req) 'and)) (for-all r7-feature? (cdr req))]
      [(and (pair? req) (eq? (car req) 'or)) (exists r7-feature? (cdr req))]
      [(and (pair? req) (eq? (car req) 'not) (pair? (cdr req))) (not (r7-feature? (cadr req)))]
      [else #f]))

  (define (r7-name->r6 name)
    (map (lambda (x) (if (and (integer? x) (exact? x))
                         (string->symbol (format ":~a" x))
                         x))
         name))

  (define (r7-import-set->r6 set)
    (cond
      [(and (pair? set) (memq (car set) '(only except prefix rename)) (pair? (cdr set)))
       `(,(car set) ,(r7-import-set->r6 (cadr set)) ,@(cddr set))]
      [(and (pair? set) (eq? (car set) 'srfi) (pair? (cdr set)) (integer? (cadr set)))
       `(srfi ,(string->symbol (format ":~a" (cadr set))) ,@(cddr set))]
      ;; chun-3ie: R6RS-style (library <name>) reference
      [(and (pair? set) (eq? (car set) 'library) (pair? (cdr set)) (null? (cddr set))
            (list? (cadr set)))
       `(library ,(r7-name->r6 (cadr set)))]
      [(and (pair? set) (memq (car set) '(for library)))
       `(library ,(r7-name->r6 set))]
      [(list? set) (r7-name->r6 set)]
      [else (error 'define-library "invalid import set" set)]))

  ;; Returns the R6RS library form for the define-library form `def`, read
  ;; from `file`.
  (define (r7-translate def file)
    (define imports '())
    (define exports '())
    (define body '())
    ;; chun-3ie: an include names a file of this package. Absolute paths and
    ;; `..` are refused (and chun does not unpack symlinks), so a package
    ;; cannot pull other files of the machine into its code.
    (define (rel-to f)
      (when (or (string=? f "") (path-absolute? f)
                (member ".." (split-path-string f)))
        (error 'define-library "include path must stay inside the package" f))
      (string-append (path-parent file) "/" f))
    (define (decl! d depth)
      (unless (pair? d) (error 'define-library "invalid library declaration" d))
      (case (car d)
        [(import) (set! imports (append imports (map r7-import-set->r6 (cdr d))))]
        [(export)
         (set! exports
           (append exports
             (map (lambda (e)
                    (cond
                      [(symbol? e) e]
                      [(and (list? e) (= (length e) 3) (eq? (car e) 'rename))
                       `(rename (,(cadr e) ,(caddr e)))]
                      [else (error 'define-library "invalid export spec" e)]))
                  (cdr d))))]
        [(begin) (set! body (append body (cdr d)))]
        [(include include-ci)
         (for-each
           (lambda (f)
             (unless (string? f) (error 'define-library "include wants file names" d))
             (set! body (append body (read-r7-forms (rel-to f) (eq? (car d) 'include-ci)))))
           (cdr d))]
        [(include-library-declarations)
         (when (> depth 100) (error 'define-library "included declarations nest too deeply" d))
         (for-each
           (lambda (f)
             (unless (string? f) (error 'define-library "include wants file names" d))
             (for-each (lambda (x) (decl! x (+ depth 1))) (read-r7-forms (rel-to f) #f)))
           (cdr d))]
        [(cond-expand)
         (let loop ([cl (cdr d)])
           (when (pair? cl)
             (let ([c (car cl)])
               (unless (pair? c) (error 'define-library "invalid cond-expand clause" c))
               (if (or (and (eq? (car c) 'else) (null? (cdr cl))) (r7-feature? (car c)))
                   (for-each (lambda (x) (decl! x depth)) (cdr c))
                   (loop (cdr cl))))))]
        [else (set! body (append body (list d)))]))
    (unless (and (list? def) (>= (length def) 2) (list? (cadr def)))
      (error 'define-library "invalid define-library form"))
    (for-each (lambda (d) (decl! d 0)) (cddr def))
    `(library ,(r7-name->r6 (cadr def)) (export ,@exports) (import ,@imports) ,@body))

  ;; r7-translate: rest = (root outroot rel ...). Writes outroot/rel (.sls)
  ;; and prints   R <rel> <original name> <component> ...
  ;; or           E <rel> <message>        when the file cannot be converted.
  (define (cmd-r7-translate libs opts rest)
    (let ([root (car rest)] [outroot (cadr rest)])
      (for-each
        (lambda (rel)
          (let ([src (string-append root "/" rel)])
            (guard (c [#t (printf "E\t~a\t~a~%" rel
                                  (one-line
                                    (call-with-string-output-port
                                      (lambda (p) (display-condition c p)))))])
              (let* ([forms (read-r7-forms src #f)]
                     [def (find (lambda (f) (and (pair? f) (eq? (car f) 'define-library))) forms)]
                     [lib (r7-translate def src)]
                     ;; chun-3ie: rel + .sls, so foo.sld and foo.sls never collide
                     [out (string-append outroot "/" rel ".sls")])
                (check-name-parts (cadr lib))
                (mkdir-p (path-parent out))
                (when (file-exists? out) (delete-file out))
                (call-with-output-file out
                  (lambda (p)
                    (display ";; Converted from R7RS by chun; do not edit.\n" p)
                    ;; No #n= labels: the reader shares objects such as "" and
                    ;; Chez may read this file in #!r6rs mode. Real cycles
                    ;; (from #n= in the source) cannot be written that way.
                    (when (cyclic? lib)
                      (error 'define-library "cyclic data (#n= labels) is not supported"))
                    (parameterize ([print-graph #f] [print-radix 10] [print-gensym #t]
                                   [print-unicode #f])
                      (pretty-print lib p))))
                (printf "R\t~a\t~s~{\t~a~}~%" rel (cadr def)
                        (map (lambda (x) (format "~a" x)) (cadr lib)))))))
        (cddr rest)))
    (exit 0))

  (define commands
    (list (cons "run" cmd-run)
          (cons "build" cmd-build)
          (cons "test-prepare" cmd-test-prepare)
          (cons "akku-index" cmd-akku-index)
          (cons "akku-manifest" cmd-akku-manifest)
          (cons "scan-libs" cmd-scan-libs)
          (cons "r7-translate" cmd-r7-translate))) ; chun-ul5

  (scheme-start
    (lambda args
      (install-handlers)
      (when (null? args) (internal-error "no command"))
      (let ([entry (assoc (car args) commands)])
        (unless entry (internal-error "unknown command ~s" (car args)))
        (parse (cdr args) (cdr entry))))))
