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

  (define (setup-libs libs)
    (library-directories libs)
    (compile-imported-libraries #t)
    (compile-file-message #f))

  ;; run: rest = (file arg ...)
  (define (cmd-run libs opts rest)
    (when (null? rest) (internal-error "run: no file"))
    (setup-libs libs)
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
      (setup-libs libs)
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

  ;; chun-hcy
  ;; test-prepare: rest = files. Compiles every library the files import, so
  ;; parallel test workers find up-to-date objects instead of racing to write
  ;; the same .so. Errors are ignored here; each worker reports its own.
  (define (cmd-test-prepare libs opts rest)
    (setup-libs libs)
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

  ;; scan-libs: rest = (root relpath ...). For each file prints
  ;;   L <relpath> <component> ...   for (library (name ...) ...)
  ;;   R7 <relpath>                  for (define-library ...)
  ;; and nothing for anything else (or unreadable files).
  (define (cmd-scan-libs libs opts rest)
    (let ([root (car rest)])
      (for-each
        (lambda (rel)
          (guard (c [#t (void)])
            (let ([form (call-with-input-file (string-append root "/" rel) read)])
              (when (pair? form)
                (case (car form)
                  [(library)
                   (let ([parts (filter (lambda (x) (or (symbol? x) (string? x)))
                                        (if (pair? (cdr form)) (cadr form) '()))])
                     (unless (null? parts)
                       (printf "L\t~a~{\t~a~}~%" rel
                               (map (lambda (x) (if (symbol? x) (symbol->string x) x)) parts))))]
                  [(define-library) (printf "R7\t~a~%" rel)])))))
        (cdr rest)))
    (exit 0))

  (define commands
    (list (cons "run" cmd-run)
          (cons "build" cmd-build)
          (cons "test-prepare" cmd-test-prepare)
          (cons "akku-index" cmd-akku-index)
          (cons "scan-libs" cmd-scan-libs)))

  (scheme-start
    (lambda args
      (install-handlers)
      (when (null? args) (internal-error "no command"))
      (let ([entry (assoc (car args) commands)])
        (unless entry (internal-error "unknown command ~s" (car args)))
        (parse (cdr args) (cdr entry))))))
