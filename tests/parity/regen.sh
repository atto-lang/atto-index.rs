#!/usr/bin/env bash
# Regenerate parity facts from both compilers.
#   ATTOC=<atto-source.rs attoc>  JAVA_CP=<atto-source.java classes:deps>  ./regen.sh
set -euo pipefail
cd "$(dirname "$0")"
for f in *.atto; do
  b=${f%.atto}
  "$ATTOC" --check "$f" --index "$b.rs.jsonl" --index-unit "src/$f" >/dev/null 2>&1 || true
  "${JAVA:-java}" -cp "$JAVA_CP" dev.oreslang.launcher.OresMain --index-facts-v1 "$f" "src/$f" > "$b.java.jsonl"
done
