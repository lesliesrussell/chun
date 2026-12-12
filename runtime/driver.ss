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

  (define commands
    (list (cons "run" cmd-run)
          (cons "build" cmd-build)
          (cons "test-prepare" cmd-test-prepare)))

  (scheme-start
    (lambda args
      (install-handlers)
      (when (null? args) (internal-error "no command"))
      (let ([entry (assoc (car args) commands)])
        (unless entry (internal-error "unknown command ~s" (car args)))
        (parse (cdr args) (cdr entry))))))
