#!/usr/bin/env bash
# chun-giv: spike build — single self-contained executable from app/main.ss
set -euo pipefail
cd "$(dirname "$0")"
CHEZ=${CHEZ:-chez}
CHEZ_LIB=${CHEZ_LIB:-/opt/homebrew/opt/chezscheme/lib/csv10.4.1/tarm64osx}
case "$(uname)" in
  Darwin) SYSLIBS="-lm -liconv -lncurses" ;;
  *)      SYSLIBS="-lm -ldl -lpthread -lrt" ;;
esac
rm -rf build && mkdir -p build/obj
cp "$CHEZ_LIB/petite.boot" "$CHEZ_LIB/scheme.boot" build/
"$CHEZ" -q <<'SCM'
(generate-wpo-files #t)
(compile-imported-libraries #t)
(library-directories '(("app/lib" . "build/obj")))
(optimize-level 2)
(compile-program "app/main.ss" "build/main.so")
(define missing (compile-whole-program "build/main.wpo" "build/app.so"))
(unless (null? missing) (error 'spike "libraries not whole-program compiled" missing))
(compile-file "launcher.ss" "build/launcher.so")
(make-boot-file "build/launcher.boot" '("scheme" "petite") "build/launcher.so")
SCM
cc -O2 -I"$CHEZ_LIB" -o build/hello main.c blobs.S \
   "$CHEZ_LIB/libkernel.a" "$CHEZ_LIB/liblz4.a" "$CHEZ_LIB/libz.a" $SYSLIBS
ls -la build/hello
