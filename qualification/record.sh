set -euo pipefail
export ATTO_SCALE=${ATTO_SCALE:-smoke} ATTO_SEED=${ATTO_SEED:-20270102}
log=$(mktemp)
trap 'rm -f "$log"' EXIT
result=0
bash qualification/run.sh "$1" 2>&1 | tee "$log" || result=$?
node qualification/receipt.mjs "$1" "$log" "$result"
exit "$result"
