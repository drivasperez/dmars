# LLM-authored bugs exposed by the test + fuzz harness

A running log of bugs in this codebase that were introduced by LLM-authored
code and later surfaced by tests or `cargo fuzz`. The point isn't to dunk on
the model — it's to keep a concrete record of the *kinds* of mistakes
automated code generation makes, so we can build defences (lint rules, review
habits, invariants, property tests) that catch them earlier next time.

## 1. Bare `\r` panics the lexer

**Where:** `src/asm/preprocessor/lexer.rs`, `Lexer::lex_newline`.

**What:** The lexer dispatched `\r` expecting it to be followed by `\n` (CRLF).
If the next byte was anything else, it executed
`panic!("Expected newline after carriage return")`.

**Exposed by:** `cargo fuzz run assemble`, minimised to a single-byte input
`\r`. The fuzz harness treats any panic as a crash, so this showed up after
minutes of fuzzing.

**Fix:** Return `PreprocessorError::UnexpectedChar('\r')`, matching how the
surrounding match arm handles other unexpected bytes.

**Category:** *"Shouldn't happen" assertion that does happen on adversarial
input.* The LLM reasoned about the happy path (CRLF line endings from Windows
files), asserted the invariant at the assumption site, and wrote code that
was correct under the assumption but panicked instead of erroring out when
the assumption failed. This is the single most common category of LLM bug in
parsers: `panic!`, `unreachable!`, and `.unwrap()` used as a way to record
"I thought about this case and decided it couldn't happen" rather than as
genuine bug-sniffers.

**Defence:** Parsers that consume untrusted input should have zero `panic!`,
`unreachable!`, or `.unwrap()` on data-driven paths. A clippy lint or a
grep-based CI check for these patterns in `src/asm/` would catch future
regressions cheaply.

## 2. Unbounded FOR expansion + O(n²) CURLINE scan

**Where:** `src/asm/preprocessor/expander.rs`, `Expander::process_blocks` and
`Expander::current_address`.

**What:** Two related issues in the preprocessor's expansion pass, both
triggered by the same adversarial input:

1. **Fan-out DoS.** Nested FOR loops multiply iteration counts. The expander
   had no budget on total expanded lines. A 4-level-deep FOR with each level
   iterating ~10 times balloons to 10 000 lines; larger counts reach millions.
   EQU circular-definition was already checked, but no overall work budget
   existed.

2. **O(n²) on every warrior.** CURLINE was computed by scanning `self.output`
   end-to-end and counting instructions, on every block. For a warrior that
   emitted *n* instructions in ~*n* blocks, this was n²/2 filter operations.
   Invisible on real inputs (~200 lines); catastrophic once the fan-out
   budget let adversarial inputs reach 100 000 lines (15 seconds just to
   count, before doing any actual work).

**Exposed by:** `cargo fuzz run assemble`, which ran into libFuzzer's default
25-second per-input timeout. The fuzzer saved two artifacts (a "slow-unit"
warning and a hard "timeout" that killed the run) with pathological
FOR-nesting patterns.

**Fix:**
- Added `ExpanderLimits` with env-tunable `DMARS_EXPANDER_MAX_LINES`
  (default 10 000) and `DMARS_EXPANDER_MAX_DEPTH` (default 64). Budget checked
  at the top of `process_blocks`; depth checked on entry to
  `expand_embedded_source`.
- Replaced the linear scan with an incrementally-maintained
  `instruction_count: i64` field bumped at the three `Instruction` push
  sites. A `debug_assert_eq!` against the old scan keeps the counter honest
  in tests.

**Category:** *"Counter by scan" inside a loop over the same collection.*
The LLM wrote the obvious/readable version (`output.iter().filter().count()`)
and missed that it was called in the outer loop over the very same
collection. The standalone scan looks fine; the quadratic only emerges from
the call pattern. Separately, the absence of a work budget reflects a common
blind spot: LLMs write for the happy path and rarely add defensive bounds
against input-driven blowup, because the training distribution skews toward
correctness-focused examples rather than DoS-hardening.

**Defence:**
- For parsers/preprocessors that consume untrusted input, *every* unbounded
  loop (recursion, expansion, iteration) needs a budget. Default-deny: add
  the budget when the loop is introduced, not after a fuzzer finds it.
- `.iter().filter().count()` on a `Vec` field, inside a method called from a
  loop over that same field, is a code-review smell. Prefer a maintained
  counter even when the scan is "obviously correct" — the readability win
  evaporates the moment the call pattern goes quadratic.

## 3. Single FOR with huge count + empty body bypasses the line budget

**Where:** `src/asm/preprocessor/expander.rs`, `Expander::process_for`.

**What:** The line budget from bug #2 checked `output.len()` at the top of
`process_blocks`, which only grew when the body *emitted* something. A FOR
with a large evaluated count (e.g. `for 44444444444` — 11 digits, ~44 billion)
and an empty/near-empty body would spin through `expand_embedded_source`
once per iteration — re-lexing, re-normalising, re-building blocks — without
ever pushing an expanded line. Line budget stayed at zero; the loop ran for
the full libFuzzer 20-minute timeout.

**Exposed by:** `cargo fuzz run assemble`, saved as `timeout-401d8583…`.
Stack trace showed the process wedged in `RawVecInner::shrink → realloc`
inside `NormalizedWarriorFile::from_tokens` — i.e. allocating through the
re-parse on every iteration.

**Fix:** In `process_for`, after `evaluate_count`, reject `count >
max_output_lines` with `ExpansionBudgetExceeded`. A single FOR whose count
already exceeds the total output budget can't produce a useful program —
either its body emits and we'd trip the line budget anyway, or it doesn't
and the iteration is pathological. Pathological artifact dropped from
1200s → 0ms (rejected before the first iteration).

**Category:** *Bound on output vs. bound on work.* The original budget was
a correct cap on *results* but not on *work*. If a loop can do expensive
per-iteration work without producing output, an output-shaped budget
doesn't see it.

**Defence:** When a loop has multiple failure axes (work per iter, iter
count, cumulative output), cap each axis independently. "This budget
dominates the others" is easy to assume and easy to be wrong about.

## 4. OOB panic in `lex_for_body` on bare CR at end of buffer

**Where:** `src/asm/preprocessor/lexer.rs`, `Lexer::lex_for_body`.

**What:** Scanning for the matching ROF, the lexer used `memchr` to find
the next `\n` or `\r`. When the byte was `\r`, it unconditionally advanced
`pos + 2` bytes (assuming CRLF), then took `&search[..pos+2]`. If `\r` was
the last byte in the buffer, `pos + 2 > search.len()` and the slice
panicked with `range end index 2 out of range for slice of length 1`.

**Exposed by:** `cargo fuzz run assemble`, minimised to the 5-byte input
`for\n\r`. The `\n` puts the scanner past the FOR header; the trailing `\r`
is the adversarial byte.

**Fix:** Peek at `search.get(pos + 1)`. If it's `Some(&b'\n')`, consume
CRLF (advance 2). Otherwise consume only the `\r` (advance 1). The main
`lex_newline` still rejects bare CR elsewhere in the grammar — this fix
just ensures we don't panic before that rejection runs.

**Category:** Same shape as bug #1: an LLM-internal assumption about input
format (`\r` means CRLF) encoded as an unchecked offset into the buffer,
with no bounds check because "that can't happen here". Fuzz found it 1:1
by picking the adversarial case the author didn't anticipate.

**Defence:** For any arithmetic on a slice position inside untrusted input,
the bounds check is not optional. `search.get(pos + k)` / `.split_at()` /
proper `if pos + k <= search.len()` gates should be the default pattern,
not the fallback.

## 5. Per-FOR count cap still misses cross-FOR fan-out

**Where:** `src/asm/preprocessor/expander.rs`, `Expander::process_for`.

**What:** After bug #3, every individual FOR's count was capped against
`max_output_lines` (default 10 000). But nested FORs distribute work
multiplicatively: an outer `for 52 / y for 8294 / …` passes each check on
its own (both counts are below 10k) while the *total* iteration count is
52 × 8294 ≈ 431k. Since the inner body was again small enough to not push
output past the line budget, the process spent 20 minutes doing re-parse
work per inner iteration before the fuzzer killed it.

**Exposed by:** `cargo fuzz run assemble`. Saved as `timeout-b0bdd5a0…`
after the bug #3 fix landed. This was the third timeout in the same family,
each one exposing a strictly finer gap in the previous fix:
- #2: no budget at all → catch total output.
- #3: output budget doesn't see work when body is empty → catch per-FOR count.
- #5: per-FOR count doesn't see cross-FOR multiplication → catch cumulative
  iterations.

**Fix:** Added `total_for_iterations: usize` to `Expander`. Bumped once per
inner loop body in `process_for`, checked against `max_output_lines`. If
the cumulative count exceeds the budget, fail with
`ExpansionBudgetExceeded`. 1200s → 38ms on the minimised artifact.

**Category:** *Per-site bound vs. aggregate bound.* Individual-site caps
compose correctly only if the resource they bound is additive at that
site. Iteration count doesn't add at a site — it multiplies across sites.
An aggregate counter captures the invariant the per-site cap meant to.

**Defence:** When bounding a resource that can be distributed across
multiple call sites (FOR iterations, recursion entries, allocation calls),
the real bound lives on an aggregate counter, not on any single site.
Per-site caps are useful as an additional defence (fail fast on a single
obviously-bad call) but shouldn't be the load-bearing one.

## 6. Bare `=` in infix expression position silently accepted

**Where:** `src/asm/preprocessor/evaluator.rs`, `Parser::expr`.

**What:** The Pratt loop called `peek_infix()` and broke when it returned
`None`, returning the accumulated LHS. `peek_infix()` returns `None` for
a lone `=` (only `==` is recognised), so an expression like `7=` parsed
as `7` with `=` treated as ignorable trailing content. The tolerance for
trailing content is intentional (`3 + 4 extra` returns 7 to match pmars),
but it should *not* extend to operator-shaped characters that the Pratt
loop is actively looking for.

**Exposed by:** `cargo fuzz run assemble_differential` — the new
dmars-vs-pmars differential target, on its very first interesting input
(`djn<7=,77`, found in <1s). dmars emitted A-value 7, pmars emitted 0.

**Root cause on the pmars side (for context):** pmars's `getop` in
`eval.c` sets `*oper = EQUAL` only when the following char is also `=`;
on a lone `=` the `else` branch is missing and `*oper` is left
**uninitialised**. On the stack it happened to be `0`, and since
`EQUAL == 0` in the `{EQUAL,NEQU,GTE,LTE,AND,OR,IDENT}` enum, pmars
accidentally treated `7=` as `7 == (next-val)` — where the next val came
from a failed `getval` on the null terminator (also 0) — giving
`7 == 0 → 0`. So pmars's 0 is itself a UB-driven accident; neither side
was correct. The divergence is on invalid Redcode.

**Fix:** In `Parser::expr`, before the `peek_infix()` call, check for a
lone `=` (i.e. `=` not followed by `=`) and return
`EvalError::UnexpectedChar('=')`. Register assignment (`x = expr`) is
consumed inside `primary` / `ident_or_register` and never reaches the
infix loop, so this fires only on the genuinely invalid shape.

**Category:** *Silent tolerance past an operator-shaped character.* The
"ignore trailing content" rule was fine for whitespace, commas, and
operand-terminator bytes; it was too loose for bytes that look like
half of a real operator. The bug is the missing distinction between
"trailing content after the expression ended" and "unrecognised content
in a position where an operator was expected".

**Defence:** When a parser has an explicit "tolerate trailing content"
rule, restrict it to bytes that could plausibly be a legitimate
terminator (whitespace, separators, delimiters). Operator-shaped bytes
in a position that the parser was actively trying to consume should
error, not silently halt.

## 7. Differential fuzzer catches a pmars buffer-UB (fixed in our vendored copy)

**Where:** `doc/pmars-0.9.4/src/asm.c`, `trav2()`'s opcode branch
(patched at build time via `build.rs::patch_asm_c`).

