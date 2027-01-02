#!/usr/bin/env bash
# Single-provider fan-out benchmark. Timings include process startup and I/O.
set -euo pipefail
index=$(realpath "$1")
compiler=$(realpath "$2")
root=$(mktemp -d)
trap 'rm -rf "$root"' EXIT
cd "$root"
pkg=@acme.demo.math
for rev in before after; do
    arg='int x'
    if [[ $rev == after ]]; then arg=''; fi
    echo "pub fnc a($arg): int { return 42; } pub fnc b(): int { return 41; }" >"$rev.atto"
    "$compiler" --emit-library pkg "$pkg" "$rev.atto" "$rev" >"$rev.pin"
    "$compiler" --describe-header "$rev/library.atto.h" >"$rev.json"
done
printf 'units,record_ms,save_ms,plan_ms,recompile\n'
pairs=()
for ((i=1; i<=1000; ++i)); do
    call='b()'
    if ((i % 10 == 0)); then call="a($i)"; fi
    echo "pub fnc main(): int { return $call; }" >"$i.atto"
    pairs+=("unit$i" "$i.atto")
    case $i in 100|500|1000) ;; *) continue ;; esac
    start=$(date +%s%3N)
    "$compiler" --scalar-callers pkg "$pkg" before/library.atto.h "${pairs[@]}" >edges.json
    recorded=$(date +%s%3N)
    id=$("$index" scalar-impact --save snapshots.db before.json edges.json | jq -er .snapshot)
    saved=$(date +%s%3N)
    "$index" scalar-impact --from snapshots.db "$id" after.json >plan.json
    done_ms=$(date +%s%3N)
    jq -e --argjson n "$i" '([range(10; $n+1; 10) | "unit\(.)"] | sort) as $expected |
        .recheck == $expected and .recompile == $expected' plan.json >/dev/null
    echo "$i,$((recorded-start)),$((saved-recorded)),$((done_ms-saved)),$((i/10))"
done
