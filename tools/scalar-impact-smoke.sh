#!/usr/bin/env bash
# Exercise the real compiler, refresh one affected consumer and relink both.
set -euo pipefail
index=$(realpath "$1")
compiler=$(realpath "$2")
root=$(mktemp -d)
trap 'rm -rf "$root"' EXIT
cd "$root"
pkg=@acme.demo.math
echo 'pub fnc a(int x): int { return x+1; } pub fnc b(): int { return 40; }' >before.atto
echo 'pub fnc a(): int { return 42; } pub fnc b(): int { return 41; }' >after.atto
for rev in before after; do
    "$compiler" --emit-library pkg "$pkg" "$rev.atto" "$rev" >"$rev.pin"
    rm "$rev.atto"
    "$compiler" --describe-header "$rev/library.atto.h" >"$rev.json"
done
echo 'pub fnc main(): int { return a(41); }' >first.atto
echo 'pub fnc main(): int { return b(); }' >second.atto
for name in first second; do
    "$compiler" --use-header pkg "$pkg" before/library.atto.h "$name.atto" "$name.o"
done
rm second.atto
digest=$(sha256sum before.json | cut -d' ' -f1)
printf '{"schema":"atto-scalar-callers-v1","before_sha256":"%s","callers":{"first":["a"],"second":["b"]}}\n' "$digest" >edges.json
"$index" scalar-impact before.json after.json edges.json >plan.json
jq -e '.recheck == ["first"] and .recompile == ["first"]' plan.json
if "$compiler" --use-header pkg "$pkg" after/library.atto.h first.atto invalid.o 2>err; then exit 1; fi
grep -q call_arity err
echo 'pub fnc main(): int { return a(); }' >first.atto
while read -r name; do
    "$compiler" --use-header pkg "$pkg" after/library.atto.h "$name.atto" "$name.new.o"
    mv "$name.new.o" "$name.o"
done < <(jq -r '.recompile[]' plan.json)
for name in first second; do
    cc "$name.o" after/library.o -o "$name"
    result=0
    "./$name" || result=$?
    echo "$name returned $result"
    if test "$name" = first; then test "$result" = 42; else test "$result" = 41; fi
done