**What:** An input like

```
FOR	2
	CMP+9,*2
ROF
```

(no whitespace between `CMP` and the operand text) made pmars emit
`CMP.I $9, *22` instead of `CMP.I $9, *2`. Varying the last B-digit
showed a clean pattern: `*20` → `*200`, `*99` → `*999`, `*234` →
`*2344`. The last digit of the B operand gets silently duplicated,
only inside a FOR body, only when there's no trailing whitespace on
the body line.

**Root cause:** pmars's expansion pass, inside `trav2()`, copies
non-whitespace operand bytes into a static `buf` that was just
primed by `strcpy(buf, token)` to `"<opcode>\0"`:

```c
while (buffer[idxp] && !isspace(buffer[idxp]))
    buf[j++] = buffer[idxp++];
if (isspace(buffer[idxp])) {          // ← terminator only written
    buf[j++] = ' ';                   //   in the whitespace branch
    buf[j] = '\0';
}
```

`buf` is the same static 1600-byte array pmars uses as its
`fgets()` file-read buffer, only resetting `buf[0]` between reads.
After reading `\tCMP+9,*2` (length 9), positions `buf[5..9]` hold
`9,',*,2,\0`. A shorter subsequent line (`ROF`) only overwrites
`buf[0..4]`, so those bytes remain stale going into expansion. The
while loop fills `buf[3..7]` with `+9,*2` and exits on `\0` (no
trailing whitespace), the isspace branch is skipped, and `buf[j]`
is never re-null-terminated. The next `concat(dest, buf)` walks
through the stale `'2'` at `buf[8]` until it hits the next null at
`buf[9]`, emitting `CMP+9,*22` into the expanded line.

**Exposed by:** `cargo fuzz run assemble_differential` — the new
dmars-vs-pmars target, tripping within seconds on a seed-corpus
input `FOR\t88\n\tCMP+9,*2\nROF`. Confirmed by a minimal instrumented
patch (logging `buf`, `dest`, `idxp` at the concat site). Both halves
of the stale content (`2` at pos 8, `\0` at pos 9) came from a
verifiable reading sequence through `asm.c`'s line-buffer reuse.

**Fix (applied in our build, not upstream):** `build.rs::patch_asm_c`
now rewrites the tail to unconditionally terminate:

```c
if (isspace(buffer[idxp])) {
    buf[j++] = ' ';
}
buf[j] = '\0';                       /* dmars patch */
```

Same mechanism as our existing format-string fix for `textout()`:
copy the vendored sources into `OUT_DIR/pmars_src/`, substitute the
buggy line, compile from there. This means our in-process pmars
oracle no longer produces the corruption, and differential-fuzzer
divergences on this axis disappear. Upstream pmars is untouched.

