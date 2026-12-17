/* In-process driver for the vendored pmars assembler.
 *
 * pmars was written as a program, not a library: it uses printf() to
 * emit the listing, FILE* state for the input, extensive globals for
 * warrior tables and switches, and `exit()` to terminate. This shim
 * gives us a library-shaped entry point on top of that without
 * patching the vendored sources.
 *
 * Design:
 *   * Caller writes the Redcode source to a temp file and passes the
 *     path. Managing the temp files is trivial on the Rust side and
 *     keeps this shim free of allocator/FS ownership questions.
 *   * Caller passes a second path for captured stdout. We dup2() over
 *     fd 1 before running, flush, then restore. Using a file rather
 *     than a pipe/memstream avoids both (a) pipe-capacity deadlocks
 *     and (b) macOS's open_memstream wrinkles; performance overhead is
 *     a few hundred µs per call, which is dominated by pmars's own
 *     per-call work anyway.
 *   * Between calls we reset the globals that pmars-the-program would
 *     normally expect to be fresh. parse_param() rewrites most of the
 *     SWITCH_*  variables and `warriors`/`warrior[]`, so the reset
 *     here is deliberately narrow — only what parse_param leaves in
 *     its previous state.
 *   * init() and the listing-mode body() live in pmars.c, which we
 *     don't link in (it has main()). Both are short enough to inline
 *     here, keeping the shim TU self-contained.
 */

#define _POSIX_C_SOURCE 200809L

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <fcntl.h>
#include <setjmp.h>
#include <unistd.h>

#include "global.h"
#include "asm.h"

/* Forward declarations for pmars functions we call but that aren't in
 * global.h as extern. Signatures copied from the vendored sources. */
extern int parse_param(int argc, char **argv);
extern int assemble(char *fName, int aWarrior);
extern void disasm(mem_struct *bank, int len, ADDR_T offset);

/* pmars.c defines Exit() as a wrapper around the libc `exit()`. We
 * can't let that fire from a library call, so we provide our own
 * definition that longjmps back to the oracle entry instead. The
 * Rust FFI layer sees it as a pmars-level error (non-zero
 * errorcode). */
static jmp_buf pm_oracle_bail_env;
static int pm_oracle_bail_active = 0;

void Exit(int code)
{
    /* If Exit() fires outside an oracle call (shouldn't happen, but
     * be defensive), fall back to libc exit so we don't silently
     * continue in an undefined state. */
    if (!pm_oracle_bail_active) {
        exit(code);
    }
    errorcode = code ? code : -99; /* ensure non-zero */
    longjmp(pm_oracle_bail_env, 1);
}

/* Replicated from pmars.c — avoids pulling main() into this TU. */
static void pm_oracle_init(void)
{
    INITIALINST.opcode = (FIELD_T)DAT * 8 + (FIELD_T)mF;
    INITIALINST.A_mode = INITIALINST.B_mode = (FIELD_T)DIRECT;
    INITIALINST.A_value = INITIALINST.B_value = INITIALINST.debuginfo = 0;
    errorcode = SUCCESS;
    errorlevel = WARNING;
    errmsg[0] = '\0';
}

/* Listing-only body(): loops over all warriors, assembles each, prints
 * the listing. Mirrors pmars.c:183 for -A mode with SERVER defined.
 * Intentionally skips the simulator branch (we only care about
 * assembler output). */
static void pm_oracle_body_listing(void)
{
    int i;
    for (i = 0; i < warriors && errorcode == SUCCESS; i++) {
        if ((!assemble(warrior[i].fileName, i)) && (!SWITCH_b)) {
            disasm(warrior[i].instBank, warrior[i].instLen,
                   warrior[i].offset);
#ifdef PSPACE
            if (warrior[i].pSpaceIndex == PIN_APPEARED) {
                fprintf(stdout, "       PIN     %6ld\n",
                        warrior[i].pSpaceIDNumber);
            }
#endif
            fprintf(stdout, "       END\n");
        }
    }
}

/* Narrow reset of globals that survive between calls and would
 * otherwise leak state. parse_param() re-populates switches/warriors
 * so we don't need to zero them all — but it's cheap defence in depth.
 */
static void pm_oracle_reset(void)
{
    errorcode = SUCCESS;
    errorlevel = WARNING;
    errmsg[0] = '\0';
    warriors = 0;
    memset(warrior, 0, sizeof(warrior));
}

/* Public entry point.
 *
 * Assembles the warrior at `input_path` via pmars in `-A -r 2` mode
 * (ICWS'94 with current assembler output), capturing combined stdout
 * to `output_path`. Returns pmars's `errorcode` global (0 on success,
 * non-zero on pmars-level assembler error). A negative return
 * indicates an I/O-level failure inside the shim itself. */
int pm_oracle_assemble_listing(const char *input_path,
                               const char *output_path)
{
    /* pmars splits its output across two streams: disasm() writes the
     * load-file listing to stdout (via fprintf(stdout, ...)), while
     * textout()/errprn() write error and warning messages to stderr
     * (via fprintf(stderr, ...)). A stdout-only capture would lose
     * every error diagnostic, which is exactly the "pmars silently
     * errored" path the differential fuzzer needs to filter on.
     * Redirect both streams into the same capture file so the listing
     * parser sees a single interleaved transcript. */
    int saved_stdout = dup(1);
    if (saved_stdout < 0) {
        return -1;
    }
    int saved_stderr = dup(2);
    if (saved_stderr < 0) {
        close(saved_stdout);
        return -1;
    }

    int out_fd = open(output_path, O_RDWR | O_CREAT | O_TRUNC, 0600);
    if (out_fd < 0) {
        close(saved_stdout);
        close(saved_stderr);
        return -2;
    }

    if (dup2(out_fd, 1) < 0 || dup2(out_fd, 2) < 0) {
        close(out_fd);
        close(saved_stdout);
        close(saved_stderr);
        return -3;
    }
    close(out_fd);

    pm_oracle_reset();

    /* parse_param expects a pmars-style argv: program name, flags,
     * and one trailing filename per warrior. -A asks for assembler
     * listing only; -r 2 reserves room for two warriors (the rounds
     * count is immaterial in -A mode but parse_param validates the
     * flag combination). */
    char *argv[] = {
        (char *)"pmars",
        (char *)"-A",
        (char *)"-r",
        (char *)"2",
        (char *)input_path,
        NULL
    };
    int argc = 5;

    /* Install a bail-out landing pad so pmars's Exit() can unwind to
     * the oracle boundary without terminating the process. Anything
     * pmars wrote before bailing is still in the capture file, which
     * is what diagnostics want. */
    pm_oracle_bail_active = 1;
    if (setjmp(pm_oracle_bail_env) == 0) {
        int rc = parse_param(argc, argv);
        if (rc == SUCCESS) {
            pm_oracle_init();
            pm_oracle_body_listing();
        }
    }
    pm_oracle_bail_active = 0;

    fflush(stdout);
    fflush(stderr);
    dup2(saved_stdout, 1);
    dup2(saved_stderr, 2);
    close(saved_stdout);
    close(saved_stderr);

    return errorcode;
}
