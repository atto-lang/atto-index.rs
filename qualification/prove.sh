set -euo pipefail
actual=$(z3 -T:15 formal/query_publication.smt2)
printf '%s\n' "$actual"
diff -u <(printf '%s\n' unsat unsat unsat sat unsat unsat unsat sat unsat sat) <(printf '%s\n' "$actual")