**Category:** *Static buffer reused across phases, with a
null-terminator that only fires in one branch.* The file-reader and
the expansion pass share the same `buf`, and one of them (the
expansion's opcode branch) has a path that writes into the middle
of `buf` and relies on previous `\0`s still being present past the
write. They aren't, when a longer input line previously flowed
through. Classic C-era "the terminator will be there" assumption
against a shared buffer.

**Defence (for us, not pmars):** When patching a third-party C
dependency for use as a differential oracle, expect to find this
class of bug. Memory-UB-in-the-oracle surfaces as "divergence on
input X" and reads like a dmars bug at first glance. Always trace
pmars's state before assuming the LHS (dmars) is wrong; the
in-process FFI makes this tractable (instrument, rebuild, rerun
the single input in seconds).

**Defence (upstream-applicable):** For C code using a static buffer
across phases, the invariant "the buffer is null-terminated at
`buf[strlen(buf)]`" is only safe if *every* write path terminates.
A mid-buffer write that relies on a terminator left by some earlier
call is a latent bug — the terminator can be pushed further out by
any longer input upstream.

## 8. Differential harness skips: the asymmetric-rejection surface

Four related fuzz-harness tightenings, committed once their
signatures became visible. Each one filters a shape where neither
dmars nor pmars can be said to be "wrong" — the input itself is
pathological in a way that guarantees divergence, and every
iteration finds another mutation of the same shape until the filter
lands.

**a. Embedded NUL bytes.** pmars uses C-string APIs throughout
(`strlen`, `isdigit`, `get_token`), all of which truncate at `\0`.
dmars's Rust-native lexer treats the whole `&str` as content. A
shape like `"d equ p0\0,1"` looks like `"d equ p0"` to pmars and
the full string to dmars — phantom labels, swallowed operands,
unavoidable divergence. Skip when `source.as_bytes().contains(&0)`.

**b. Silent-empty pmars.** The harness already skipped on
`ours.instructions.is_empty()` (pmars's default `ORG 0` on empty
input). The symmetric case — pmars silently produces zero
instructions, no errors — surfaces on malformed bodies, unknown
pseudo-ops, dangling labels, stray control chars. dmars's tolerant
parser often emits *something*. Neither side treats these as real
Redcode. Skip when `theirs.instructions.is_empty()`.

**c. Long digit runs.** pmars's `eval_expr` goes super-linear on
numeric literals surprisingly early — `dat #4000000000000000009`
(19 digits) hangs pmars 60+ seconds while dmars parses in
microseconds. Real Redcode values fit in 5 decimal digits (core
size ≤ 65535). Cap consecutive digits at 12.

**d. Long identifier-letter runs.** Same family: a 130-char
`tkkkk...kkkk&i` identifier inside a FOR body hangs pmars on
symbol-table allocation/lookup. Real Redcode identifiers rarely
exceed ~20 chars. Cap consecutive ASCII letters at 32.

**e. Backslash.** pmars's file reader treats a trailing `\` on a
line as line-continuation: fgets the next line and appends. When
the `\` is on the *last* line, fgets returns NULL (EOF), the
`if (fgets(...))` body skips, and `conLine = TRUE` never clears.
The while-loop spins forever. dmars has no line-continuation
feature. Skip inputs containing any `\`.

**f. Opcode-adjacent-to-sigil.** When no space separates the
opcode from an addressing sigil (`SPL#e`, `MOV@1`), pmars's `trav2`
opcode branch slurps the rest of the token as raw text without
running identifier substitution — so a FOR counter referenced in
the operand becomes an un-substituted `e`, which then evaluates as
the uninitialised single-letter register (= 0) once the FOR scope
is torn down. dmars substitutes correctly and diverges. Real
warriors always put a space between opcode and operand. Skip when
any ASCII letter is directly followed by `# < > * @ { }`.

**Category:** *Asymmetric rejection and asymmetric DoS.* Neither
side is a bug, neither side matches the other, and the fuzzer
finds arbitrarily many mutations of each shape. Per-site filtering
is the right lever because *the shape itself* is not something a
real-world warrior will ever produce — adding the filter costs
nothing but keeps the fuzzer focused on cases where a fix is
actually possible.

**Defence (for us):** The first sign that a harness needs a new
filter is "the fuzzer keeps rediscovering the same shape, finding
after finding, with no meaningful fix on either side." Resist the
urge to either (a) make dmars match pmars's buggy behaviour or
(b) patch pmars deeper than necessary. Add the filter, write down
*why*, and move on.

## 9. Pmars memory-UB on FOR body opcode with no trailing whitespace

Already covered in detail in bug #7 above — the first finding of
this run. Listed again for numbering clarity.

## 10. Label on line before FOR is the loop counter (pmars parity)

**Where:** `src/asm/preprocessor/expander.rs`, the `Block::For`
handler in `process_blocks`.

**What:** pmars's `blkfor` picks up the most-recently-added pending
label as the loop counter (LIFO via `addsym` prepend). Inline form
`i for 3` and separate-line form `i\nfor 3` are equivalent. With
multiple pending labels, only the last (closest to `for`) becomes
the counter; earlier ones stay as regular RLABELs bound to the
emit address.

dmars was only honouring the inline form — the separate-line case
left `counter_name=None` and bound the label as a regular label.
In a FOR body that referenced the label, dmars emitted the same
address every iteration while pmars varied (1, 2, ..., count).

**Exposed by:** `assemble_differential` on input
`e\nfor 9\nSPL e\n;\nrof\n` — dmars said A=-3 for every iteration,
pmars iterated 1..=9. Confirmed with a probe sweep across inline
vs separate-line vs multi-label variants.

**Fix:** In the `Block::For` handler, if `counter_name` is `None`,
pop the last of `(pending_labels ++ leading_labels)` and use it as
the effective counter. Earlier labels continue through the
`LabelMarker` path and get bound to the current emit address.

**Category:** *Partial pmars feature implementation.* dmars had
the mechanism (`counter_name`) but only wired it up for the
single-line syntactic form. The test suite covered that form and
not the label-before-FOR one.

**Defence:** When porting a feature from a text-based preprocessor
to a token-based one, enumerate every *syntactic* way the feature
can be spelled in the source, not just the canonical one. In
pmars, labels on separate lines and labels on the same line both
flow into the same `symtbl` chain — dmars had separate code paths
for them and only one was complete.

## 11. Primary-adjacency silently stops at the second primary

**Where:** `src/asm/preprocessor/evaluator.rs`, `Parser::expr`.

**What:** pmars's text-substitute-then-eval pipeline concatenates
adjacent pieces: `3 5` → "35" → 35, `3top` with `top=-1` → "3-1"
→ 2. dmars's Pratt evaluator resolves idents at parse time, so
after returning from `primary`'s `3`, the infix loop sees another
digit / ident_start / `(` — none of which look like an operator
— and breaks, silently returning 3. Divergence.

Caught first on a real-looking warrior with `-3top` (where `top`
is a label), later on `0x` (where `x` is an EQU'd register)
after extending the check to also catch `(` — dmars substitutes
negative EQUs as `(-N)`, so `0x` with `x equ -2` flows through as
`"0 (-2)"` and the infix loop's next byte is `(`, another
primary-start.

**Fix:** Before `peek_infix`, if the next byte is a digit,
ident_start, or `(`, return `EvalError::UnexpectedChar`. Register
assignment (`x = expr`) is already consumed inside `primary` /
`ident_or_register`, so this never fires on valid uses.

**Category:** *Divergence between two valid-but-incompatible
parsing strategies.* dmars's strategy (parse-then-resolve) is more
principled; pmars's (substitute-then-parse) is more permissive.
Matching pmars exactly would require a full text-substitution
refactor. Rejecting the shape is the pragmatic fix and matches
how real warriors are written (operators between primaries).

**Defence:** When a parser has a tolerant-trailing rule, restrict
it to bytes that could plausibly be a *terminator* — whitespace,
delimiters, comment starts. Bytes that could start another primary
are a shape-level contradiction and should error.

## 12. Bare `f` and `v` whitespace in lexer (pmars parity)

**Where:** `src/asm/preprocessor/lexer.rs`, `skip_whitespace` and
the top-level dispatch.

**What:** pmars uses C's `isspace()` throughout, which matches
`\t \n \v \f \r ` (six characters). dmars's lexer was skipping
only ` ` and `\t`. A single form-feed (`\x0c`) at the start of a
line left the rest of that line unparsed (tokenised as one
phantom opaque token) and the whole line was effectively dropped.

**Exposed by:** `assemble_differential` on `\x0cdat 1\nspl 1\n`
(dmars=1 vs pmars=2 instruction count).

**Fix:** Extend `skip_whitespace` and the top-level dispatch arm
to also consume `\v` (0x0b) and `\f` (0x0c). `\n` and `\r` keep
their separate handling — `lex_newline` sees them first.

**Defence:** When documenting whitespace behaviour, enumerate
against the reference implementation's *actual function* (here
`isspace()`), not the abstract "whitespace" concept. Every C
program that predates Unicode treats at least these six bytes as
whitespace; a reimplementation that covers only ` ` and `\t` is
silently non-conforming.

## 13. FOR header with trailing `;comment` collapses body_span

**Where:** `src/asm/preprocessor/lexer.rs`, `lex_for_expression`'s
`;` arm.

**What:** A FOR header with a trailing comment (`i for 7;c\n...`)
produced token stream `Ident, For, Number, Comment, RawString,
Newline, Rof, ...` — note the missing Newline between the FOR
header and the body RawString. `normalize`'s line segmentation
keys on Newline tokens, so everything collapsed into a single
logical line. `block_builder` then read the FOR's `body_start`
from the (only) Newline and computed `body_span` with length 0,
producing no instructions from any iteration.

**Exposed by:** `assemble_differential` on
`i for 7;mak\nt&i spl 50\n;\nrof\nspl 1` — dmars=1, pmars=8.
Confirmed by token-stream probe against the no-comment variant.

**Fix:** In `lex_for_expression`, the `;` arm no longer transitions
to `ParsingForBody`. It just lexes the comment and returns. The
next lexer dispatch still sees `ParsingForExpression`, hits the
`\n` arm, emits a Newline token, *and then* transitions — same
token stream as the no-comment case save for the inserted
Comment.

**Category:** *State-machine transition that skipped a side effect.*
The `\n` arm emits a Newline token and transitions to the body
mode. The `;` arm was transitioning without emitting a Newline,
relying on `lex_for_body`'s own newline handling to recover —
but `normalize` needed that Newline at the token stream level,
not inside a RawString span.

**Defence:** When a state-machine's transitions emit side-effects
(tokens, in this case), every transition path to the same
destination state should emit the same side-effects. A "we'll
catch this downstream" shortcut couples two otherwise-independent
layers and breaks silently when either changes.

## 14. EQU substitution no longer wraps bodies in `(...)` (pmars parity)

**Where:** `src/asm/preprocessor/expander.rs`, `lookup_and_expand`.

**What:** pmars's `trav2` does pure text substitution for EQU
macros — no grouping is added. dmars had been wrapping every
substituted body in parentheses, which changes arithmetic when
the body contains an operator whose precedence is weaker than the
surrounding context:

```
st equ 8-11 ... dat <st*3, <st*3+1
  pmars : `8-11*3`   = 8 - (11*3) = -25
  dmars : `(8-11)*3` = -3 * 3     = -9
```

dmars was "more correct" per natural arithmetic but diverged from
pmars. Corpus warriors that need grouping already parenthesise
their own bodies (`fi equ (175*11-3993)` in the same fuzz
artifact), so dropping the auto-paren doesn't break any
`oracle_compare` test — 274/274 still pass.

**Fix:** Wrap substituted bodies with single spaces (pmars emits
a space between tokens in its expansion buffer anyway; they're
safe for tokenisation but leave operator precedence alone)
instead of parens.

**Category:** *Overly defensive abstraction leak.* Adding parens
protected against precedence surprises in most cases but changed
the arithmetic. pmars's contract is explicit: EQU is a
macro-expansion primitive, not a named-value primitive. Authors
who want named-value semantics write `x equ (expr)` explicitly.

**Defence:** When re-implementing a macro system, preserve its
*substitution* semantics exactly. Clever extensions (parens,
type-checking, escaping) that make the common case safer also
change the contract that programs may be relying on.

## 15. Bare `&` or `|` in infix position silently stops

**Where:** `src/asm/preprocessor/evaluator.rs`, `Parser::expr`.

**What:** Same family as bug #6 (`=`). pmars's only valid operators
starting with `&` or `|` are the doubled forms `&&` and `||`. An
input like `2 & & 3-2*1 - 0 || 1` expanded to `"2 & & 3 - 2 * 1 - 0
|| 1"` by the time it reached the evaluator — the expander splits
each `&` into its own Ampersand token and inserts spaces between
every pair of tokens, so `&&` with a space becomes two isolated
`&`s. The evaluator's infix loop `peek_infix`-matches `(b'&',
Some(b'&'))` for `&&`; a lone `&` returns `None` and the loop
breaks silently, returning the LHS.

**Exposed by:** `assemble_differential` on `i;r\nmov 2 & & 3-2*1 -
0 || 1,17\n;\nm` — dmars A=2 (silent stop), pmars A=1 (correctly
computed the whole boolean expression). Minimised to
`r\nmov 2 && 2,17\n` for readability (same mechanism — the minimizer
happened to collapse the `& &` to `&&` because the harness still
triggered on the adjacent form via token-split rendering).

**Fix:** Generalise the existing `=`-specific check in `Parser::expr`
to also catch bare `&` and `|` in infix position. Same rationale:
pmars would UB in `getop()`'s missing-else branch; dmars should
reject rather than silently halt and diverge.

**Category:** *Operator-prefix character that isn't itself a valid
operator.* Single `=`, `&`, `|` each have this shape in pmars:
they exist only as the first character of a two-char operator, and
standalone they're an unrecoverable parse state. Rejecting all
three uniformly makes the evaluator's stop condition coherent.

**Defence:** When listing valid infix operators, write down the
complement too: which characters COULD start an operator but
aren't themselves one. Every such character is a potential
silent-stop bug. The `=`, `&`, `|` set is standard; a grep on
`peek_infix` (or its equivalent) for two-char patterns produces
it mechanically.

## 16. Letter-run filter missed `_` (same pmars DoS)

**Where:** `fuzz/fuzz_targets/assemble_differential.rs`.

**What:** Bug #8d capped consecutive ASCII letters at 32 to avoid the
symbol-table-allocation hang pmars hits on long identifier names.
It used `b.is_ascii_alphabetic()` — which does not include
underscores. Underscores are valid identifier continue-chars in
Redcode (e.g. `_COUNTER`), so a run of 100+ `_` characters passed
the filter and hit the same hang.

**Exposed by:** `assemble_differential` timeout on an input with
a ~120-char underscore identifier embedded in a FOR body.

**Fix:** Count underscores alongside letters in the run counter.
Same cap of 32.

**Defence:** When choosing a character class, match whatever class
the *reference implementation* uses. pmars uses `is_alpha(ch) ||
isdigit(ch)` for identifier continue-chars with `_` also accepted
separately — our filter has to mirror that union, not the subset
that felt natural in isolation.

## 17. Generalised control-char filter (was NUL-byte only)

**Where:** `fuzz/fuzz_targets/assemble_differential.rs`.

**What:** The NUL-byte skip from bug #8a was too narrow. The same
class of divergence surfaces on any ASCII control byte other than
the standard whitespace set (tab / LF / VT / FF / CR): pmars uses
`isspace()` throughout, which doesn't match bytes like `\x01` –
`\x08` or `\x0E` – `\x1F`, and `get_token()` falls through to
`MISCTOKEN` for them. They land in weird positions (mid-FOR-count,
mid-operand) and cause `BAD_EXPR` / truncated tokenisation on
pmars while dmars's Pratt parser ignores them as trailing /
unknown.

**Exposed by:** `assemble_differential` on
`r for 3\x01s\nmov >-1,1\nrof\n` — dmars expanded the FOR 3
times (parsed count as 3, ignored `\x01s`), pmars got BAD_EXPR on
the count and fell through to emitting the `mov` once as if the
FOR never opened (1 instruction).

**Fix:** Replace the `contains(&0)` check with a scan that rejects
any byte `< 0x20` outside `\t \n \v \f \r`. Same spirit as the
previous skip, wider net.

**Defence:** The original "no NUL bytes" rule was correct for the
specific symptom but missed the broader principle: pmars treats
printable-ASCII as the source character set and anything else is
"not whitespace, not a token char, maybe wedged into a parse
state." When filtering for "real Redcode source," start from the
whitelist (printable + standard whitespace) rather than
blacklisting the specific pathological byte.

## 18. `;redcode` is pmars's warrior boundary — dmars doesn't see it

**Where:** `fuzz/fuzz_targets/assemble_differential.rs`.

**What:** pmars's `globalswitch` (in `asm.c`) treats the magic
comment `;redcode` as "start of a new warrior" — the parser
disposes of `sline` up to that point and restarts fresh from the
line after. This matters for files that concatenate multiple
warriors with `;redcode` headers between them; for single-warrior
files it's conventionally the first line and both implementations
naturally agree (nothing to discard).

dmars has no equivalent feature. It treats `;redcode` as an
ordinary comment, so an input like

```
;
jmp 22
;redcode
;t1
jmp 2,2
```

produces two JMP instructions from dmars but only one from pmars
(which discarded the first `jmp 22` along with everything else
preceding the `;redcode`).

**Exposed by:** `assemble_differential`. The original full input
had nested `;redcode` boundaries and a mix of before/after
instructions, triggering a 6-vs-3 count mismatch that tmin
reduced to the shape above.

**Fix:** Filter inputs containing `;redcode` (case-insensitive) in
the harness. Real warriors put it at the top and we still exercise
them through `oracle_compare`; fuzz inputs that place it
mid-file construct a content-truncation divergence with no
correctness fix on either side — implementing `;redcode` handling
in dmars is a feature, not a bug fix, and isn't needed for the
single-warrior use case.

**Category:** *Multi-warrior-file feature that single-warrior
parsers don't implement.* pmars's `;redcode` header machinery
predates single-warrior-file usage — it was designed for
tournament inputs that concatenated many warriors. dmars skipped
the machinery because modern use is one-warrior-per-file, but the
fuzzer constructs the old interleaved form.

**Defence:** When a reference implementation has magic-comment
semantics (anything that parses `;foo` as more than just a
comment), enumerate the full set upstream uses and either port
them or document their absence. pmars's list: `;redcode`,
`;name`, `;author`, `;assert`, a few more. Leaving these as "they
look like comments so we ignore them" diverges from upstream on
any file that actually uses the feature.

## 19. EQU silently overrode a pre-existing label binding

**Where:** `src/asm/preprocessor/expander.rs`, `process_equ`.

**What:** On an input that defines a name first as a label and then
again as an EQU —

```
d      div 20,<2       ; `d` is a label bound to address 0
d equ 2667              ; later EQU with the same name
...
mov bomb,<+2*d          ; uses `d` in an expression
```

— pmars reports "Ignored, redefinition of label 'd'" and keeps the
label (so `d` resolves to 0, and `<+2*d` becomes `< (0 - line) * 2 =
-34`). dmars was silently letting the EQU win (so `d` resolved to
`2667`, and `<+2*d` became `<5334 - line` ≡ `<-2666`). Three
instructions in the fuzz-minimised warrior differed as a result.

Initial writeup misdiagnosed this as a pmars-like "label references
substitute as relative offsets at trav2 time" timing issue. Actual
cause was simpler: dmars tracked EQU-to-EQU collisions but not
label-to-EQU collisions. An EQU defined after a label-only line
silently replaced the label's semantics.

**Exposed by:** `assemble_differential`. The full warrior looked
like real code (labels, EQUs, FOR-style constructs), which is why
it took a substantial minimisation and side-by-side listing diff
to notice the `d` redefinition hidden on line 3.

**Fix:** Added a `bound_names: HashSet<String>` to `Expander`,
populated via a new `take_pending_labels()` helper that all seven
`std::mem::take(&mut self.pending_labels)` call sites now route
through. `process_equ` checks whether the new EQU name already sits
in `bound_names` (and isn't being defined as a pending alias on the
same line) — if so, return `LabelRedefinition` rather than silently
overriding. Matches pmars in the "this is ambiguous" sense without
trying to mirror pmars's "keep label, drop EQU" choice (either way
the differential fuzzer skips).

**Why it wasn't caught sooner:** every corpus warrior in `warriors/`
parenthesises EQUs whose body has an operator
(`fi equ (175*11-3993)`, `imp equ (impcopy+1700)`), and none of
them reuse a label name for an EQU. The construct is syntactically
legal but semantically ambiguous; it only appears in fuzz-generated
inputs.

**Category:** *Namespace collision detection that covered only one
axis.* dmars already detected EQU-to-EQU collisions (same name,
different body → error). The axis label-to-EQU was missed because
labels and EQUs live in different data structures in the expander
(`pending_labels` / attached-to-ExpandedLine vs `text_macros`) and
the EQU path only consulted `text_macros.insert()`'s return value.

**Defence:** When two namespaces can share names, the collision
check needs to see into both. Here the fix was to maintain a
shared `bound_names` set that tracks every name either namespace
commits to — not to try to shoehorn labels into `text_macros` or
vice-versa. Regression seed
`fuzz/regression/assemble/equ-label-redefinition{,-min}` preserves
the exact shape.

## 20. Extend ASCII-control filter to also reject high-bit bytes

**Where:** `fuzz/fuzz_targets/assemble_differential.rs`.

**What:** Bug #17 narrowed the NUL-byte skip to "ASCII control bytes
other than standard whitespace." That caught the low-byte cases but
left the high half of the byte space (`0x7f`-`0xff`) in play. pmars
hangs ~22 minutes on an input that combines high-bit bytes (`0xea`,
`0xf1`, …) with a FOR-421 loop and chained EQU definitions — the
high-bit bytes appear inside EQU bodies and FOR-expanded lines, and
the combination seems to produce super-linear work in pmars's
`trav2` / symbol-table path. dmars parses the same input in ~2 ms.

**Exposed by:** `assemble_differential` timeout after 1344 s on a
334-byte input with `for 421` + `&i`-chained labels + EQU bodies
containing bytes like `0xea 0x90 0x9a`.

**Fix:** Widen the filter from "allow printable-ASCII range
(inclusive)" into an allowlist: only accept `0x20..=0x7e` plus the
standard whitespace set. Real Redcode is ASCII; anything else is
fuzz-only noise.

**Defence:** The earlier "deny ASCII control chars" framing was
still a blacklist in disguise — it allowed the entire high byte
half by omission. When the reference parser's valid input
character set is known and small, encode it as an allowlist; that
way any extension of the byte space (high-bit, Unicode, escape
sequences) gets rejected by default rather than silently passed.

## 21. Opcode-adjacent filter missed `+`, `-`, `!`, `(`

**Where:** `fuzz/fuzz_targets/assemble_differential.rs`.

**What:** Bug #8f filtered opcode-letter directly followed by an
*addressing-mode sigil* (`#<>*@{}`), catching `SPL#e` / `MOV@1`. It
missed the case where the operand starts with an arithmetic
unary-operator instead of a mode sigil — `JMP+i`, `ADD-1`, `NOP!x`,
`DAT(1)`. Same pmars bug (trav2 opcode-branch slurps raw text, skips
identifier substitution, FOR counter references resolve to the
default register = 0).

**Exposed by:** `assemble_differential` on
`i for 5\nL&i jmp+i,i+1\nRof` — dmars emitted JMP `$1..$5, $2..$6`
(counter correctly substituted per iteration), pmars emitted
`JMP $0, $1` five times (counter un-substituted, evaluates to
register-0).

**Fix:** Widen the byte list from addressing sigils to every
byte that could start an operand expression:
`#<>*@{} + - ! (`. Real Redcode always puts whitespace between
opcode and operand, so the filter stays safe.

**Defence:** Enumerate the *full* set of characters that can
follow the opcode in valid syntax. The sigils were the obvious
case but the grammar also lets expressions start with unary
operators or `(`. A fuzzer will find whichever member of the set
the filter forgot.

## 22. Cap same-byte runs (pmars paren-recursion DoS)

**Where:** `fuzz/fuzz_targets/assemble_differential.rs`.

**What:** Bugs #8c, #8d, #16 capped digit and identifier runs.
Non-alphanumeric bytes slipped through. An input like
`MOV.I$1)))))))...)$0)))))...)` (200+ `)` characters) hangs pmars
20+ minutes on eval_expr's unbalanced-paren path while dmars parses
in ~160 µs.

**Exposed by:** `assemble_differential` timeout on a 453-byte input
consisting mostly of `)` characters.

**Fix:** Add a third counter that bumps on every byte that doesn't
hit the digit or identifier arms, resets when the byte changes,
and caps the run at 16. Real Redcode rarely has more than two of
the same punctuation in a row (`))`, `  `); 16 is a safe ceiling
that still catches fuzz-only pathological inputs.

**Defence:** When capping "runs," enumerate every byte class that
can form them — not just the obvious-character ones (letters,
digits). Punctuation and whitespace repeat too, and pmars's
parsers react differently to each. A single "any-byte run" cap
is what the filter wanted from the start.

## 23. Ident-run cap was broken by embedded digits

**Where:** `fuzz/fuzz_targets/assemble_differential.rs`.

**What:** The `idents` counter from bug #8d / #16 bumped on letters
and `_`, but reset to zero whenever it hit a digit. In Redcode,
digits are valid identifier-*continue* characters (`deta_pp6pp` is
a single identifier), so a long name with digits inside flew under
the 32-char cap — pmars's symbol-table hang still fires.

**Exposed by:** `assemble_differential` timeout on an input full
of `deta_pp6pp` / `pppppp6pp` segments — each segment looked like
its own short identifier to our counter, but pmars saw one ~300-
char identifier and hung for 21 minutes.

**Fix:** Treat identifier-continue as the union of letters, digits,
and underscore for the purpose of the 32-char cap. Keep a
separate 12-char cap for *bare* digit runs (the BIGNUM hang is
distinct from the long-name hang). `same_run` counter stays on
non-ident bytes only.

**Defence:** When deriving caps from the reference implementation's
character classes, cross-check against the *is_alpha_or_digit*
equivalent, not just `is_alpha`. Identifier continue is the usual
offender.

## 24. Label-redefinition via pending-as-EQU-alias path

**Where:** `src/asm/preprocessor/expander.rs` — `take_pending_labels`
and the macro-instruction detection in `process_code`.

**What:** Bug #19 added a `bound_names` set to catch EQU definitions
colliding with labels. Missed a second path:

```
n              ; label-only, pending
newl equ SPL2  ; EQU — pending label `n` is aliased to body "SPL2",
               ;       so "n" is now both in bound_names and
               ;       text_macros
n              ; label-only again — but lookup_macro("n") returns
               ;       Some("SPL2"), so the expander treats this
               ;       line as a *macro-instruction* (emit `SPL2`
               ;       as the instruction), not a regular label
JMP 2          ; now missing the `n` label entirely
```

Inside a FOR body, the `n`-as-macro-instruction fires once per
iteration, producing phantom SPL instructions. Fuzz input with FOR
12 + this pattern emitted 35 instructions in dmars vs 12 in pmars.

**Fix:**
1. `take_pending_labels` now errors if a pending label name is
   either already in `bound_names` or in `text_macros` — so the
   second standalone `n` line, if it *does* reach pending_labels
   in the presence of an existing alias, triggers a
   `LabelRedefinition` error.
2. The macro-instruction detection explicitly skips when the ident
   is already in `bound_names`. Previously any standalone ident
   whose name had a macro body was treated as a macro-instruction;
   now we require the name to *not* be a bound label first.

Together these stop the alias-then-reuse path silently synthesising
extra instructions.

**Category:** *Two overlapping paths that each looked correct in
isolation.* `pending_labels` push and `lookup_macro`-as-instruction
treat the same ident differently depending on which path fires
first. The first fix (bug #19) only covered the EQU-name side; the
fuzzer found the pending-alias side, which arrives by a different
route and needed its own check.

**Defence:** When more than one code path can consume the same
ident (label, EQU alias, macro instruction), every path that
"commits" the name needs to consult the same collision set.
Listing the paths up-front is worth it: label-on-instruction,
label-only-flushed-as-EQU-alias, label-only-expanded-as-macro-
instruction, label-only-held-for-next-definer. Bug #24 surfaced
the third; the fix now covers it.

## 25. pmars MAXLINE buffer splits long lines and hangs the parser

**Where:** `fuzz/fuzz_targets/assemble_differential.rs`.

**What:** pmars's `fgets` buffer is `MAXLINE = 256` bytes. Any line
≥ 255 chars gets split across two `fgets` calls, and the parser's
`trav2` token loop cannot terminate when an operator/identifier run
straddles that boundary. dmars parses the same input in microseconds;
pmars hangs for 30+ seconds.

**Exposed by:** `assemble_differential` timeout (38 s) on a 607-byte
input whose first line was 284 chars — a dense `M&M&M&M…` expression
with 74 `&` operators. The hang is not about `&` specifically: any
operator (`+ - * / % | ^` or even whitespace) between undefined
identifiers reproduces it. Threshold measured empirically:
`'a' + '&a' * 126` (253 chars) parses in 1 ms, `'&a' * 127`
(255 chars) hangs indefinitely.

**Fix:** Cap every line at 200 chars in the harness. Real Redcode
rarely exceeds 80 chars/line; 200 leaves room for moderately long
expressions without reaching the 255-char cliff.

**Category:** *Fixed-size C buffer as an algorithmic attack surface.*
pmars's reader treats `MAXLINE-1` chars as "one line" regardless of
whether it ends at a newline. Downstream parsers assume one fgets =
one line, and mis-re-synchronise when that assumption breaks.

**Defence:** When a reference implementation uses `fgets(buf, N, f)`,
its effective line length limit is `N-1`; inputs longer than that
are not "long lines" to that implementation, they are undefined
behaviour. Worth filtering at the harness boundary before spending
oracle time on them.

## 26. Opcode-adjacent `$` (direct addressing) was missed by the filter

**Where:** `fuzz/fuzz_targets/assemble_differential.rs`.

**What:** Bug #21 added `+ - ! (` to the opcode-adjacency filter.
Still missing: `$`, the direct-addressing sigil. When a fuzz input
puts an opcode directly against `$` followed by an identifier
(`SPL$e`, `MOV$x`), pmars's `trav2` slurps the rest of the token as
raw text without running identifier substitution — so a FOR counter
referenced there resolves to its stored label value (usually 0)
instead of the iteration value. dmars correctly tokenises and
substitutes, so the two diverge on the counter.

**Exposed by:** `assemble_differential` crash on
`e\nfor 9\nSPL$e\nrof`: dmars emitted `SPL.B $1,$0` through
`$9,$0` (counter-substituted); pmars emitted 9 copies of
`SPL.B $0,$0` (bare label value). With a space — `SPL $e` — both
agree on `$1..$9`.

**Fix:** Add `$` to the opcode-adjacency byte set. Real warriors
always space-separate opcode and operand.

**Category:** *Incomplete byte-class enumeration.* Each round of
this filter has missed one more byte that Redcode's grammar allows
as an operand start. `$` is the last of the addressing-mode sigils
— `#@<>*{}$` are the full set per the '94 spec.

**Defence:** When filtering on "operand-start byte," enumerate the
complete set from the grammar (addressing sigils, unary operators,
parentheses, numeric literal starts if relevant) rather than adding
them as the fuzzer finds them.

## 27. Two new filter axes: whitespace-separated digits + digit-adjacent `< >`

**Where:** `fuzz/fuzz_targets/assemble_differential.rs`.

**What:** The differential fuzzer found two more pmars eval_expr
pathologies in one crash campaign.

1. **Whitespace-stripped digit concatenation.** pmars's `trav2`
   strips whitespace between adjacent digit tokens when building its
   expression buffer, so `*1 2` becomes `*12`, `*12 34` becomes
   `*1234`, and `*1 2 3 4` becomes `*1234`. dmars's parser correctly
   errors on the juxtaposition. Minimal repro: `dJn *5 5,*8` —
   pmars emits `DJN.B *55, *8`; dmars returns
   `UnexpectedChar('5')`.

2. **Chained `<` `>` comparisons with different associativity.**
   dmars's arith-eval treats `<` and `>` as left-associative
   comparison operators (C-like). pmars evaluates them with a
   different associativity/precedence — the two diverge on any
   three-or-more-operand comparison chain. Minimal repro:
   `dJn *1<-1>2-3*4<5,*8` — dmars = `*1, *8` (from
   `((1 < -1) > -10) < 5` = 1), pmars = `*0, *8`. Same source fine
   without the embedded `*4`, confirming it's precedence/associativity
   specifically, not a general expression bug.

Both divergences only fire on fuzz-synthesised expressions — real
warriors use named constants and at most one addressing-mode sigil
per operand, never chained comparisons against bare digits.

**Exposed by:** `assemble_differential` crash on a 107-byte input
with a dense `*5<---8>9---2*5<2` A-operand.

**Fix:** One combined harness pass. Skip a line (outside `;`
comments) if either:
- Two ASCII digit runs are separated only by inline whitespace
  (`digit ws+ digit`).
- `<` or `>` appears immediately after an ASCII digit. Real Redcode
  puts `<` and `>` at the *start* of an operand; the digit-prefix
  form is the structural marker for a comparison-in-expression
  chain.

**Category:** *Reference-implementation evaluator divergence, not a
dmars bug.* dmars is arguably more correct on both axes (rejects
concatenated literals; uses standard C precedence). Matching pmars
here would mean adopting pmars's quirks; cheaper and safer to filter
at the harness boundary for now.

**Defence:** When two evaluators diverge on an expression-soup input,
first check whether any real-warrior line could ever produce that
exact byte pattern. If not, a filter by structural marker is the
right fix — don't port the quirk into the production parser.

## 28. Long operator runs DoS pmars's eval_expr

**Where:** `fuzz/fuzz_targets/assemble_differential.rs`.

**What:** pmars's `eval_expr` is super-linear when the expression
contains a long contiguous run of arithmetic operator bytes
(`* + - / %`). A 59-byte input
`dJn\t2,\t9*--\t\t9*\t9*\t9*\t+-----\t\t9*\t9*9*...` —
whitespace-stripped to `9*--9*9*9*+-----9*9*9*99*9*9*9*92771` —
hangs pmars 30+ seconds while dmars parses it in microseconds. The
`+-----` run (6 consecutive ops) and several `*--`/`*-*` chains are
what push pmars past the libFuzzer 30 s limit.

**Exposed by:** `assemble_differential` exit 70 (libFuzzer timeout)
after 4.3M execs with the current filter set.

**Fix:** Skip any line (outside `;` comments) with 5+ consecutive
bytes from the arithmetic-operator set. Surveyed the real-warrior
corpus (`warriors/` + `warriors/corpus/n1LS/`): max consecutive
operator run is 2 (`--` as unary after binary). 4 leaves room for
pathological-but-conceivable hand-written expressions; 5+ is
fuzz-only.

**Category:** *Reference-implementation worst-case complexity as a
filter target.* Every previous timeout was one or two single-byte
repeat patterns (long digits, identifiers, `)`, underscores).
Operator runs are the same shape at a different alphabet, and the
fuzzer reliably finds the next unfiltered alphabet.

**Defence:** When capping "runs of bytes," consider each *semantic
class* the downstream parser treats specially, not just individual
characters. Arithmetic operators form one such class, and pmars's
eval_expr has a performance cliff on long runs of any member.

## 29. pmars bignum multiplication hangs on modest digit/factor chains

**Where:** `fuzz/fuzz_targets/assemble_differential.rs`.

**What:** pmars's `eval_expr` arithmetic is super-linear on
multiplication chains once either the factor values or chain length
exceeds a threshold. Measured with `dJn *N,+8`:

| input                        | pmars wall-time |
|------------------------------|-----------------|
| `999999*999999` (6+6 digits) | 28 ms           |
| `9999999*9999999` (7+7)      | 2.8 s           |
| `99999999*99999999` (8+8)    | > 5 s (hangs)   |
| `99999*99999*99999` (3×5)    | > 35 s (hangs)  |
| `9*9*9*…` (16 factors)       | libFuzzer timeout |

Single large numbers are fine (pmars never entered bignum-multiply
territory); two moderately-sized factors or three smaller ones are
enough to push past the 30 s libFuzzer timeout.

**Exposed by:** `assemble_differential` exit 70 on a 68-byte input
whose line 4 was `dJn\t*87777777*7777777777,+8` — one `*`
multiplication of an 8-digit and a 10-digit number.

**Fix:** Two filter changes.
1. Tighten the per-line digit-run cap from 12 to 7. Redcode values
   live in ≤ 5 digits (coresize 65535); 7 is a small safety margin
   that stays clear of the 2.8 s / 6 s cliff.
2. Add a per-line `*` count cap at 3 (block 4+). The real-warrior
   corpus maxes out at 3 `*` per non-comment line
   (`< time2*(-3), < 1+(delay*step*2)`). 4+ is the fuzz-synthesised
   multiplication chain.

**Category:** *Reference-implementation arithmetic backend is the
slow path.* Each of these tighter caps was previously looser because
the previous corpus had not yet exercised the bignum-multiply branch.
The fuzzer finds the next-cheapest route each time the bar moves.

**Defence:** When a reference implementation does "big number" or
"arbitrary precision" arithmetic on inputs that look like ordinary
numeric literals, the cost isn't visible from the source shape. Cap
both *length* and *frequency* of the pathological token class, and
reconfirm corpus compatibility after tightening.

## 30. Bare-label + same-name EQU emitted a ghost instruction

**Where:** `src/asm/preprocessor/expander.rs`.

**What:** A standalone-ident line followed by an EQU re-using the same
name — e.g.

```
d
d   EQU d1+00!+0+0==542,+8
...
dJn 8*976,+8
```

dmars emitted an extra leading instruction with opcode `"D"`: the
pre-pass had registered `d` as a macro, so line 1's standalone `d`
took the macro-instruction branch, and the EQU body
`d1+00!+0+0==542,+8` was expanded and pushed as an instruction —
opcode `d` (first alphabetic run), a/b values evaluated from what's
left of the body. pmars treats the same line as a pending label,
attaches it to the next real instruction, and silently ignores the
colliding EQU body.

Differential fuzzer crash: dmars 18 instructions, pmars 17.

**Fix:** Two narrow changes, both in `expander.rs`:

1. Only enter the macro-instruction path when the fully-expanded body
   begins with one of the 19 valid Redcode opcodes. `d equ d1+…`
   expands to `d1+…` whose first alphabetic run is `d` — not an
   opcode — so the ident stays as a pending label (new helper
   `expansion_starts_with_opcode`).

2. In `process_equ`, treat the two *pending-label* / *EQU* collision
   shapes the way pmars does: keep the label, discard the EQU
   silently (remove from `text_macros`). Previously bug #19 turned
   these into `LabelRedefinition` errors, which rejected inputs
   pmars accepts (the ghost-instruction case above would error
   instead of diverging, but error still mismatches pmars's
   emit-17-instructions behavior). The stricter rejection was
   over-corrective — bug #19's original test case
   (`d div 20,<2\nd equ 2667`) now resolves `d` to the label's
   address in both implementations, matching pmars.

**Category:** *Pre-pass registration of macros makes line-order
semantics invisible.* dmars collects every EQU upfront so forward
references in operand expressions resolve. The downside is that
standalone-ident-as-macro-instruction detection fires even when the
EQU comes *after* the ident in source order — which never happens in
pmars, because pmars's substitution is tied to the current token
stream.

**Defence:** When a step does global pre-registration, check every
downstream consumer of the pre-registered set for the assumption
"this is valid at every position in the source." Macro-instruction
expansion was one such consumer; the fix adds a body-shape check
(must start with a real opcode) to gate the optimistic branch.

## 31. Expression evaluator's skip_ws missed VT / FF

**Where:** `src/asm/preprocessor/evaluator.rs` — `skip_ws`.

**What:** The arith evaluator's `skip_ws` handled space and tab only,
not `\x0b` (VT) or `\x0c` (FF). Bug #12 previously aligned the
*lexer* with pmars's `isspace()` treatment — but the evaluator was
missed. When an EQU body containing a VT got substituted into an
operand and evaluated, dmars stopped parsing at the VT and returned
only the left half of the expression.

**Exposed by:** `assemble_differential` crash after 7.2M execs on a
23-byte input:

```
sNe    2/4d
d   EQU/!!3\x0b-1,5
```

`d` substitutes to `/!!3\x0b-1,5`, producing `2/4/!!3\x0b-1,5`. After
splitting on the comma, A-expr is `2/4/!!3\x0b-1`. pmars evaluates
that as `2/4/(!!3)-1 = 0/1-1 = -1`. dmars stopped at `\x0b`,
returned `2/4/!!3 = 0`. Diff: dmars `SNE $0,$5` vs pmars
`SNE $-1,$5`.

**Fix:** Extend `skip_ws` to include `\x0b` and `\x0c`. One-line
change matching the lexer's behavior.

**Category:** *Inconsistent whitespace definition across pipeline
stages.* The lexer's bug #12 fix widened the whitespace set but the
evaluator had its own narrower definition. A single grep for
`b' ' || b'\\t'` would have caught both call sites at once.

**Defence:** When fixing character-class definitions in a parser
pipeline, `git grep` every site with the same literal pattern and
update them together. Whitespace, identifier-continue, and
addressing-sigil sets all have the same failure mode: multiple
implementations drift apart silently.

## 32. `expansion_starts_with_opcode` missed the opcode/operand boundary

**Where:** `src/asm/preprocessor/expander.rs` — `expansion_starts_with_opcode`.

**What:** Bug #30's `expansion_starts_with_opcode` gated the
macro-instruction path on "does the expanded body start with a valid
opcode?" but only checked the leading alphabetic run. An EQU body
like `JMP8` (opcode-name immediately followed by a digit) passed —
the first alpha run is `JMP`, a valid opcode — and dmars emitted an
instruction. pmars requires whitespace (or `.` for a modifier)
between opcode and operand and emits nothing.

**Exposed by:** `assemble_differential` crash after 32M execs on a
30-byte input:

```
FOR 3
NOP	{8
ROF
J	EQU<FF>JMP8
J
```

The `J EQU JMP8` defines `J` as a macro whose body is `JMP8`.
Standalone `J` on the last line expands. dmars emitted
`JMP.B $8, $0` as a 4th instruction; pmars emitted only the 3 NOPs.

**Fix:** After parsing the leading alphabetic run as a candidate
opcode, require the next character to be whitespace, `.`, or
end-of-body. A digit or letter means the prefix happens to spell an
opcode but the full token is something else.

**Category:** *Partial-token validation.* The first half of the check
(is-opcode-a-valid-name?) was correct; the missing half
(is-there-a-valid-boundary-after-the-opcode?) let a superstring
through. Same shape as an earlier class of bugs where `is_prefix`
was used where `is_exact_token` was needed.

**Defence:** When validating that a substring is a "real" token, check
both the content and the boundary. For identifiers / keywords this
means looking at the byte before (for prefix start) and the byte
after (for suffix end), not just the content itself.

## 33. Drop VT / FF from the harness whitespace allowlist

**Where:** `fuzz/fuzz_targets/assemble_differential.rs`.

**What:** Bug #12 (lexer) and bug #31 (evaluator) both aligned dmars
with pmars's `isspace()` definition — VT (`\x0b`) and FF (`\x0c`)
count as whitespace. But pmars's *EQU-body parser* still rejects
them mid-token with `Improper placement of 'EQU'`. When that
rejection happens inside a FOR body, pmars bails out after the error
cap and dmars keeps iterating. The iteration count multiplies the
divergence.

**Exposed by:** `assemble_differential` crash after bug #32 fix landed
and corpus ingestion resumed. Input:

```
FOR 64
d	EQU	dJn.1,<VT>-0
d
~
ROF
```

dmars emitted 64 `DJN` instructions (one per iteration); pmars hit
the error cap at 1.

**Fix:** Drop `0x0b` and `0x0c` from the harness ASCII-allowlist. VT
and FF are only legitimately whitespace to pmars in positions the
rest of pmars's parser tolerates — which isn't all of them. Real
Redcode never uses these bytes, so removing them doesn't cost
anything. Unit tests for bugs #12 and #31 stay on dmars's side to
guard the lexer/evaluator against regression.

**Category:** *Reference implementation's character-class sets aren't
internally consistent.* pmars's lexer and pmars's EQU-body parser
have different notions of what counts as whitespace. Matching
pmars's *permissive* side (the lexer / isspace) is not sufficient
when pmars's *restrictive* side (the EQU parser) rejects the same
byte.

**Defence:** When two evaluators diverge on an input containing a
"whitespace" byte that pmars recognizes inconsistently, the right
call is usually to filter at the harness rather than teach dmars to
be inconsistent in the same way. `\t \n \r` covers every real-world
source.

## 34. Pending-label-alias-then-standalone wasn't expanding

**Where:** `src/asm/preprocessor/expander.rs` — macro-instruction check.

**What:** Bug #24's fix added `!self.bound_names.contains(&label)` as
a guard on the macro-instruction path, to avoid treating a standalone
ident as a macro-instruction when the ident was already bound to an
EQU alias. That was over-corrective once bug #32 landed: `SPL2`-style
pseudo-opcode bodies are now rejected by `expansion_starts_with_opcode`
(the digit after `SPL` fails the token-boundary check), so the
bound_names guard became both unnecessary and wrong.

Concrete divergence: for

```
J
J56
d   EQU  NOP 1
d
J
```

pmars emits two `NOP 1` instructions — one from `d` (EQU name), one
from `J` (pending label aliased to the body when the EQU flushed
pending labels). dmars emitted only the `d` expansion and treated the
standalone `J` as a duplicate label.

**Exposed by:** `assemble_differential` crash after bug #33 fix.
Dmars=1, pmars=2.

**Fix:** Drop the `!self.bound_names.contains(&label)` clause. Bug
#32's boundary check already rejects the pathological body shape
that bug #24 was originally working around; the bound_names guard
is no longer load-bearing.

Bug #24's regression seed still has dmars *erroring* on the
repeat-`n` pattern (the second iteration's `take_pending_labels`
sees `n` already in `bound_names` and returns `LabelRedefinition`).
That's a pre-existing asymmetric-rejection divergence (pmars emits
12 JMP; dmars emits `Err`). The differential harness skips inputs
where dmars errors, so this one stays in the "pmars-only accepts"
bucket without crashing.

**Category:** *A guard narrowed a real check into a false pattern
match.* Bug #24's `!bound_names.contains` was pattern-matching
"already seen this ident" but the real signal was "pattern-expanded
body doesn't look like an instruction." Bug #32 added the right
positive check; the negative guard is now redundant.

**Defence:** When multiple heuristics protect the same code path,
periodically check whether each one is still necessary. A
later-added positive check (is the expanded body a real instruction)
can subsume an earlier negative check (is the name already bound) —
and if it does, leaving the negative check in causes
false-negatives like this one.

## 35. Pre-pass EQU registration leaked forward-ref macros into sequential expansion

**Where:** `src/asm/preprocessor/expander.rs`.

**What:** dmars pre-registers every EQU body in `text_macros` upfront so
operand expressions can forward-reference labels they use. pmars is
*sequential*: its `trav2` only substitutes names already present in
`equtbl` when it encounters them. The pre-pass therefore produced a
ghost instruction whenever a standalone ident appeared *before* its
own EQU definition:

```
d
d   EQU  dJn 0,1
d
```

dmars's pre-pass put `d = "dJn 0,1"` into `text_macros` immediately,
so the first line's `d` took the macro-instruction branch and
emitted a `DJN`. pmars emits only one — from the *last* line, after
the EQU has actually been processed.

Bug #30 tried to patch this by removing `d` from `text_macros` when
the EQU shadowed a pending label. That suppressed the first-line
ghost but also suppressed the *third*-line expansion pmars performs,
so dmars went from "one too many" to "one too few".

**Exposed by:** `assemble_differential` crash after bug #34 fix:
dmars=2, pmars=1 on the crash artifact. Simpler repro above gave
dmars=0, pmars=1 once the shadow-removal of text_macros was in
place.

**Fix:** Track a separate `equs_defined_so_far: HashSet<String>` set
that the main pass populates as it actually processes each
`Block::Equ` (plus FOR-counter bindings and pending-label aliases
at EQU-flush time). The macro-instruction gate consults this set in
addition to `lookup_macro` — pre-pass registrations are visible to
operand evaluation but not to macro-instruction expansion until the
main pass has seen the definition.

Secondary changes:

- `take_pending_labels` now checks `equs_defined_so_far` instead of
  raw `text_macros.contains_key`. A pre-pass registration no longer
  looks like a pending-label collision (which was erroring out
  inputs pmars accepts, e.g. bug #19's `d DIV 20,<2 / d EQU 2667 /
  MOV d, 0`).
- `process_equ`'s `label_shadows_equ` branch stops removing `name`
  from `text_macros` — it just marks it sequentially defined. Bug
  #30's original case
  (`d / d EQU d1+00!+0+0==542,+8 / dJn 8*976,+8`) still agrees,
  because bug #32's opcode-boundary check rejects `d1+...` as a
  macro-instruction body on its own merits.

**Category:** *Cross-pass state isn't interchangeable even when it
shares a table.* Pre-pass-populated `text_macros` is "forward-ref
resolvable," main-pass-populated entries are "sequentially defined."
Those are different properties; conflating them loses the ordering
pmars relies on.

**Defence:** When a pipeline adds a convenience pre-pass that mirrors
a slower sequential pass, every downstream consumer has to know
which source the data came from. A second, append-only set tracking
"has the sequential pass reached this yet?" is the cheap way to
preserve the ordering signal.

## 36. Stray `!` (not prefix NOT, not `!=`) defaults pmars to 0

**Where:** `fuzz/fuzz_targets/assemble_differential.rs`.

**What:** pmars's expression parser silently accepts `!` in
positions other than prefix NOT or `!=` comparison, and its error
recovery sets the operand value to 0. dmars either rejects (bug
#11-style primary-adjacency check) or evaluates without the `!`.
Either way the two diverge.

Concrete crash after 51M+ execs: `d EQU dJn +0==0!,0\n d\n`
expanded to `DJN +0==0!, 0`. dmars evaluated `+0==0` = 1 and
ignored the trailing `!` → `DJN.B $1,$0`. pmars's recovery
defaulted the A value to 0 → `DJN.B $0,$0`.

**Fix:** Skip inputs where `!` appears not immediately before one of:
`=` (part of `!=`), a digit, an ident-start, `(`, `-`, `+`, or
another `!`. Real Redcode uses `!` only as prefix NOT or in `!=`;
every other position is fuzz-synthesised.

**Category:** *Reference implementation's error-recovery path is a
divergence source.* pmars's evaluator ignores "stray operator at
end/wrong position" and returns 0 rather than erroring. Dmars
either evaluates up to the error (wrong per pmars) or rejects
(different wrong per pmars). Filter the pathological shapes at the
harness; neither evaluator can match the other without adopting
pmars's silent-error-and-return-zero semantics.

**Defence:** When two expression evaluators both "accept"
unstructured operator positions but return different values, the
divergence is a function of error-recovery strategy, not semantic
intent. Filter by the structural marker (here, `!` in an odd
position) rather than porting the quirk into either side.

## 37. Drop CR from the harness whitespace allowlist

**Where:** `fuzz/fuzz_targets/assemble_differential.rs`.

**What:** Bare `\r` (CR) bytes inside a FOR body confused pmars's
ROF matcher and broke outer-FOR expansion, while dmars processed
the same input normally. Minimal crash:

```
FOR 8
spL	8
spL	 31
FOR 8
\r\rROF
rOF
```

pmars reported "Unclosed ROF" and emitted only 2 SPLs (one effective
iteration); dmars emitted 16 (2 per iteration × 8 iterations of the
outer FOR). Same shape as bug \#33's VT/FF-in-FOR case: a
"whitespace" byte that both sides recognize, but pmars's *structural*
parser (the ROF matcher this time) treats inconsistently.

**Exposed by:** `assemble_differential` crash after 17M execs.

**Fix:** Drop `\r` from the harness ASCII-allowlist. Real Redcode
sources use `\n` exclusively or `\r\n` line endings — the ASCII
ranges already allowed inside the harness cover printable ASCII, so
CRLF files would still pass if we wanted them, but no corpus input
relies on bare CR anywhere. `\t` and `\n` are the only in-band
whitespace characters left.

**Category:** *Pmars parser-state inconsistency across byte
classes.* pmars's lexer treats CR as ignorable whitespace, but its
directive parser (FOR/ROF matching) uses a different reader path
that gets confused by unexpected CR placement. The right fix is to
drop the byte from the fuzz harness rather than try to match pmars's
internal inconsistency.

**Defence:** For every "is this whitespace?" byte that multiple
pmars code paths inspect, confirm all of them agree before letting
the fuzzer exercise it in the structurally-significant positions
(directive bodies, FOR/ROF markers, etc.). When in doubt, filter at
the harness boundary.

## 38. `ROF` as prefix-match closes pmars's FOR; dmars needs an exact token

**Where:** `fuzz/fuzz_targets/assemble_differential.rs`.

**What:** pmars's `trav2` matches the `ROF` keyword as a prefix:
`ROFdJojjjjj` closes the currently-open FOR, and the rest of the
"identifier" is discarded. dmars's lexer tokenises
`ROFdJojjjjj` as one contiguous identifier and keeps the FOR open,
so the following lines fall inside the loop body and get emitted
per-iteration.

Minimal crash:

```
FOR 2
dAt	0
ROFdJojjjjj
```

pmars closes FOR after iter 1: N=1. dmars sees `ROFdJojjjjj` as a
non-ROF ident, continues the loop body to end of file, iterates
FOR 2 twice: N=2.

**Exposed by:** `assemble_differential` crash after bug \#37 fix.

**Fix:** Skip inputs where `ROF` is immediately followed by an
identifier-continue byte (letter / digit / `_`) with an
identifier-boundary before the `R`. Real Redcode writes `ROF` on
its own line with whitespace or comment after; no character class
attaches to it.

**Category:** *Reference-implementation tokenizer uses prefix
matching where the Rust port uses exact token boundaries.* Same
shape as bug #33 / #37 (byte classes pmars handles inconsistently):
pmars scans for the keyword anywhere, dmars expects a whole token.
Filter rather than adopt pmars's prefix-match semantics; the Rust
tokenizer is stricter, and matching pmars's looseness would break
real warriors that have identifiers happening to start with `ROF`.

**Defence:** When the reference implementation's keyword-detection
uses C-style prefix matching (`strncmp(buf, "ROF", 3)` without
checking the next byte), the fuzz harness has to filter the "ROF
followed by letters" shape explicitly. Grep pmars for every
`strncmp(..., N)` / `strncasecmp(..., N)` pattern where `N` is the
keyword length; each one is a potential trap.

## 39. Cap FOR counts at 100 — large iteration amplifies EQU-redefinition edge case

**Where:** `fuzz/fuzz_targets/assemble_differential.rs`.

**What:** pmars's EQU-redefinition-inside-FOR behaviour differs from
dmars's on a per-iteration basis: `d EQU NOP 1` inside a FOR body
makes pmars emit an extra NOP starting at iteration 2, because
pmars's trav2 expands the stale `d` alias to `NOP 1` before the EQU
re-registers. dmars sees the line consistently as an EQU definition
(no emission). The divergence is one instruction per iteration past
the first, so the total mismatch grows linearly with the iteration
count.

Example:

```
FOR 256
d   EQU  NOP 1
d
d
ROF
```

dmars: 256 × 2 = 512 NOPs.
pmars: 2 + 255 × 3 = 767 NOPs (extra emission from the iter-2+
"EQU re-definition" path).

Real-warrior corpus FOR max is 92; FOR 256 is fuzz-only territory
and amplifies every per-iteration corner case.

**Exposed by:** `assemble_differential` ORG mismatch (pmars returned
a corrupted-state `Symbolic` ORG after many prior fuzz inputs) — the
root cause was the N=512 vs N=767 divergence.

**Fix:** Cap FOR iteration counts at 100 in the harness. Small
inline FOR numbers still exercise every per-iteration shape without
letting a one-instruction-per-iter divergence grow into a crash.
Corpus passes (max is 92 < cap).

**Category:** *Iteration count × per-iteration corner case = crash
amplifier.* The underlying pmars behaviour (emit-then-redefine on
EQU inside FOR) is obscure but stable; clamping the iteration count
stops it from being a fuzz-discovery axis on its own.

**Defence:** When the fuzzer finds a "count × shape" amplifier, cap
the count at the largest real-world value in the corpus. Let the
shape remain exercised at realistic iteration counts; prevent the
count from becoming the fuzz target.

## 40. FOR header with `,` in count expression — pmars rejects, dmars expands

**Where:** `fuzz/fuzz_targets/assemble_differential.rs`.

**What:** Bug #39 capped each FOR count at 100. That wasn't enough
when the fuzzer combined three nested FORs whose counts all stayed
under the cap but multiplied into the thousands. The crash input

```
FOR 8,.Jd.zY
FOR 9,2,Y
FOR 84
d   EQU  dJn.kkkkkkk1,2
d~
ROF.5
ROF
ROF
```

has 8 × 9 × 84 = 6048 expansion iterations. pmars rejects each of
the first two FOR headers outright (the `,` in the count expression
isn't valid syntax) and emits one instruction; dmars treats the
malformed header as `FOR <count>` + garbage-after and expands all
three levels. The count product amplifies the "malformed FOR
header" divergence into a 6048-vs-1 blowup.

**Exposed by:** `assemble_differential` crash after bug #39 fix.

**Fix:** Extend the existing FOR-count-cap pass to also reject any
FOR header whose count expression contains `,`. Real Redcode FOR
counts are single arithmetic expressions with no commas.

**Category:** *Cap-per-item isn't enough when the fuzzer can nest
the items.* Each individual FOR count passed the bug #39 cap (8,
9, 84 all ≤ 100), but the product of three nested FORs blew up
the total expansion. Rejecting the malformed-header shape is the
narrower fix — no legitimate FOR header has a comma.

**Defence:** Per-item caps don't compose under nesting. When the
fuzzer finds a way to nest a capped pattern, either raise the per-
item cap into "real corpus never hits this individually" territory
or filter the pathological shape (here, the comma in the count
expression) that the multiply-amplifier depends on.

## 41. Oracle shim isn't hermetic — pmars state leaks between calls

**Where:** `src/oracle/pmars_shim.c` + `fuzz/fuzz_targets/assemble_differential.rs`.

**What:** pmars was written as a program, not a library. Its assembler
(`asm.c`) has a sprawl of file-scope statics — `noassert`, `symnum`,
`reftbl`, `symtbl`, `srctbl`, `sline[]`, `lline[]`, `errkeep`, the
`buf`/`buf2`/`token`/`outs` scratch buffers — on top of the globals
the shim already resets (`errorcode`, `warrior[]`, etc.). The C entry
point `assemble()` re-initialises *most* of these on each invocation,
but not all. The consequence: for a small fraction of inputs, pmars's
output depends on what it was just asked to assemble. Same input,
different sessions, different output.

The crash that exposed this was

```
FOR 8
FOR\t6+2
]
djn.CFFFC73,3.$+]n.zYCCFFNPPR\t62
]jn.zYCCFFNPP,.b
ROF
ROF
```

— inside the live fuzz process the oracle returned 1 instruction,
but a fresh process returned 64 (matching dmars exactly). No dmars
correctness bug. The oracle just isn't reproducible on this shape.

**Exposed by:** `assemble_differential` crashing with `dmars=64
pmars=1` during a long fuzz session; the same artifact replayed
through a freshly-spawned binary assembles identically on both
sides.

**Fix:** Add a *hermeticity gate* to the harness: call the oracle
twice in a row and skip the input if pmars disagrees with itself.
Self-divergence is by definition an oracle flake — it can never be
a dmars bug. This is cheap (one extra oracle call on an already-rare
comparison path), narrow (doesn't touch pmars internals), and
strictly more correct than "trust one oracle call". The underlying
pmars-state leak still exists, but the harness now refuses to fail
on inputs it can't reproduce.

**Category:** *Your oracle is also software, and software has bugs.*
Differential fuzzing implicitly assumes the oracle is a pure
function of its input. pmars's in-process shim isn't — and when the
oracle is flaky, every flake masquerades as a correctness bug in the
thing you're actually testing. The fix is either to make the oracle
hermetic (infeasible without patching pmars) or to detect flakes
and drop them, which is what the gate does.

**Defence:** Before acting on a differential-fuzz crash, ask "is
this reproducible in a clean process?" If not, the oracle is
lying — harden it before spending time on a phantom bug. For
long-lived oracle processes with global state, a cheap
double-invocation check catches the whole class.

## 42. Nested FOR product amplification past the per-FOR cap

**Where:** `fuzz/fuzz_targets/assemble_differential.rs`.

**What:** Bug \#39 capped each FOR count at 100 and bug \#40 rejected
FOR headers with commas in the count expression. Neither covers the
case where two (or more) nested FORs each stay under the per-item
cap but multiply. Crash input (74 bytes):

```
n
FOR 87
d	EQU
FOR 87
d	EQU	dJn	a	=+1,	0
d
ROF
	dJn	a	=+1,	0
