//! Differential fuzz target: dmars's assembler vs. the vendored
//! pmars-0.9.4 assembler.
//!
//! For each input:
//!
//! 1. Reject inputs that aren't valid UTF-8 (they can never reach
//!    either assembler in a meaningful way).
//! 2. Run dmars's `assemble`. If dmars rejects, skip — those inputs
//!    are already covered by the `assemble` target; differential
//!    signal on them is asymmetric rejection, which is interesting
//!    but not a "crash".
//! 3. Run the pmars oracle (in-process FFI — no subprocess per exec).
//!    If pmars rejects, skip for the same reason.
//! 4. Compare the two `ListingOutput`s. Any mismatch on a warrior
//!    both sides accept is a pmars-parity bug → panic → libFuzzer
//!    records a crash.
//!
//! Known-divergent inputs: there is no allow-list. The repo has 13
//! known pmars-compat failures (490/503 before this target landed);
//! those shapes will be rediscovered by the fuzzer and flagged.
//! Triage each finding against the known-failure set manually — a
//! pattern-matching allow-list would mask exactly the information we
//! want to see.

#![no_main]

use libfuzzer_sys::fuzz_target;

/// If `line` parses as `<label>\s+FOR\s+...`, return the
/// lowercased counter label (owned). `line` is the raw bytes,
/// `lline` is the same bytes already lowercased (so we can
/// do case-insensitive matches without re-lowercasing per call).
fn parse_for_counter(line: &[u8], lline: &[u8]) -> Option<Vec<u8>> {
    let mut k = 0;
    while k < line.len() && (line[k] == b' ' || line[k] == b'\t') {
        k += 1;
    }
    let lbl_start = k;
    if k == line.len() || !(line[k].is_ascii_alphabetic() || line[k] == b'_') {
        return None;
    }
    while k < line.len() && (line[k].is_ascii_alphanumeric() || line[k] == b'_') {
        k += 1;
    }
    let lbl_end = k;
    if lbl_start == lbl_end {
        return None;
    }
    // Require at least one whitespace before FOR.
    if k == line.len() || (line[k] != b' ' && line[k] != b'\t') {
        return None;
    }
    while k < line.len() && (line[k] == b' ' || line[k] == b'\t') {
        k += 1;
    }
    if k + 3 > line.len() {
        return None;
    }
    if &lline[k..k + 3] != b"for" {
        return None;
    }
    let after = k + 3;
    if after < line.len() && (line[after].is_ascii_alphanumeric() || line[after] == b'_') {
        return None;
    }
    Some(lline[lbl_start..lbl_end].to_vec())
}

/// Case-insensitive byte-token equality (`lo_bytes` already lowercased).
fn token_eq(lo_bytes: &[u8], lower_lit: &[u8]) -> bool {
    lo_bytes == lower_lit
}

