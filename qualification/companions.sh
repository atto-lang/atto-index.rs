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
git -C r2 fetch --depth=10 https://github.com/atto-lang/atto-debugger.rs.git 85efa16d94cfaafe348953013fc8763bf28ccccd
git -C r2 checkout -q --detach 85efa16d94cfaafe348953013fc8763bf28ccccd
git init -q r3
git -C r3 fetch --depth=10 https://github.com/atto-studio/atto-studio-mcp.rs.git 99df44ef85cd9836f68288d4e0fa2c74e2a028b2
git -C r3 checkout -q --detach 99df44ef85cd9836f68288d4e0fa2c74e2a028b2
export CARGO_TARGET_DIR="$work/target" CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0
cargo build --locked --manifest-path r1/Cargo.toml
cargo build --manifest-path r2/cli/Cargo.toml --bin atto-debug
mkdir -p r3/tests
cp "$root/qualification/studio_frames.rs" r3/tests/qualification.rs
cargo test --locked --manifest-path r3/Cargo.toml --test qualification
export ATTO_PROXY="$work/target/debug/atto-tooling-mcp" ATTO_DEBUG_BIN="$work/target/debug/atto-debug"
cd "$root"
cargo test --locked --test qualification_publication -- --ignored --nocapture
timeout 600 cargo test --locked --test qualification_sessions -- --ignored --nocapture