d
ROF
d
```

Both counts are 87 (≤ 100), no commas in headers. Inside pmars the
malformed `d EQU` (empty body) followed by a real `d EQU dJn…` trips
an "append to undefined label" warning and the inner body never
emits cleanly, so pmars ends up with 87 instructions. dmars's more
tolerant EQU recovery expands the inner body on every outer iteration
→ 87 × 87 = 7569 core expansions, 7744 instructions total. Same axis
as bug \#40 (nested FOR amplification) without the comma tell.

**Exposed by:** `assemble_differential` crash after the hermeticity
gate (bug \#41) let the fuzzer keep running past transient pmars
state flakes.

**Fix:** Track nested FOR counts as a stack during the pre-pass.
Each `FOR N` token pushes N; each `ROF` pops. If the running product
of the stack exceeds 500, reject the input. Real-warrior corpus has
no nested FORs at all and max single-FOR count is 92, so the
practical ceiling well below 500 — the cap only fires on fuzz-only
amplifiers.

**Category:** *Bounding compounds under nesting.* Same root as bug
\#40 — per-item caps don't compose. Bug \#40 handled one shape
(comma-separated garbage in the count expression) that reliably
appears in fuzz-generated nested FORs. Bug \#42 handles the case
where the counts are "clean" but the product still explodes.

**Defence:** When bounding a pattern that can nest, bound the
compound aggregate (product, sum, max-depth as appropriate) rather
than assuming per-instance caps compose. For expansion-driven
constructs like FOR, track the nesting stack and bound the
combinatorial product.

## 43. Oracle shim dropped every pmars error message (only captured stdout)

**Where:** `src/oracle/pmars_shim.c`.

**What:** The shim redirects fd 1 (stdout) to the capture file so
the listing parser can read pmars's output, but pmars splits its
output across two streams: `disasm()` writes the load-file to
`stdout`, while `textout()` / `errprn()` write **errors and
warnings to `stderr`** (vendored `asm.c:659`, `asm.c:685`). A
stdout-only capture silently drops every diagnostic — the listing
parser sees a clean listing and reports zero errors, even when
pmars just printed four of them.

This had been masked for every input where pmars succeeded
cleanly. It bit the fuzzer when pmars errored under ASan but
emitted a partial listing anyway: the captured file had 1
DAT instruction, the error lines were on stderr (invisible to the
parser), so the harness thought "pmars produced 1 instruction, 0
errors — compare to dmars" and fired on a dmars=64 vs pmars=1
divergence that would have been a trivial skip if the errors had
been visible.

The crash input was a fuzz-generated nested FOR with a stray `]`
on its own line:

```
FOR 8
FOR\t6+2
]
djn.CFFFA73,3.$+]n.zYCCFFNPPR\t62
]jn.zYCCFFNPP,.b
ROF
ROF
```

pmars in the instrumented fuzz binary errored on lines 3 and 5
(`Unrecognized or improper placement of token: ']'`). An
uninstrumented probe of the same input produced 64 matching
instructions cleanly — a separate axis (pmars sanitizer-sensitive
behavior on ill-formed input) that the error-capture fix neutralises
either way, because under ASan the input now has visible errors.

**Exposed by:** `assemble_differential` kept crashing on
nested-FOR-with-stray-`]` shapes even after the bug \#41
hermeticity gate landed. Both gate calls agreed with each other
(oracle was deterministic in the fuzz process, just wrong) so the
gate did nothing.

**Fix:** Redirect both fd 1 and fd 2 to the capture file during
`pm_oracle_assemble_listing`, so the listing parser sees the full
interleaved transcript and picks up `Error in line N:` / `Warning
in line N:` lines regardless of which stream pmars wrote them to.
Also fixes `build.rs` to register `src/oracle/pmars_shim.c` with
`cargo:rerun-if-changed=` — it wasn't, so edits to the shim got
silently ignored on incremental builds (masking this fix's own
verification until a forced rebuild).

**Category:** *The oracle's I/O shape is part of the oracle, and
assumptions about it decay silently.* The shim treated pmars as a
stdout-only program, which was approximately true for the clean
inputs that initially validated the oracle, but not at all true
for the error paths that a differential fuzzer specifically needs
to filter on. The fuzz harness couldn't filter on errors because
the errors weren't there to filter.

**Defence:** When wrapping a CLI tool as an in-process library,
capture *both* standard streams from the first commit — not when
you eventually notice your error-based filters never fire. If
working from incremental-build output of a C shim, ensure the
build-system dependency graph reflects every file the shim
touches; otherwise verification runs will pick up stale binaries
and obscure both real and fake problems.

## 44. Bare identifier before `ROF` inside FOR body (filter; underlying dmars divergence not fixed)

**Status:** harness-level filter lands in
`fuzz/fuzz_targets/assemble_differential.rs`. The underlying dmars
expander divergence (described in "Fix direction" below) is
**unfixed** and left for later investigation. Regression seed at
`fuzz/regression/assemble/for-body-bare-identifier-emits-from-iter2`.

**Where:** `src/asm/preprocessor/expander.rs` — somewhere in the
pending-label / bare-identifier handling for FOR body expansion.

**What:** A line containing nothing but an identifier, placed inside
a FOR body, emits one extra instruction per iteration *starting
from the second iteration*. The emitted instruction is a ghost
copy of the most recent text-macro-expanded line above it,
regardless of whether that line's macro has any relationship to
the bare identifier.

Minimal reproducer:

```
FOR 3
d	EQU	dJn	0,1	<=1
d
j
ROF
```

Expected: 3 instructions (one per iteration, from `d` expansion;
`j` is a pending label that never binds to anything).

Actual: 5 instructions.

```
  0: src=3 DJN .B $0, $1   ← iter 1, d expansion
  1: src=3 DJN .B $0, $1   ← iter 2, d expansion
  2: src=4 DJN .B $0, $1   ← iter 2, j line (ghost of d's expansion)
  3: src=3 DJN .B $0, $1   ← iter 3, d expansion
  4: src=4 DJN .B $0, $1   ← iter 3, j line (ghost of d's expansion)
```

The count follows `2N - 1` for `FOR N` with body `d / j` — iter 1
is correct (1 instruction), iters 2..N emit 2 each. Any bare
identifier works (`j`, `xyz`, `qq` all behave the same); the name
`d` is special only because it re-expands the macro, giving `2N`.

None of the instructions carry a label even though `j` ought to
have bound as one on iter 1.

**Exposed by:** `assemble_differential` crash
`crash-b49a2b4ccb85d677ac4ff6935687b8f24ea1692c`. The full fuzz
input also had `U`, `d\tEQU`, and `A` lines as a prefix — those
produce a pmars error-recovery state where pmars emits 7
instructions while dmars emits 15 (same `2N - 1` formula,
N=8). Without the prefix, pmars errors out entirely
(`PmarsError(3)`) and the harness skips.

**Root cause:** `src/asm/preprocessor/expander.rs:process_equ`
line 469–479 — when a bare identifier `j` from the end of FOR
iteration 1 is left in `pending_labels`, iteration 2 begins with
`d EQU dJn 0,1 <=1`. `process_equ` takes the pending labels and
*aliases* each of them to the new EQU's body (the documented
Redcode behavior: `foo a b c EQU body` makes all four names
expand to `body`). That inserts `j` into `text_macros` as a macro
expanding to `dJn 0,1 <=1`. Iteration 2's third line `j` is now
a macro-as-instruction reference and emits a DJN. Repeats on
every subsequent iteration, giving `2N - 1` total instructions
for `FOR N` with body `d / j`.

The aliasing path is *correct* for linear Redcode; the question
is whether pending labels should cross FOR iteration boundaries
at all. pmars's own behavior in this corner is inconsistent (errors
without surrounding prefix lines, emits a different count with
them), so "match pmars" doesn't pin a direction. Proper fix
likely requires deciding on FOR-scope semantics for trailing
pending labels.

**Workaround (shipped):** Harness-level filter. Walk backward
from each `ROF` to the prior non-blank, non-comment line; if
that line's non-comment content is exactly one ASCII identifier,
reject the input. Narrow enough that real warriors (where labels
always attach to an instruction) aren't affected — checked
against the corpus.

**Category:** *Expander state across iterations.* FOR bodies get
re-executed N times but the expander's per-iteration state
(pending labels, etc.) needs careful draining between iterations.
Same shape of bug as \#35 (pre-pass EQU registration leaked
forward-ref macros into sequential expansion) — cross-iteration
state transport.

**Defence:** When a construct re-executes (FOR body, macro body
with internal state), write a snapshot-assertion test that
compares the expander's internal state at the *start* of each
iteration — any state that matters for emission semantics should
be reset. Bare identifier lines are a useful canary because they
exercise the pending-label path specifically.

## 45. FOR counter name reused as a label inside its own body

**Where:** `fuzz/fuzz_targets/assemble_differential.rs`.

**What:** When a FOR's counter label is the same name as a label or
EQU head *inside* the FOR body, dmars and pmars diverge:

* pmars emits a *redefinition warning* (`Ignored, redefinition of
  label 'X'`) for each conflicting line and **keeps the counter
  binding**. The redefining line doesn't take effect, and bare
  references to `X` continue to expand to the counter value.
* dmars processes the conflicting EQU normally, letting it **shadow
  the counter binding** and re-expand `X` as the new EQU body.

The crash input (57 bytes):

```
n


d	FOR 16
d	eQU	dJn	4!=n,2
d
d
d]
	dJn	4!=n,2
ROF
OzF
```

`d` is both the FOR counter (line 4) and then an EQU head (line 5)
with body `dJn 4!=n,2`, followed by three more `d`-starting lines.
Per iteration:
- pmars: all four `d`-starting body lines warn and do nothing; only
  the trailing literal `\tdJn\t4!=n,2` emits. Total = 16.
- dmars: the EQU on line 5 redefines `d` as a macro expanding to
  `dJn 4!=n,2`; lines 6/7/8 then each emit from that macro body,
  plus the literal line. Total = 4 * 16 = 64.

**Exposed by:** `assemble_differential` after the bug \#44 filter
stabilised the earlier pending-label class. Reproducible both in
the fuzz binary and in a fresh probe.

**Fix:** Harness filter — reject inputs where the FOR counter
identifier name appears as the first token of any line inside the
FOR body (respecting nested FOR/ROF depth). Counter names in real
warriors are always per-iteration-read-only; no legitimate Redcode
both binds a name via `label FOR count` *and* tries to redefine
that name in the body.

**Category:** *Same-name shadowing under pmars's
"redefinition ignored" rule.* pmars's redefinition-suppression is
shape-specific: the *first* binding wins and later lines warn but
produce no effect. dmars's EQU handling doesn't model that
precedence — the latest EQU wins. Matching pmars here would need
a "name already bound by enclosing FOR" gate in `process_equ` and
a tightening of the macro-instruction path so it doesn't pick up
the new binding inside the same FOR body. Left to later work.

**Defence:** When one construct *binds* a name (FOR counter, inner
EQU, outer EQU) and another tries to bind the same name within
the same scope, pmars's rule is "first-binding wins, later
bindings warn". Encoding that precedence in dmars would close
this divergence class. The harness filter kicks fuzz-only cases
out without introducing the full precedence logic.

## 46. Long `!`-chains in expressions evaluate differently in dmars vs pmars

**Where:** `fuzz/fuzz_targets/assemble_differential.rs`.

**What:** dmars's expression evaluator processes runs of `!`
(prefix NOT) compositionally — `!!x` = `x` (when `x` is 0 or 1),
each `!` flips. pmars's `eval_expr` collapses arbitrary `!`-chains
to its error-recovery default (0) once the chain becomes unusual.
The crash input `dJn 8d / d EQU,!!1!!!!!M` (22 bytes) produced

```
dmars: DJN.B $8, $1
pmars: DJN.B $8, $0
```

The mechanism: line 1's `8d` operand becomes `8,!!1!!!!!M` after
forward-EQU substitution of `d`. As a DJN A/B operand list the B
operand parses as `!!1!!!!!M` — five `!` followed by undefined
identifier `M`. dmars: `!!1` → 1, `!!!!!M` → `!M` (M=0) → 1. pmars:
defaults the whole thing to 0.

**Exposed by:** `assemble_differential` after the bug \#45 filter
landed. Reproducible across fresh probe runs (not an oracle flake).

**Fix:** Cap consecutive `!` chars outside comments at 2. Real
warrior corpus has zero non-comment `!!`-runs (the only matches
are `!!!!` inside comments like `;WE'VE BEEN ATTACKED!!!!!!!`).
Bug \#36 already rejects stray `!` not followed by an operand
start, so legitimate `!=` and single-`!` prefix NOT survive; this
just bounds the chain length where the two evaluators diverge.

**Category:** *pmars eval_expr error-recovery defaults to 0; dmars
evaluates the chain.* Same root as bugs \#28, \#29 where pmars's
super-linear / hang-prone evaluator paths produce different
results from dmars on adversarial operator runs. Each new operator
in the alphabet (`!`, `*`, `==`, `&&`) gets its own divergence
class until either the harness caps the chain or pmars's evaluator
gets fixed (vendored).

**Defence:** Whenever a divergence appears as a *value mismatch*
(same instruction count, different operand value), inspect for
operator-chain shapes — pmars's evaluator is the most reliable
source of "we agreed on the parse but disagreed on the value"
mismatches in this codebase. The fix is usually to bound the
chain shape rather than match pmars's recovery default, since
that default is not specified anywhere.

## What the fuzz loop revealed at scale

The four DoS findings (#2, #3, #5 — and in a sense #4, which is a DoS if
the attacker keeps sending tiny bare-CR inputs to force repeated panic
unwinding) formed a clean ladder: each fix exposed a finer-grained version
of the same underlying problem. *Per-FOR cap → cross-FOR multiplication →
total-iter cap.* The fuzzer punched through whichever specific assumption
the last fix left standing, every time.

A few second-order observations from running the loop over ~2 days:

- **Timeouts outnumber crashes, and matter more.** Panics surfaced in
  minutes; DoS timeouts took hours-to-days and exposed bigger structural
  gaps. The minimised adversarial inputs (`for 444…`, `52 × 8294`) look
  nothing like anything a human writing unit tests would reach for. This
  is the specific value of coverage-guided fuzzing that property testing
  doesn't replicate.

- **"Bound the obvious thing" is weaker than "bound the work".** The
  line-budget, per-FOR cap, and total-iter cap together are the load-bearing
  defence; the per-FOR count cap from #3 is almost redundant with the
  total-iter cap from #5. The general principle: when you have a choice
  between bounding an observable (output) and bounding the underlying
  resource (iterations/CPU), bound the resource.

- **Findings stopped roughly when the budget dominated all reachable
  paths.** After commit #6, the fuzzer ran for ~30 hours without finding
  anything new, at ~50M executions and with coverage plateaued at 2723
  edges. That's reasonable confidence that the attack surface on the
  assembler's raw-bytes interface is now bounded — *not* that the
  assembler is correct, which is a separate question.

- **libFuzzer itself has memory bugs you have to work around.** Its
  `InputInfo::UpdateFeatureFrequency` bookkeeping grew past the default
  2 GB cap around 1.3M executions, long before our binary did anything
  wrong. Bumping `-rss_limit_mb=4096` papered over it. Worth knowing:
  when a fuzzer "OOMs", check the stack trace before assuming it's your
  code.

## Next steps

The `assemble` fuzz target has plateaued on raw bytes. Directions worth
pursuing, ordered by expected yield:

1. **Differential fuzzing against pmars.** Generate a warrior, assemble
   with dmars and pmars, diff the `ListingOutput`. Any mismatch on a
   warrior both sides accept is a pmars-parity bug. Infrastructure already
   exists: `tests/oracle_compare.rs` runs this on named warriors, and
   `tests/common/mod.rs` has `run_pmars_listing` + `parse_listing` helpers
   to reuse.

   **Approach chosen:**
   - **Link pmars as a static library**, not subprocess — subprocess
     fork+exec caps throughput around 50-100 execs/sec on macOS;
     in-process brings that back into the hundreds/thousands. Built via a
     `cc`-crate `build.rs` over the `doc/pmars-0.9.4/` sources, with a
     small C shim that resets pmars's (extensive) global state between
     calls and exposes an `assemble_to_listing_text(src) -> buf` entry
     point.
   - **Lift the helpers into `pub mod oracle`** in the library, gated
     behind a cargo feature, so both `tests/` and the fuzz target share
     one implementation and one copy of the listing parser.
   - **No allow-list for known divergences.** The 13 remaining
     pmars-compat failures will be rediscovered; triage each finding
     against the known list manually. The alternative (pattern-matching
     allow-list) masks information we want.

   Known complexity risk on the static-lib path: pmars was not written
   as a library, and the global state surface is large (core image,
   symbol tables, counters, output buffers). Any missed reset produces
   state-leak bugs that look like parity divergences but aren't. Plan a
   dedicated sanity pass on the reset shim before wiring the fuzzer.

2. **A simulator-only fuzz target.** The sim has significant addressing-mode
   and modular-arithmetic surface that the current `assemble` target only
   reaches indirectly — any input has to pass the assembler first. A direct
   target that takes bytes as a core-image encoding and runs N ticks would
   exercise the execution engine without the assembler's normalisation
   getting in the way. Expect a new crop of panics/OOBs in the sim that
   aren't reachable from source.

3. **Structured fuzzing with `arbitrary`.** Right now most `assemble` execs
   die in the first few bytes (UTF-8 failure or parse failure). Derive
   `Arbitrary` for an AST-shaped type and let libFuzzer produce
   syntactically-plausible warriors. Pairs well with (1): differential
   fuzzing is much more productive when most generated inputs reach the
   assembler's interesting paths.

4. **Mutation testing with `cargo-mutants`.** Answers a complementary
   question: which lines of the assembler/sim can be broken without any
   test failing? Good for sizing the next wave of test effort.

Starting on (1) next.

## Lessons

Both buckets of bug (panic / slice-OOB in #1 and #4; work-budget gaps in
#2, #3, #5) fit a pattern: **LLM-authored code is optimised for the
legible happy path and under-defended against adversarial input.** The
fuzz harness is effective precisely because it attacks the assumptions
LLMs leave implicit ("of course `\r` is followed by `\n`"; "of course the
input won't have a million nested FORs"; "of course the other safety
check will catch this").

Concrete habits that catch this class of bug earlier:

- Treat `panic!` / `unreachable!` / `unwrap()` in parser paths as bugs by
  default; grep for them in review.
- Budget every unbounded loop at introduction time, not reactively. And
  bound the *resource* (work, iterations), not an observable proxy
  (output length) that adversarial inputs can route around.
- When code counts something in a collection it's iterating over, check
  the algorithmic complexity before merging.
- When bounding a resource that can be distributed across multiple call
  sites, the load-bearing check lives on an aggregate counter.
- Keep the fuzz corpus — adversarial inputs are expensive to rediscover.
  (Done: minimised artifacts now live under `fuzz/regression/assemble/`
  and are replayed by `just fuzz-regression`.)
