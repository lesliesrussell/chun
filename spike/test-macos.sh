#!/usr/bin/env bash
# chun-giv: spike acceptance test (macOS). Builds the single executable, then runs
# a copy of it in a sandbox that denies every read under /opt/homebrew and
# /usr/local (where Chez lives), with an empty environment.
set -euo pipefail
cd "$(dirname "$0")"
./build.sh >/dev/null
work=$(mktemp -d); trap 'rm -rf "$work"' EXIT
cp build/hello "$work/hello"
fail() { echo "FAIL: $*" >&2; exit 1; }

# The sandbox must actually hide Chez, or the test proves nothing.
if sandbox-exec -f nochez.sb /opt/homebrew/bin/chez -q </dev/null >/dev/null 2>&1; then
  fail "sandbox does not hide chez"
fi
out=$(cd "$work" && env -i PATH=/usr/bin:/bin sandbox-exec -f "$OLDPWD/nochez.sb" ./hello bare) || fail "hello exited $?"
[[ "$out" == "hello, bare" ]] || fail "unexpected output: $out"
set +e
(cd "$work" && env -i PATH=/usr/bin:/bin sandbox-exec -f "$OLDPWD/nochez.sb" ./hello x --exit7) >/dev/null; [[ $? == 7 ]] || fail "exit code not propagated"
err=$(cd "$work" && env -i PATH=/usr/bin:/bin sandbox-exec -f "$OLDPWD/nochez.sb" ./hello x --fail 2>&1 >/dev/null); rc=$?
set -e
[[ $rc == 70 ]] || fail "uncaught error should exit 70, got $rc"
[[ "$err" == *"deliberate failure"* ]] || fail "error message missing: $err"
if otool -L "$work/hello" | tail -n +2 | grep -v -E '^\s+/usr/lib/' ; then fail "links a non-system library"; fi
echo "PASS: spike binary runs with Chez hidden ($(du -h build/hello | cut -f1))"
