set -euo pipefail
export ATTO_SEED="${ATTO_SEED:-20270101}"
echo "ATTO_SEED=$ATTO_SEED"
root="$PWD"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
git init -q r1
git -C r1 fetch --depth=10 https://github.com/atto-lang/atto-tooling-mcp.rs.git 69772d2dc7230853326af843f4fecac0cbd2ebe3
git -C r1 checkout -q --detach 69772d2dc7230853326af843f4fecac0cbd2ebe3
git init -q r2
git -C r2 fetch --depth=10 https://github.com/atto-lang/atto-debugger.rs.git 222b0998a3c415c0f73cb074d9c93f291c314878
git -C r2 checkout -q --detach 222b0998a3c415c0f73cb074d9c93f291c314878
git init -q r3
git -C r3 fetch --depth=10 https://github.com/atto-studio/atto-studio-mcp.rs.git affaebf7350986b9beac801541e5b4574ca339d9
git -C r3 checkout -q --detach affaebf7350986b9beac801541e5b4574ca339d9
export CARGO_TARGET_DIR="$work/target" CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0
cargo build --locked --manifest-path r1/Cargo.toml
cargo build --manifest-path r2/cli/Cargo.toml --bin atto-debug
cargo build --manifest-path r2/Cargo.toml --bin atto-debugger
export ATTO_OFFLINE="$work/target/debug/atto-debugger"
mkdir -p r3/tests
cp "$root/qualification/studio_frames.rs" r3/tests/qualification.rs
cargo test --locked --manifest-path r3/Cargo.toml --doc
cargo test --locked --manifest-path r3/Cargo.toml --test qualification -- --nocapture
export ATTO_PROXY="$work/target/debug/atto-tooling-mcp" ATTO_DEBUG_BIN="$work/target/debug/atto-debug"
cd "$root"
cargo test --locked --test qualification_publication -- --ignored --nocapture
timeout 600 cargo test --locked --test qualification_sessions -- --ignored --nocapture

cargo test --locked --test qualification_trace -- --ignored --nocapture
timeout 600 cargo test --locked --test qualification_clients -- --ignored --nocapture
