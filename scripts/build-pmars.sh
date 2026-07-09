#!/bin/bash
# Build the vendored pMARS as a SERVER-mode (no curses, no debugger) binary
# and place it at target/oracle/pmars. Idempotent: re-uses existing binary if
# the source tree is untouched.
#
# Usage: scripts/build-pmars.sh
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
SRC_DIR="$REPO_ROOT/doc/pmars-0.9.4/src"
OUT_DIR="$REPO_ROOT/target/oracle"
OUT_BIN="$OUT_DIR/pmars"
STAMP="$OUT_DIR/pmars.stamp"

# Stamp captures the inputs that would invalidate a previous build: the
# contents of every .c/.h file, the Makefile, and this script itself. If
# they all match, skip rebuild. Content hashes rather than mtimes: they
# behave under fresh git checkouts (where every mtime is new), and they
# avoid BSD/GNU `ls` flag differences.
compute_stamp() {
    shasum -a 256 "$SRC_DIR"/*.c "$SRC_DIR"/*.h "$SRC_DIR/Makefile" "$0" \
        | shasum -a 256 | awk '{print $1}'
}

mkdir -p "$OUT_DIR"

NEW_STAMP="$(compute_stamp)"
if [[ -x "$OUT_BIN" && -f "$STAMP" && "$(cat "$STAMP")" == "$NEW_STAMP" ]]; then
    exit 0
fi

# Build in a scratch copy so we don't touch the vendored source tree.
BUILD_DIR="$(mktemp -d)"
trap 'rm -rf "$BUILD_DIR"' EXIT
cp -R "$SRC_DIR"/. "$BUILD_DIR/"

# Compile flags:
#   -std=gnu89           K&R-era code is not valid C23 (implicit int etc.),
#                        and the gnu flavour (not plain c89) because the
#                        source has `//` comments — a tolerated extension
#                        under clang -std=c89 but a hard error under gcc
#   -Dround=pm_round     <math.h> round() collides with pmars's `extern int round`
#   -DEXT94              ICWS'94 + SEQ,SNE,NOP,*,{,} (the standard pmars config)
#   -DPERMUTATE -DRWLIMIT   matches upstream Makefile's default CFLAGS
#   -DSERVER             disable cdb/curses so we don't need -lcurses
#   -w                   silence warnings from pre-standard C style
CFLAGS="-O -std=gnu89 -w -Dround=pm_round -DEXT94 -DPERMUTATE -DRWLIMIT -DSERVER"

make -C "$BUILD_DIR" -s -j pmars CC=cc CFLAGS="$CFLAGS" LIB="" >/dev/null

# Install via atomic rename. Concurrent invocations are the norm, not
# the exception: nextest runs every oracle test in its own process, and
# on a cold target/ they all race to build. Each builds in its own
# scratch dir and renames into place — last writer wins, and a rename
# never trips over a binary another process is mid-copy or executing
# (unlike `cp`, which failed with EEXIST/ETXTBSY under exactly that
# race in CI). Stamp is written last so a crash mid-install just means
# a rebuild next time.
cp "$BUILD_DIR/pmars" "$OUT_DIR/.pmars.tmp.$$"
mv -f "$OUT_DIR/.pmars.tmp.$$" "$OUT_BIN"
echo "$NEW_STAMP" > "$OUT_DIR/.stamp.tmp.$$"
mv -f "$OUT_DIR/.stamp.tmp.$$" "$STAMP"
