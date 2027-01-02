# Invoke with bash. All tests and servers run on this runner.
set -euo pipefail
export ATTO_SCALE=${ATTO_SCALE:-smoke} ATTO_SEED=${ATTO_SEED:-20270102}
[[ "$ATTO_SCALE" == smoke || "$ATTO_SCALE" == large ]]
[[ "$ATTO_SEED" =~ ^[0-9]{1,20}$ ]]
case "$1" in
  model)
    if ! command -v z3 >/dev/null; then sudo apt-get update -qq && sudo apt-get install -y z3; fi
    z3 --version
    bash qualification/check.sh models
    bash qualification/check.sh loom
    ;;
  kani)
    cargo install --locked kani-verifier --version 0.69.0
    cargo kani setup
    bash qualification/check.sh kani
    ;;
  protocols)
    bash qualification/companions.sh
    ;;
  edits)
    node --test qualification/receipt.test.mjs
    cargo test --locked --test console
    cargo test --locked --test qualification_cases --test qualification_churn \
      --test qualification_snapshot -- --include-ignored --nocapture
    ;;
  sqlite)
    options=()
    if [[ "$ATTO_SCALE" == large ]]; then options+=(--release); fi
    cargo test "${options[@]}" --locked --test qualification_load -- --ignored --nocapture
    size=100
    if [[ "$ATTO_SCALE" == large ]]; then size=10000; fi
    export ATTO_FAST_SNAPSHOT=1
    ATTO_FILES=$size cargo test "${options[@]}" --locked --test qualification_sweep -- --ignored --nocapture
    if [[ "${ATTO_FULL:-false}" == true ]]; then
      ATTO_FILES=100000 ATTO_COMPARE=1 cargo test --release --locked --test qualification_sweep -- --ignored --nocapture
    fi
    ;;
  pilot)
    bash qualification/paired.sh
    ;;
  *) exit 2 ;;
esac
