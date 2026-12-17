# Run the assembler fuzzer indefinitely; seeds from corpus + regression + warriors.
fuzz:
    cargo +nightly fuzz run assemble fuzz/corpus/assemble fuzz/regression/assemble warriors -- -rss_limit_mb=4096

# Run the fuzzer for a bounded number of seconds, e.g. `just fuzz-for 60`.
fuzz-for secs:
    cargo +nightly fuzz run assemble fuzz/corpus/assemble fuzz/regression/assemble warriors -- -rss_limit_mb=4096 -max_total_time={{secs}}

# Replay committed regression seeds once without fuzzing; non-zero on failure (CI).
fuzz-regression:
    cargo +nightly fuzz run assemble fuzz/regression/assemble -- -runs=0

# Run the dmars-vs-pmars differential fuzzer; finds parity divergences.
fuzz-differential:
    cargo +nightly fuzz run assemble_differential fuzz/corpus/assemble fuzz/regression/assemble warriors -- -rss_limit_mb=4096

# Reproduce a crash artifact, e.g. `just fuzz-repro fuzz/artifacts/assemble/crash-...`.
fuzz-repro artifact:
    cargo +nightly fuzz run assemble {{artifact}}

# Run the test suite, optionally filtered: `just t arith_eval`.
t filter="":
    cargo nextest run {{filter}}

# Review pending insta snapshots.
snap:
    cargo insta review

# Run a benchmark by name, or all if omitted: `just bench ptoken_lexer`.
bench name="":
    cargo bench {{name}}

# Run an example binary in release mode: `just example corpus_survey`.
example name:
    cargo run --release --example {{name}}

# Build pMARS via the bundled script; any extra args pass through.
pmars *args:
    ./scripts/build-pmars.sh {{args}}

# Build the website (wasm-pack + static assets) into site/dist.
build-site:
    ./site/build.sh

# Serve the website locally.
serve-site: build-site
    npx serv site/dist
