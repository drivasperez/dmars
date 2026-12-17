//! Build script. Currently only responsible for optionally compiling the
//! vendored pmars-0.9.4 C sources into a static library that the
//! `oracle-pmars` feature exposes from the Rust side.
//!
//! Everything here is gated on `CARGO_FEATURE_ORACLE_PMARS`; without the
//! feature the build script is a no-op and the C toolchain is never
//! invoked.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

fn main() {
    if env::var_os("CARGO_FEATURE_ORACLE_PMARS").is_none() {
        return;
    }

    let original_src: PathBuf = ["doc", "pmars-0.9.4", "src"].iter().collect();
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR set by cargo"));
    let src_dir = out_dir.join("pmars_src");
    fs::create_dir_all(&src_dir).expect("create pmars_src out dir");

    // Copy the assembler-relevant vendored pmars sources into OUT_DIR
    // so we can patch a known format-string vulnerability (two
    // `fprintf(stderr, str)` sites in asm.c's textout() where `str`
    // is user-controlled and may contain % specifiers) before
    // compiling. macOS's fortified libc aborts on mismatched
    // specifiers — ASan/UBSan-oblivious, process-level — so leaving
    // the bug in place makes pmars unusable as a fuzz oracle. The
    // patch is a minimal `str` → `"%s", str` substitution and
    // changes no other behaviour.
    patch_copy(&original_src, &src_dir);

    // Assembler-only subset of pmars. Everything here is needed by the
    // assembler entry points (parser, tokeniser, expression eval,
    // disassembly for listing output, global state). Deliberately
    // excluded:
    //   * pmars.c   — has main().
    //   * sim.c     — simulator; irrelevant for the assembler oracle
    //                 and pulls in a large amount of per-tick state.
    //   * cdb.c     — debugger; trivially disabled by -DSERVER anyway.
    //   * pos.c     — display / position tracking.
    //   * *disp*.c, xgraphio.c — display drivers (curses / X11 / ...).
    // If the linker complains about a missing symbol at step 2 when the
    // C shim is wired up, the fix is to add the relevant TU here, not
    // to stub the symbol.
    let sources = [
        "asm.c",
        "clparse.c",
        "disasm.c",
        "eval.c",
        "global.c",
        "str_eng.c",
        "token.c",
    ];

    let mut build = cc::Build::new();
    build
        // pmars is K&R-era C; modern compilers default to a newer standard
        // that rejects implicit-int declarations. Match scripts/build-pmars.sh.
        .flag_if_supported("-std=c89")
        // pmars uses `round` as an identifier; <math.h> has `round()` since C99
        // and libc on macOS defines it. Rename at preprocessor time.
        .define("round", Some("pm_round"))
        // Standard pmars config (matches scripts/build-pmars.sh).
        .define("EXT94", None)
        .define("PERMUTATE", None)
        .define("RWLIMIT", None)
        // SERVER disables curses/cdb so we don't need to link libcurses and
        // don't compile the interactive debugger.
        .define("SERVER", None)
        .include(&src_dir)
        // The pmars sources have too many K&R-style warnings to be useful
        // signal on our side. Silence.
        .warnings(false)
        .flag_if_supported("-w");

    for f in &sources {
        build.file(src_dir.join(f));
    }

    // In-process driver shim that wraps pmars's parse_param/assemble/
    // disasm in a library-shaped entry point. Lives under src/oracle/
    // so cargo rerun-if-changed picks up edits naturally.
    build.file("src/oracle/pmars_shim.c");

    build.compile("pmars_oracle");

    // Rerun the build script if any vendored pmars source changes, or if
    // this script itself changes. We don't watch every file globbed —
    // listing the known set is enough because we control the source tree.
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/oracle/pmars_shim.c");
    for f in sources
        .iter()
        .chain(["asm.h", "sim.h", "config.h", "global.h"].iter())
    {
        // Rerun when the *original* vendored source changes, not the
        // OUT_DIR copy (which we regenerate every run anyway).
        println!("cargo:rerun-if-changed={}", original_src.join(f).display());
    }
}

/// Copy every .c/.h from `src` into `dst`, patching the two
/// format-string vulnerabilities in asm.c on the way through.
fn patch_copy(src: &Path, dst: &Path) {
    for entry in fs::read_dir(src).expect("read pmars src") {
        let entry = entry.expect("read entry");
        let path = entry.path();
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if !(name_str.ends_with(".c") || name_str.ends_with(".h")) {
            continue;
        }
        let content = fs::read_to_string(&path).expect("read pmars source");
        let patched = if name_str == "asm.c" {
            patch_asm_c(&content)
        } else {
            content
        };
        fs::write(dst.join(&name), patched).expect("write patched pmars source");
    }
}

/// Patch the two `fprintf(stderr, str)` calls in `textout()` that pass
/// user-controlled data as a format string. `textout()` is the only
/// affected site — the rest of the file uses explicit format strings.
fn patch_asm_c(source: &str) -> String {
    // Both instances are inside textout() (line ~659 and ~685 in the
    // vendored tree). Replace both unambiguously — the exact substring
    // appears nowhere else in the file.
    let patched = source.replace("fprintf(stderr, str);", "fprintf(stderr, \"%s\", str);");
    assert!(
        patched != source,
        "build.rs: patch_asm_c() found no `fprintf(stderr, str);` sites \
         — vendored pmars may have been updated; recheck textout()"
    );
    // Patch a buffer-UB bug in `trav2()`'s opcode branch. The while
    // loop below copies non-whitespace chars from the source line into
    // `buf` (which was primed by strcpy to "<opcode>\0"):
    //
    //   while (buffer[idxp] && !isspace(buffer[idxp]))
    //     buf[j++] = buffer[idxp++];
    //   if (isspace(buffer[idxp])) {
    //     buf[j++] = ' ';
    //     buf[j] = '\0';
    //   }
    //
    // `buf` is a static 1600-byte array also used as the file-read
    // buffer, so positions past the freshly-written opcode retain stale
    // bytes from earlier input lines. When the line has no trailing
    // whitespace (e.g. `CMP+9,*2`) the while loop exits on `\0`, the
    // isspace branch is skipped, and `buf` is never re-null-terminated.
    // The subsequent `concat(dest, buf)` reads through the stale bytes
    // until the next null, producing phantom-char corruption like
    // `CMP+9,*2` → `CMP+9,*22`. Fix: unconditionally terminate.
    let patched = patched.replace(
        "        if (isspace(buffer[idxp])) {\n          buf[j++] = ' ';\n          buf[j] = '\\0';\n        }\n        if (!concat(dest, buf))",
        "        if (isspace(buffer[idxp])) {\n          buf[j++] = ' ';\n        }\n        buf[j] = '\\0'; /* dmars patch: always null-terminate */\n        if (!concat(dest, buf))",
    );
    assert!(
        patched.contains("dmars patch: always null-terminate"),
        "build.rs: patch_asm_c() failed to apply trav2 buffer-UB fix \
         — vendored pmars may have been updated; recheck trav2()"
    );
    patched
}
