set -euo pipefail
cd "$(dirname "$0")/.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
case "${1:-models}" in
  models)
    bash qualification/prove.sh
    answer=$(z3 -T:30 formal/diagnostic_equivalence.smt2)
    diff -u <(printf '%s\n' unsat unsat unsat sat) <(printf '%s\n' "$answer")
    echo "ATTO_EQUIVALENCE 3 obligations and 1 control"
    curl -fsSL --retry 3 https://github.com/tlaplus/tlaplus/releases/download/v1.7.4/tla2tools.jar -o "$work/tla.jar"
    echo "936a262061c914694dfd669a543be24573c45d5aa0ff20a8b96b23d01e050e88  $work/tla.jar" | sha256sum -c -
    cp formal/IndexPublication.{tla,cfg} "$work"
    cd "$work"
    java -Xmx2g -cp tla.jar tlc2.TLC -workers 2 -cleanup IndexPublication
    ;;
  loom)
    mkdir -p "$work/src"
    printf '%s\n' '[package]' 'name = "index-loom"' 'version = "0.0.0"' 'edition = "2021"' '[dev-dependencies]' 'loom = "=0.7.2"' > "$work/Cargo.toml"
    sed -n '/^#\[derive(Clone, Debug)\]/,/^impl QueryControl {/p; /^impl QueryControl {/,/^}/ { /^impl QueryControl {/!p; }' src/query_budget.rs > "$work/src/control.rs"
    grep -q 'fn stopped' "$work/src/control.rs"
    sed 's@include!.*@include!("control.rs");@' qualification/loom.rs > "$work/src/lib.rs"
    sed -i '1i#![cfg(test)]' "$work/src/lib.rs"
    cargo test --manifest-path "$work/Cargo.toml" --lib
    ;;
  kani)
    cp qualification/kani.rs "$work/checks.rs"
    sed -n '/^fn charge(/,/^}/p' src/query.rs >> "$work/checks.rs"
    sed -n '/^fn successor(/,/^}/p' src/ingest.rs >> "$work/checks.rs"
    printf '%s\n' '#[derive(Clone, Copy, Debug, PartialEq, Eq)]' >> "$work/checks.rs"
    sed -n '/^enum Session {/,/^impl Session {/p; /^impl Session {/,/^}/ { /^impl Session {/!p; }' src/mcp.rs >> "$work/checks.rs"
    kani "$work/checks.rs"
    ;;
  *) exit 2 ;;
esac