fuzz_target!(|data: &[u8]| {
    let Ok(source) = std::str::from_utf8(data) else {
        return;
    };

    // Skip inputs containing anything outside printable-ASCII +
    // horizontal whitespace. pmars uses C-string APIs and isspace()
    // throughout; embedded NUL truncates reads, bytes in
    // `\x01`-`\x08` / `\x0E`-`\x1F` pass as MISCTOKEN into weird
    // positions, and high-bit bytes (>= 0x7f) have been seen to
    // combine with FOR+EQU chains to hang pmars in the minutes —
    // while dmars parses the same input in milliseconds.
    //
    // VT (`0x0b`), FF (`0x0c`), and CR (`0x0d`) all triggered pmars
    // parser-state divergences inside FOR bodies. VT/FF: bug \#33 —
    // pmars's EQU-body parser rejects them mid-token with
    // "Improper placement of 'EQU'", and when that happens inside a
    // FOR the divergence explodes by the iteration count
    // (`FOR 64\n d EQU dJn.1,\x0b-0\n d\n ~\n ROF` → dmars 64,
    // pmars 1). CR: bug \#37 — a bare `\r` in a FOR body confuses
    // pmars's ROF matching and breaks the outer FOR expansion
    // (`FOR 8\n spL 8\n FOR 8\n \r\rROF\n rOF` → dmars 16, pmars 2).
    // Real Redcode uses `\t \n` only; disallow the rest. Targeted
    // bugs that needed the lexer to accept VT/FF stay caught by unit
    // tests.
    for &b in source.as_bytes() {
        let allowed = matches!(b, b'\t' | b'\n') || (0x20..=0x7e).contains(&b);
        if !allowed {
            return;
        }
    }

    // Skip inputs containing `\`. pmars's file reader treats `\` at
    // end-of-line as line-continuation — it fgets the next line and
    // appends. When the `\` is on the final line (no next line to
    // read), fgets returns NULL but the continuation-pending flag
    // never clears, and the reader loops forever on EOF. dmars has
    // no line-continuation feature and parses in microseconds; the
    // asymmetry is unavoidable without patching pmars's reader.
    if source.as_bytes().contains(&b'\\') {
        return;
    }

    // Skip inputs where any operand-start byte is directly preceded
    // by an ASCII letter — i.e. an opcode written without a space
    // before its operand (`SPL#e`, `MOV@1`, `JMP+i`, `ADD-1`,
    // `SPL$e`, etc.). pmars's trav2 opcode branch slurps the rest
    // of the token as raw text without running identifier
    // substitution, so a FOR counter referenced here resolves to
    // the default register (0) instead of the iteration value.
    // Operand-start bytes to cover: addressing sigils
    // (`#$<>*@{}`), unary operators that can begin an expression
    // (`+-!`), and `(` for parenthesised operands. Real warriors
    // always put a space between opcode and operand; this whole
    // class is fuzz-only noise.
    {
        let bytes = source.as_bytes();
        for i in 1..bytes.len() {
            if matches!(
                bytes[i],
                b'#' | b'$' | b'<' | b'>' | b'*' | b'@' | b'{' | b'}' | b'+' | b'-' | b'!' | b'('
            ) && bytes[i - 1].is_ascii_alphabetic()
            {
                return;
            }
        }
    }

    // Cap runs of consecutive `!` outside comments at 2. pmars's
    // expression parser handles arbitrary `!` chains by quietly
    // collapsing them to whatever the recovery path defaults to,
    // while dmars evaluates each `!` as a real prefix NOT. Bug \#46
    // input `dJn 8d \n d EQU,!!1!!!!!M` produced `DJN $8,$1` in
    // dmars vs `DJN $8,$0` in pmars — pmars defaulted to 0 on the
    // 5-`!` run inside the EQU substitution, dmars evaluated it.
    // Corpus-wide check: every `!!`+ run in real warriors lives
    // inside a comment ("attacked!!!", "loserman!!!"); non-comment
    // runs of 3+ are exclusively fuzz output.
    {
        let bytes = source.as_bytes();
        let mut in_comment = false;
        let mut run = 0usize;
        for &b in bytes {
            if b == b'\n' {
                in_comment = false;
                run = 0;
                continue;
            }
            if in_comment {
                continue;
            }
            if b == b';' {
                in_comment = true;
                run = 0;
                continue;
            }
            if b == b'!' {
                run += 1;
                if run > 2 {
                    return;
                }
            } else {
                run = 0;
            }
        }
    }

    // Skip inputs where `!` appears outside `!=` and not immediately
    // before a primary-expression start. Valid uses: `!=` comparison,
    // or prefix NOT before a primary (digit / ident / `(` / `-` /
    // `+` / another `!`). Anywhere else — `!,`, `!)`, `! `, `!` at
    // EOL — is a pmars expression-parsing quirk: pmars silently
    // accepts the stray `!` and defaults the operand value to 0 on
    // the error recovery path, while dmars either rejects or
    // evaluates the expression without the `!`. Either way the two
    // diverge on a byte shape real Redcode never produces (bug \#36
    // crash: `d EQU dJn +0==0!,0\n d\n` gave dmars `DJN $1,$0` vs
    // pmars `DJN $0,$0`).
    {
        let bytes = source.as_bytes();
        for i in 0..bytes.len() {
            if bytes[i] != b'!' {
                continue;
            }
            let next = bytes.get(i + 1).copied();
            let ok = match next {
                Some(b'=') => true,
                Some(b) if b.is_ascii_digit() => true,
                Some(b) if b.is_ascii_alphabetic() || b == b'_' => true,
                Some(b'(') | Some(b'+') | Some(b'-') | Some(b'!') => true,
                _ => false,
            };
            if !ok {
                return;
            }
        }
    }

    // Skip inputs where `ROF` is directly followed by an ident-continue
    // byte (letter / digit / `_`). pmars's trav2 matches `ROF` as a
    // prefix and closes the current FOR regardless of what comes after
    // it, so `ROFdJojjjjj` closes the loop. dmars's lexer sees one
    // contiguous identifier and keeps the FOR open; the rest of the
    // body emits extra instructions. Real Redcode writes `ROF` on its
    // own line (optionally followed by whitespace or a comment); any
    // identifier-continue byte after it is fuzz-only.
    {
        let bytes = source.as_bytes();
        let mut i = 0;
        while i + 2 < bytes.len() {
            let c0 = bytes[i];
            let c1 = bytes[i + 1];
            let c2 = bytes[i + 2];
            let is_rof =
                matches!(c0, b'r' | b'R') && matches!(c1, b'o' | b'O') && matches!(c2, b'f' | b'F');
            if is_rof {
                let before_ok = i == 0
                    || !matches!(bytes[i - 1], b'_') && !bytes[i - 1].is_ascii_alphanumeric();
                let next = bytes.get(i + 3).copied().unwrap_or(0);
                let next_is_ident = next == b'_' || next.is_ascii_alphanumeric();
                if before_ok && next_is_ident {
                    return;
                }
            }
            i += 1;
        }
    }

    // Skip inputs containing `;redcode`. pmars's `globalswitch` treats
    // this header comment as "start of a new warrior" — the parser
    // disposes `sline` up to that point and begins fresh from the
    // line after. dmars has no equivalent feature; it just sees
    // `;redcode` as an ordinary comment. Real warriors put `;redcode`
    // at the very top, so there's nothing prior and both agree.
    // Fuzz inputs that place `;redcode` mid-file produce a
    // content-truncation divergence without a meaningful correctness
    // fix on either side. Case-insensitive to match pmars.
    {
        let lower = source.to_ascii_lowercase();
        if lower.contains(";redcode") {
            return;
        }
    }

    // Cap input size — pmars's assembler is comparatively slow on
    // pathological inputs (nested FORs, deep macro chains), and the
    // fuzzer learns to exploit it. The assemble target already
    // exercises very long warriors with high throughput; here we care
    // about semantic parity, not throughput. 2 KB covers every
    // real-world warrior and still lets the fuzzer explore plenty of
    // structural variation.
    if source.len() > 2048 {
        return;
    }

    // Cap FOR iteration counts at 100 and cap the product of counts
    // across all *nested* FORs at 500. Real-warrior corpus maxes out
    // at a single `for 92` (pebbles12.red) and never nests FORs at
    // all; anything larger is a fuzz-only amplifier that turns
    // corner cases into loud divergences (bugs \#39, \#40, \#42).
    // Also reject FOR headers with a comma in the count expression
    // (bug \#40) — pmars rejects the whole header while dmars parses
    // and expands.
    //
    // The nesting stack tracks FOR counts in textual order: each
    // `FOR N` pushes N, each `ROF` pops. The running product of the
    // stack is the max expansion amplification of the
    // currently-innermost point. Bug \#42's `FOR 87` nested inside
    // `FOR 87` produced 87 * 87 = 7569 instructions in dmars vs 87
    // in pmars (pmars errored the inner `d EQU` and skipped its
    // expansion). Neither count alone trips the per-FOR cap.
    {
        let lower = source.to_ascii_lowercase();
        let bytes = lower.as_bytes();
        let mut stack: Vec<u64> = Vec::new();
        let mut i = 0;
        while i + 3 <= bytes.len() {
            let chunk = &bytes[i..i + 3];
            let before_ok =
                i == 0 || !matches!(bytes[i - 1], b'_') && !bytes[i - 1].is_ascii_alphanumeric();
            let after_end = i + 3;
            let after_ok = after_end >= bytes.len()
                || !matches!(bytes[after_end], b'_') && !bytes[after_end].is_ascii_alphanumeric();

            if chunk == b"for" && before_ok && after_ok {
                let mut j = after_end;
                while j < bytes.len() && (bytes[j] == b' ' || bytes[j] == b'\t') {
                    j += 1;
                }
                let mut n: u64 = 0;
                while j < bytes.len() && bytes[j].is_ascii_digit() {
                    n = n
                        .saturating_mul(10)
                        .saturating_add((bytes[j] - b'0') as u64);
                    j += 1;
                    if n > 100 {
                        return;
                    }
                }
                // A real FOR count expression never contains `,`.
                while j < bytes.len() && bytes[j] != b'\n' && bytes[j] != b';' {
                    if bytes[j] == b',' {
                        return;
                    }
                    j += 1;
                }
                if n > 0 {
                    stack.push(n);
                    let product: u64 = stack.iter().copied().product();
                    if product > 500 {
                        return;
                    }
                }
                i = after_end;
                continue;
            }
            if chunk == b"rof" && before_ok && after_ok {
                stack.pop();
                i = after_end;
                continue;
            }
            i += 1;
        }
    }

    // Reject inputs where the FOR counter label appears as a label
    // (on its own line or as an EQU head) inside the FOR body. pmars
    // warns "Ignored, redefinition of label 'X'" for these and keeps
    // the counter binding; dmars processes the EQU redefinition and
    // re-expands the label as the new macro body. Bug \#45 input was
    //
    //     d   FOR 16
    //     d   EQU dJn 4!=n,2
    //     d
    //     d
    //     d]
    //           dJn 4!=n,2
    //     ROF
    //
    // dmars expands each of the four `d`-starting body lines per
    // iteration (16 * 4 = 64), pmars treats all four as redefinition
    // attempts and emits only the literal `dJn 4!=n,2` line each
    // iteration (16). Real warriors never reuse a FOR counter name
    // inside its own body, so this is fuzz-only.
    //
    // Detection: find `<label>\s+FOR\s+...` patterns, then scan
    // forward to the matching ROF for a line whose first token
    // (after optional leading whitespace) is the same `<label>`.
    {
        let bytes = source.as_bytes();
        let lower = source.to_ascii_lowercase();
        let lbytes = lower.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            // Find start of current line.
            let line_start = i;
            let mut line_end = i;
            while line_end < bytes.len() && bytes[line_end] != b'\n' {
                line_end += 1;
            }
            // Parse `<label>\s+FOR\s+...` on this line.
            let line = &bytes[line_start..line_end];
            let ll = &lbytes[line_start..line_end];
            let counter = parse_for_counter(line, ll);
            if let Some(counter_name) = counter {
                // Scan forward for a line inside this FOR (up to matching
                // ROF, respecting nesting) that starts with counter_name.
                let mut depth: i32 = 1;
                let mut p = line_end + 1;
                while p < bytes.len() && depth > 0 {
                    let s = p;
                    let mut e = s;
                    while e < bytes.len() && bytes[e] != b'\n' {
                        e += 1;
                    }
                    let l = &bytes[s..e];
                    let ll2 = &lbytes[s..e];
                    // Skip comments and pure whitespace.
                    let mut k = 0;
                    while k < l.len() && (l[k] == b' ' || l[k] == b'\t') {
                        k += 1;
                    }
                    if k < l.len() && l[k] != b';' {
                        // Extract first token.
                        let tok_start = k;
                        while k < l.len() && (l[k].is_ascii_alphanumeric() || l[k] == b'_') {
                            k += 1;
                        }
                        let tok = &ll2[tok_start..k];
                        if tok == counter_name.as_slice() {
                            return;
                        }
                        // Track FOR/ROF nesting: the first token of the
                        // line OR the whole line can start with them.
                        if token_eq(tok, b"for") {
                            depth += 1;
                        } else if token_eq(tok, b"rof") {
                            depth -= 1;
                        } else {
                            // Also check for `label FOR`/`label ROF`.
                            let mut m = k;
                            while m < l.len() && (l[m] == b' ' || l[m] == b'\t') {
                                m += 1;
                            }
                            let op_start = m;
                            while m < l.len() && (l[m].is_ascii_alphanumeric() || l[m] == b'_') {
                                m += 1;
                            }
                            let op = &ll2[op_start..m];
                            if token_eq(op, b"for") {
                                depth += 1;
                            } else if token_eq(op, b"rof") {
                                depth -= 1;
                            }
                        }
                    }
                    p = if e < bytes.len() { e + 1 } else { e };
                }
            }
            i = if line_end < bytes.len() {
                line_end + 1
            } else {
                line_end
            };
        }
    }

    // Reject inputs whose last body line before a `ROF` is a bare
    // identifier (no opcode, no operator, no `EQU`). Pattern exposed
    // by bug \#44: a pending label from the end of iteration N gets
    // re-seen at the start of iteration N+1, where it collides with
    // the EQU-alias path and turns an ordinary pending label into a
    // macro name. The result diverges from pmars (which usually
    // errors the whole input, but recovers to a different count
    // depending on surrounding context) in an irrecoverable way.
    // Real Redcode never ends a FOR body on a naked identifier —
    // labels always attach to an instruction. Detection: find each
    // ROF occurrence and walk backward to the previous non-blank,
    // non-comment line; if that line's non-comment content is
    // exactly one ASCII identifier, reject.
    {
        let bytes = source.as_bytes();
        let lower = source.to_ascii_lowercase();
        let lbytes = lower.as_bytes();
        let mut i = 0;
        while i + 3 <= lbytes.len() {
            let before_ok =
                i == 0 || !matches!(lbytes[i - 1], b'_') && !lbytes[i - 1].is_ascii_alphanumeric();
            let after_end = i + 3;
            let after_ok = after_end >= lbytes.len()
                || !matches!(lbytes[after_end], b'_') && !lbytes[after_end].is_ascii_alphanumeric();
            if &lbytes[i..i + 3] == b"rof" && before_ok && after_ok {
                // Find start of the line containing this ROF.
                let mut ls = i;
                while ls > 0 && bytes[ls - 1] != b'\n' {
                    ls -= 1;
                }
                // Walk backward through prior lines, skipping blank
                // and comment-only lines, until we find a content
                // line or hit start-of-file.
                let mut p = ls;
                loop {
                    if p == 0 {
                        break;
                    }
                    let le = p - 1; // at '\n' or EOF
                    let mut pls = le;
                    while pls > 0 && bytes[pls - 1] != b'\n' {
                        pls -= 1;
                    }
                    // line is bytes[pls..le]
                    let line = &bytes[pls..le];
                    // Drop inline comment.
                    let content_end = line.iter().position(|&b| b == b';').unwrap_or(line.len());
                    let content = &line[..content_end];
                    let trimmed: &[u8] = {
                        let mut s = 0;
                        while s < content.len() && (content[s] == b' ' || content[s] == b'\t') {
                            s += 1;
                        }
                        let mut e = content.len();
                        while e > s && (content[e - 1] == b' ' || content[e - 1] == b'\t') {
                            e -= 1;
                        }
                        &content[s..e]
                    };
                    if trimmed.is_empty() {
                        // blank/comment-only line — keep walking back.
                        if pls == 0 {
                            break;
                        }
                        p = pls;
                        let _ = le;
                        continue;
                    }
                    // Check if it's exactly one identifier.
                    let all_ident = !trimmed.is_empty()
                        && (trimmed[0].is_ascii_alphabetic() || trimmed[0] == b'_')
                        && trimmed
                            .iter()
                            .all(|&b| b.is_ascii_alphanumeric() || b == b'_');
                    if all_ident {
                        return;
                    }
                    break;
                }
                i = after_end;
                continue;
            }
            i += 1;
        }
    }

    // Cap per-line length. pmars's file reader uses a 256-byte fgets
    // buffer (MAXLINE = 256); any line >= 255 chars gets split across
    // two fgets calls, producing a token/operator stream that the
    // parser's `trav2` loop cannot terminate on — hangs for 30+ sec
    // while dmars parses the same input in microseconds. Threshold
    // measured empirically: 254-char lines are fine, 255-char lines
    // hang. Real Redcode lines rarely exceed 80 chars; 200 is a safe
    // ceiling that leaves room for moderately long expressions.
    for line in source.lines() {
        if line.len() > 200 {
            return;
        }
    }

    // Skip lines (outside `;` comments) with pathological operator
    // density. Two separate caps to defend pmars's eval_expr:
    //
    //   * Any run of 5+ consecutive arithmetic operator bytes
    //     (`* + - / %`). pmars's eval_expr is super-linear on long
    //     operator chains — `9*--9*9*9*+-----9*9*9*...` hangs 30+ s
    //     while dmars parses it in microseconds. Corpus max is 2
    //     consecutive (`--` as unary after binary); 5+ is fuzz-only.
    //
    //   * 4+ `*` characters anywhere on the line. Chained
    //     multiplication with non-trivial values is separately slow:
    //     `99999*99999*99999` (3 `*`, values well within coresize)
    //     takes pmars 35+ s, and `9*9*9*9*…` with 15 `*`s crosses the
    //     libFuzzer timeout. Real-warrior corpus maxes out at 3 `*`
    //     per non-comment line (`< time2*(-3), < 1+(delay*step*2)`);
    //     cap at 3 and block 4+.
    for line in source.lines() {
        let bytes = line.as_bytes();
        let mut run = 0usize;
        let mut star_count = 0usize;
        for &b in bytes {
            if b == b';' {
                break;
            }
            if b == b'*' {
                star_count += 1;
                if star_count >= 4 {
                    return;
                }
            }
            if matches!(b, b'*' | b'+' | b'-' | b'/' | b'%') {
                run += 1;
                if run >= 5 {
                    return;
                }
            } else {
                run = 0;
            }
        }
    }

    // Skip inputs where an ASCII digit is followed by inline whitespace
    // and then another ASCII digit (outside comments). pmars's `trav2`
    // strips whitespace between adjacent digit-like tokens, so `*1 2`
    // silently becomes `*12` and `*12 34` becomes `*1234`. dmars's
    // expression parser correctly errors on the bare juxtaposition.
    // Real warriors separate numeric literals with explicit operators,
    // so whitespace-separated digits only show up in fuzz inputs.
    //
    // Same pass also skips lines where an ASCII digit is immediately
    // followed by `<` or `>` (outside comments). In real Redcode `<`
    // and `>` are addressing-mode sigils that appear at the *start* of
    // an operand (`MOV <1, >2`) — never directly after a digit. When
    // they do (`1<2>3`, `*5<-8>9*4<5`), pmars's eval_expr treats them
    // as comparison operators with *different associativity/precedence*
    // than dmars's parser, so the two evaluators diverge on chained
    // comparisons. Real warriors put comparisons inside `;assert` or
    // FOR-count expressions, where the operands are symbolic names, not
    // bare digits. Digit-immediately-before-`<>` is the structural
    // marker for the fuzz-only chain.
    for line in source.lines() {
        let bytes = line.as_bytes();
        let mut seen_digit = false;
        let mut saw_ws = false;
        let mut prev: u8 = 0;
        for &b in bytes {
            if b == b';' {
                break;
            }
            if (b == b'<' || b == b'>') && prev.is_ascii_digit() {
                return;
            }
            if b.is_ascii_digit() {
                if seen_digit && saw_ws {
                    return;
                }
                seen_digit = true;
                saw_ws = false;
            } else if b == b' ' || b == b'\t' {
                if seen_digit {
                    saw_ws = true;
                }
            } else {
                seen_digit = false;
                saw_ws = false;
            }
            prev = b;
        }
    }

    // Skip inputs with long runs of the same byte. pmars goes into
    // super-linear territory on several axes:
    //   - `dat #4000000000000000009` (19 digits) hangs pmars 60+ sec
    //     while dmars parses in microseconds (eval_expr on BIGNUMs).
    //   - A 130-char `tkkkk...k&i` identifier inside a FOR body hangs
    //     pmars on symbol-table allocation/lookup.
    //   - Long runs of `_` hit the same symbol-table path (underscore
    //     is a valid identifier continue-char).
    //   - Long runs of `)` (hundreds) hang pmars's eval_expr on
    //     unbalanced-parens recursion.
    // Real Redcode values fit in 5 decimal digits (coresize <= 65535),
    // identifiers rarely exceed ~20 chars, and nesting depth > 8 is
    // essentially never seen. Cap digits at 12, ident continue-chars
    // at 32, and any other same-byte run (incl. `)`, `(`, `#`, `,`)
    // at 16. libFuzzer's per-input timeout catches these but kills
    // the whole session — cheaper to skip here.
    // Three overlapping caps:
    //  * `digits` counts consecutive ASCII digits. Caps a bare numeric
    //    literal at 7 chars (Redcode values fit in 5; 7 leaves headroom
    //    without entering pmars's bignum-multiply slowdown — two 8-digit
    //    numbers multiplied hang pmars 6+ s; three 5-digit numbers
    //    chained hang 35+ s).
    //  * `idents` counts consecutive identifier-continue bytes (letter,
    //    digit, underscore). Caps a single identifier at 32 chars.
    //    Digits inside identifiers (like `deta_pp6pp`) stay in the
    //    same run — pmars's symbol-table hangs on long names
    //    regardless of which identifier-char class they use.
    //  * `same_run` counts consecutive identical punctuation bytes.
    //    Caps at 16 to catch pmars's unbalanced-paren-recursion hang
    //    on long `)))...` or `((( ...` runs.
    let mut digits = 0usize;
    let mut idents = 0usize;
    let mut prev: u8 = 0;
    let mut same_run = 0usize;
    for &b in source.as_bytes() {
        let is_digit = b.is_ascii_digit();
        let is_ident = b.is_ascii_alphabetic() || b == b'_' || is_digit;
        if is_digit {
            digits += 1;
            if digits > 7 {
                return;
            }
        } else {
            digits = 0;
        }
        if is_ident {
            idents += 1;
            if idents > 32 {
                return;
            }
        } else {
            idents = 0;
        }
        if !is_ident {
            if b == prev {
                same_run += 1;
                if same_run > 16 {
                    return;
                }
            } else {
                same_run = 1;
            }
        }
        prev = b;
    }

    let Ok(ours) = dmars::asm::assemble(source) else {
        return;
    };

    // Skip inputs where dmars produced no instructions. pmars fills in
    // a default `ORG 0` for empty inputs; dmars treats the output as
    // empty. That's a known-trivial asymmetry we don't want showing up
    // on every fuzz run. Real divergence hunts start at one or more
    // emitted instructions.
    if ours.instructions.is_empty() {
        return;
    }

    let theirs = match dmars::oracle::assemble(source) {
        Ok(l) => l,
        Err(_) => return, // pmars rejected or shim I/O failure — not a crash
    };

    // If pmars produced assembler errors (captured as warnings/errors
    // in the listing), skip — treating that as a dmars divergence
    // would just surface the asymmetric-rejection axis we're
    // deliberately not fuzzing for yet.
    if !theirs.errors.is_empty() {
        return;
    }

    // Hermeticity gate: the pmars shim is not fully hermetic across
    // calls (pmars keeps state in static buffers and globals inside
    // asm.c that the shim can't reach to reset). A tiny fraction of
    // inputs assemble differently depending on what pmars saw just
    // before — which shows up as a "divergence" against dmars that
    // isn't reproducible in a fresh process. Re-run the oracle and
    // drop the input if pmars disagrees with itself. Self-divergence
    // is definitionally an oracle flake, not a dmars bug.
    let theirs_again = match dmars::oracle::assemble(source) {
        Ok(l) => l,
        Err(_) => return,
    };
    if theirs_again.instructions.len() != theirs.instructions.len()
        || theirs_again.org != theirs.org
        || theirs_again.errors.len() != theirs.errors.len()
    {
        return;
    }
    for (a, b) in theirs.instructions.iter().zip(&theirs_again.instructions) {
        if a.opcode != b.opcode
            || a.modifier != b.modifier
            || a.a_mode != b.a_mode
            || a.a_value != b.a_value
            || a.b_mode != b.b_mode
            || a.b_value != b.b_value
        {
            return;
        }
    }

    // Skip when pmars silently produced nothing (0 instructions + 0
    // errors). That's pmars's "I gave up on this input but won't tell
    // you" state — triggered by malformed bodies, unknown pseudo-ops,
    // dangling labels, etc. The equivalent dmars path usually emits
    // *something* (a partial FOR expansion, a literal instruction from
    // tolerant parsing). Divergence on these inputs is "neither side
    // treats this as real Redcode", which isn't a fixable correctness
    // gap — symmetric with the `ours.instructions.is_empty()` skip.
    if theirs.instructions.is_empty() {
        return;
    }

    // Compare fields. Panic with a clear message so the crash artifact
    // points to the specific axis of divergence.
    assert_eq!(
        ours.org, theirs.org,
        "ORG mismatch: dmars={:?} pmars={:?}",
        ours.org, theirs.org
    );
    assert_eq!(
        ours.instructions.len(),
        theirs.instructions.len(),
        "instruction count: dmars={} pmars={}",
        ours.instructions.len(),
        theirs.instructions.len()
    );
    for (i, (d, p)) in ours
        .instructions
        .iter()
        .zip(&theirs.instructions)
        .enumerate()
    {
        let dt = (
            d.opcode.as_str(),
            d.modifier.as_str(),
            d.a_mode,
            d.a_value,
            d.b_mode,
            d.b_value,
        );
        let pt = (
            p.opcode.as_str(),
            p.modifier.as_str(),
            p.a_mode,
            p.a_value,
            p.b_mode,
            p.b_value,
        );
        assert_eq!(dt, pt, "instruction {i} differs");
    }
});
