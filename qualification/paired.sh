set -euo pipefail
root=$PWD
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export ATTO_CASE_OUTPUT="$work/cases.json"
cargo test --locked --test qualification_cases -- --nocapture
cp qualification/paired.mjs "$work/"
cd "$work"
npm install --ignore-scripts --no-audit --no-fund @huggingface/transformers@3.7.3
node paired.mjs cases.json "$root/paired-results.json"
