#!/bin/sh
set -eu

# Build the static site: compile the wasm package, then assemble the
# deployable site (landing page + playground) into an output directory,
# substituting {{VERSION}} from Cargo.toml.
# Usage: ./site/build.sh [output_dir]
#   output_dir defaults to site/dist
#
# Requires wasm-pack: https://rustwasm.github.io/wasm-pack/installer/

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' "$REPO_ROOT/Cargo.toml" | head -1)"
OUTPUT_DIR="${1:-$REPO_ROOT/site/dist}"

if ! command -v wasm-pack >/dev/null 2>&1; then
    echo "error: wasm-pack is not installed." >&2
    echo "  curl https://rustwasm.github.io/wasm-pack/installer/init.sh -sSf | sh" >&2
    exit 1
fi

wasm-pack build "$REPO_ROOT" --target web --out-dir site/pkg \
    --no-default-features --features wasm

rm -rf "$OUTPUT_DIR"
mkdir -p "$OUTPUT_DIR/pkg"
sed "s/{{VERSION}}/$VERSION/g" "$REPO_ROOT/site/index.html" > "$OUTPUT_DIR/index.html"
cp "$REPO_ROOT/site/playground.html" \
    "$REPO_ROOT/site/styles.css" \
    "$REPO_ROOT/site/main.js" \
    "$REPO_ROOT/site/demo.js" \
    "$REPO_ROOT/site/demo-warriors.js" \
    "$REPO_ROOT/site/warriors.js" \
    "$OUTPUT_DIR/"
cp "$REPO_ROOT/site/pkg/dmars.js" \
    "$REPO_ROOT/site/pkg/dmars_bg.wasm" \
    "$OUTPUT_DIR/pkg/"
cp -r "$REPO_ROOT/site/public/"* "$OUTPUT_DIR/"

# The playground offers the full hill corpus as per-editor presets:
# individual .red files fetched on demand, plus a generated name/author
# index. Node is a safe dependency — the deploy already runs wrangler.
mkdir -p "$OUTPUT_DIR/corpus"
cp "$REPO_ROOT/warriors/corpus/n1LS/"*.red "$OUTPUT_DIR/corpus/"
node "$REPO_ROOT/site/gen-corpus-index.mjs" \
    "$REPO_ROOT/warriors/corpus/n1LS" "$OUTPUT_DIR/corpus/index.json"

echo "Built site v$VERSION -> $OUTPUT_DIR"
