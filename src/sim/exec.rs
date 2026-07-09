//! One-cycle execution of a single process. The simulator drives this
//! per warrior in round-robin order; here we just consume one PC.
//!
//! Layout of an executed instruction (mirrors pmars `simulate1`):
//!
//!   1. Pop PC from current warrior's queue (caller did this).
//!   2. Snapshot `IR = core[PC]`.
//!   3. Evaluate A-operand: resolves to `(addrA, a_field, b_field)`. Mutates
//!      core if the mode is pre-decrement or post-increment.
//!   4. Evaluate B-operand: same but for the B side.
//!   5. Dispatch on `(op, modifier)` and either write back to core / queue
//!      next PC(s) on the current warrior / kill the current process.
//!
//! Field convention follows ICWS'94 / pmars:
//!   - `.A`  source = A-field of A-operand,  dest = A-field of B-operand
//!   - `.B`  source = B-field of A-operand,  dest = B-field of B-operand
//!   - `.AB` source = A-field of A-operand,  dest = B-field of B-operand
//!   - `.BA` source = B-field of A-operand,  dest = A-field of B-operand
//!   - `.F`  source = (A,B) of A-operand,    dest = (A,B) of B-operand
//!   - `.X`  source = (B,A) of A-operand,    dest = (A,B) of B-operand
//!   - `.I`  whole-cell copy (MOV only); arithmetic treats it as `.F`

use crate::sim::cell::{Cell, Field, Mode, Modifier, Op};
use crate::sim::core::Core;
use crate::sim::pspace::PSpaceView;
use crate::sim::warrior::Warrior;

/// Outcome of a single cycle for the executing process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepOutcome {
    /// Process queued the next PC (or split). Warrior remains alive.
    Continue,
    /// Process hit a DAT (or other terminating condition). Warrior may
    /// still have other processes — caller checks `warrior.is_alive()`.
    Died,
}

/// Resolved operand: where it points, and the captured A/B fields of that
/// cell (snapshotted *after* any pre-decrement, *before* any
/// post-increment — matching pmars).
#[derive(Debug, Clone, Copy)]
struct Operand {
    addr: u32,
    a_field: u32,
    b_field: u32,
}

/// Evaluate one operand, applying any pre-decrement / post-increment side
/// effects to the *base* cell (the cell at `pc + value`).
///
/// `limit` is the read/write limit window (`-R`/`-W`). When equal to
/// `cs`, the fold is a no-op and `fold()` collapses to plain `add_mod`.
/// Smaller limits restrict the accessible range to `[pc - limit/2,
/// pc + limit/2]` modulo core size (pmars's `foldr`/`foldw`, sim.c:221).
// `inline(always)`: called twice per executed instruction with seven
// arguments and a 12-byte struct return; too big for LLVM's default
// inlining threshold but hot enough that keeping it out-of-line costs
// ~13% of round time (operand spills + missed const-prop into `step`).
#[inline(always)]
fn eval_operand(
    core: &mut Core,
    pc: u32,
    mode: Mode,
    value: u32,
    ir_a: u32,
    ir_b: u32,
    limit: u32,
) -> Operand {
    let cs = core.size() as u32;
    match mode {
        // Immediate: the operand IS the instruction's own A/B fields, and
        // writes go back to the executing instruction itself.
        Mode::Immediate => Operand {
            addr: pc,
            a_field: ir_a,
            b_field: ir_b,
        },
        Mode::Direct => {
            let addr = fold(pc, value, cs, limit);
            let cell = core.get(addr);
            Operand {
                addr,
                a_field: cell.a(),
                b_field: cell.b(),
            }
        }
        Mode::BIndirect
        | Mode::BPredecrement
        | Mode::BPostincrement
        | Mode::AIndirect
        | Mode::APredecrement
        | Mode::APostincrement => {
            let base_addr = fold(pc, value, cs, limit);
            let mut base = core.get(base_addr);
            let use_a_field = matches!(
                mode,
                Mode::AIndirect | Mode::APredecrement | Mode::APostincrement
            );

            let mut offset = if use_a_field { base.a() } else { base.b() };

            // Predecrement: do the decrement *before* using the offset.
            if matches!(mode, Mode::BPredecrement | Mode::APredecrement) {
                offset = if offset == 0 { cs - 1 } else { offset - 1 };
                if use_a_field {
                    base.set_a(offset);
                } else {
                    base.set_b(offset);
                }
                core.set(base_addr, base);
            }

            let addr = fold(base_addr, offset, cs, limit);
            let final_cell = core.get(addr);
            let a_field = final_cell.a();
            let b_field = final_cell.b();

            // Postincrement: bump *after* the read.
            if matches!(mode, Mode::BPostincrement | Mode::APostincrement) {
                let new = if offset + 1 == cs { 0 } else { offset + 1 };
                if use_a_field {
                    base.set_a(new);
                } else {
                    base.set_b(new);
                }
                core.set(base_addr, base);
            }

            Operand {
                addr,
                a_field,
                b_field,
            }
        }
    }
}

#[inline]
fn add_mod(a: u32, b: u32, cs: u32) -> u32 {
    // Both operands are in [0, cs), so the sum is in [0, 2*cs). One
    // subtraction suffices.
    let s = a + b;
    if s >= cs { s - cs } else { s }
}

/// Fold `(pc + offset) mod cs` through a read/write limit window,
/// matching pmars's `foldr`/`foldw` in sim.c:221. When `limit == cs`
/// this is equivalent to `add_mod(pc, offset, cs)`, and the branch on
/// that common case lets the fast path avoid the division.
///
/// Behaviour for `limit < cs`: the relative offset `(a - pc) mod cs`
/// is first reduced mod `limit`, then re-signed so results in the
/// upper half of `[0, limit)` become "negative" (wrapping back through
/// the core). Final address = `(pc + relative) mod cs`.
#[inline]
fn fold(pc: u32, offset: u32, cs: u32, limit: u32) -> u32 {
    if limit == cs {
        return add_mod(pc, offset, cs);
    }
    // offset is already in [0, cs). Reduce mod limit.
    let mut rel = offset % limit;
    if rel > limit / 2 {
        // Upper half of [0, limit) represents negative offsets; shift
        // into the "negative" wrap by adding (cs - limit).
        rel += cs - limit;
    }
    add_mod(pc, rel, cs)
}

#[inline]
fn sub_mod(a: u32, b: u32, cs: u32) -> u32 {
    // Both operands are in [0, cs), so a + (cs - b) is in [0, 2*cs).
    let s = a + (cs - b);
    if s >= cs { s - cs } else { s }
}

/// Execute one cycle for the given warrior, consuming `pc`.
///
/// `pspace_cells` is the warrior's (possibly PIN-shared) cell slice
/// from `PSpaceStore::cells_mut`; the warrior's own `last_result`
/// lives on `warrior` itself. We reborrow both into a `PSpaceView`
/// only for LDP/STP so the common opcode paths skip the wrapper.
///
/// `limit` is the R/W-limit window (pmars `-R`/`-W`). Default = core
/// size, which makes `fold()` a no-op and preserves the unrestricted
/// addressing model. Smaller values restrict operand addresses to a
/// `±limit/2` window around `pc` (sim.c:221).
/// Packed `Cell::modes` values for the two dominant mode pairs — the
/// keys of `step`'s operand fast path.
const MODES_DIRECT_DIRECT: u8 = ((Mode::Direct as u8) << 4) | (Mode::Direct as u8);
const MODES_IMM_DIRECT: u8 = ((Mode::Immediate as u8) << 4) | (Mode::Direct as u8);

/// Direct-mode operand: resolve `pc + value` and capture the cell's
/// fields. The `$` arm of `eval_operand`, extracted for the fast path.
#[inline(always)]
fn direct_operand(core: &Core, pc: u32, value: u32, cs: u32, limit: u32) -> Operand {
    let addr = fold(pc, value, cs, limit);
    let cell = core.get(addr);
    Operand {
        addr,
        a_field: cell.a(),
        b_field: cell.b(),
    }
}

pub fn step(
    core: &mut Core,
    warrior: &mut Warrior,
    pspace_cells: &mut [u32],
    pc: u32,
    limit: u32,
) -> StepOutcome {
    let cs = core.size() as u32;
    let ir = core.get(pc);
    // Operand fast path: dispatch once on the packed modes byte for
    // the two pairs that dominate executed instructions — `$,$`
    // (which the initial-core `DAT.F $0, $0` fill also hits, so every
    // bombed or empty cell executes through it) and `#,$`. Both are
    // side-effect-free, so skipping the generic per-mode dispatch is
    // purely a code-shape win: one compare instead of two dependent
    // 8-way matches.
    let (a_op, b_op) = match ir.modes() {
        MODES_DIRECT_DIRECT => (
            direct_operand(core, pc, ir.a(), cs, limit),
            direct_operand(core, pc, ir.b(), cs, limit),
        ),
        MODES_IMM_DIRECT => (
            Operand {
                addr: pc,
                a_field: ir.a(),
                b_field: ir.b(),
            },
            direct_operand(core, pc, ir.b(), cs, limit),
        ),
        _ => {
            // A-operand first: its pre/post side effects must land
            // before the B-operand reads the core.
            let a = eval_operand(core, pc, ir.a_mode(), ir.a(), ir.a(), ir.b(), limit);
            let b = eval_operand(core, pc, ir.b_mode(), ir.b(), ir.a(), ir.b(), limit);
            (a, b)
        }
    };

    let op = ir.op();
    let modifier = ir.modifier();
    let next_pc = add_mod(pc, 1, cs);

    match op {
        Op::Dat => StepOutcome::Died,

        Op::Mov => {
            exec_mov(core, modifier, &a_op, &b_op);
            warrior.push(next_pc);
            StepOutcome::Continue
        }

        Op::Add => {
            let f = |s: u32, d: u32| add_mod(d, s, cs);
            apply_field_ops(core, modifier, &a_op, &b_op, f);
            warrior.push(next_pc);
            StepOutcome::Continue
        }
        Op::Sub => {
            let f = |s: u32, d: u32| sub_mod(d, s, cs);
            apply_field_ops(core, modifier, &a_op, &b_op, f);
            warrior.push(next_pc);
            StepOutcome::Continue
        }
        Op::Mul => {
            let f = |s: u32, d: u32| ((s as u64 * d as u64) % cs as u64) as u32;
            apply_field_ops(core, modifier, &a_op, &b_op, f);
            warrior.push(next_pc);
            StepOutcome::Continue
        }
        Op::Div => {
            if apply_div_or_mod(core, modifier, &a_op, &b_op, |s, d| d / s) {
                warrior.push(next_pc);
                StepOutcome::Continue
            } else {
                StepOutcome::Died
            }
        }
        Op::Mod => {
            if apply_div_or_mod(core, modifier, &a_op, &b_op, |s, d| d % s) {
                warrior.push(next_pc);
                StepOutcome::Continue
            } else {
                StepOutcome::Died
            }
        }

        Op::Jmp => {
            warrior.push(a_op.addr);
            StepOutcome::Continue
        }
        Op::Jmz => {
            // Jump if every tested field of B-operand is zero. Which
            // field(s) the modifier tests: .A/.BA → A, .B/.AB → B,
            // .F/.X/.I → both.
            let take = match modifier {
                Modifier::A | Modifier::BA => b_op.a_field == 0,
                Modifier::B | Modifier::AB => b_op.b_field == 0,
                Modifier::F | Modifier::X | Modifier::I => b_op.a_field == 0 && b_op.b_field == 0,
            };
            warrior.push(if take { a_op.addr } else { next_pc });
            StepOutcome::Continue
        }
        Op::Jmn => {
            // Jump if any tested field of B-operand is non-zero.
            let take = match modifier {
                Modifier::A | Modifier::BA => b_op.a_field != 0,
                Modifier::B | Modifier::AB => b_op.b_field != 0,
                Modifier::F | Modifier::X | Modifier::I => b_op.a_field != 0 || b_op.b_field != 0,
            };
            warrior.push(if take { a_op.addr } else { next_pc });
            StepOutcome::Continue
        }
        Op::Djn => {
            // Decrement each tested field of the cell at b_op.addr.
            // Jump if any post-decrement value is non-zero (matches
            // pmars's `if (... == 1) break` convention: pre-dec == 1
            // ⟺ post-dec == 0).
            let dec = |v: u32| if v == 0 { cs - 1 } else { v - 1 };
            let mut c = core.get(b_op.addr);
            let any_nonzero = match modifier {
                Modifier::A | Modifier::BA => {
                    c.set_a(dec(c.a()));
                    c.a() != 0
                }
                Modifier::B | Modifier::AB => {
                    c.set_b(dec(c.b()));
                    c.b() != 0
                }
                Modifier::F | Modifier::X | Modifier::I => {
                    c.set_a(dec(c.a()));
                    c.set_b(dec(c.b()));
                    c.a() != 0 || c.b() != 0
                }
            };
            core.set(b_op.addr, c);
            warrior.push(if any_nonzero { a_op.addr } else { next_pc });
            StepOutcome::Continue
        }

        Op::Cmp | Op::Seq => {
            let equal = compare_eq(core, modifier, &a_op, &b_op);
            warrior.push(if equal {
                add_mod(next_pc, 1, cs)
            } else {
                next_pc
            });
            StepOutcome::Continue
        }
        Op::Sne => {
            let equal = compare_eq(core, modifier, &a_op, &b_op);
            warrior.push(if !equal {
                add_mod(next_pc, 1, cs)
            } else {
                next_pc
            });
            StepOutcome::Continue
        }
        Op::Slt => {
            let lt = compare_lt(modifier, &a_op, &b_op);
            warrior.push(if lt { add_mod(next_pc, 1, cs) } else { next_pc });
            StepOutcome::Continue
        }

        Op::Spl => {
            // Always queue the continuing process; queue the new process at
            // a_op.addr only if there's room. Order matches pmars:
            // (pc+1 first, then a_op.addr).
            warrior.push(next_pc);
            warrior.push(a_op.addr);
            StepOutcome::Continue
        }

        Op::Nop => {
            warrior.push(next_pc);
            StepOutcome::Continue
        }

        Op::Ldp => {
            // Build the view just for LDP so the borrow of
            // `warrior.last_result` doesn't block warrior.push() below.
            {
                let mut view = PSpaceView::new(pspace_cells, &mut warrior.last_result);
                exec_ldp(core, &mut view, modifier, ir, &a_op, &b_op);
            }
            warrior.push(next_pc);
            StepOutcome::Continue
        }
        Op::Stp => {
            {
                let mut view = PSpaceView::new(pspace_cells, &mut warrior.last_result);
                exec_stp(&mut view, modifier, ir, &a_op, &b_op);
            }
            warrior.push(next_pc);
            StepOutcome::Continue
        }
    }
}

/// LDP: load from pspace[index] into a field of the B-operand cell.
/// Mirrors pmars sim.c:1307-1332 exactly. Key quirk: modifiers with
/// source B (.B/.F/.X/.I and .BA) read the *raw* instruction A-field
/// (`ir.a`) as the pspace index, bypassing operand evaluation — so
/// predecrement/postincrement side-effects on A don't change which
/// pspace cell is read. Modifier .A and .AB read from the *resolved*
/// A-operand's A-field.
fn exec_ldp(
    core: &mut Core,
    pspace: &mut PSpaceView<'_>,
    modifier: Modifier,
    ir: Cell,
    a: &Operand,
    b: &Operand,
) {
    let (index, dest_field) = match modifier {
        Modifier::A => (a.a_field, Field::A),
        Modifier::B | Modifier::F | Modifier::X | Modifier::I => (ir.a(), Field::B),
        Modifier::AB => (a.a_field, Field::B),
        Modifier::BA => (ir.a(), Field::A),
    };
    let mut dest = core.get(b.addr);
    dest_field.set_in_cell(&mut dest, pspace.read(index));
    core.set(b.addr, dest);
}

/// STP: store into pspace[index]. Matches pmars sim.c:1334-1355. As
/// with LDP, modifiers with source B use the raw IR values for both
/// the pspace index and the stored value; modifier .A and .AB source
/// from resolved A-operand / B-operand A-fields.
fn exec_stp(pspace: &mut PSpaceView<'_>, modifier: Modifier, ir: Cell, a: &Operand, b: &Operand) {
    let (index, value) = match modifier {
        Modifier::A => (b.a_field, a.a_field),
        Modifier::B | Modifier::F | Modifier::X | Modifier::I => (ir.b(), ir.a()),
        Modifier::AB => (ir.b(), a.a_field),
        Modifier::BA => (b.a_field, ir.a()),
    };
    pspace.write(index, value);
}

// `inline(always)`: MOV is the most common opcode in real warriors and
// LLVM leaves this out-of-line by default; inlining it into `step`'s
// dispatch is worth a measured 2-3% of round time.
#[inline(always)]
fn exec_mov(core: &mut Core, modifier: Modifier, a: &Operand, b: &Operand) {
    if modifier == Modifier::I {
        // Whole-cell copy with a quirk: pmars copies opcode/modes from
        // the *current* state of the source cell, but the A/B fields
        // use the *captured* values from operand evaluation (i.e.
        // pre-postincrement). Matters when the A operand was a
        // postincrement that mutated the source cell itself. See pmars
        // sim.c ~line 1357.
        let src = core.get(a.addr);
        core.set(b.addr, src.with_fields(a.a_field, a.b_field));
        return;
    }
    apply_field_ops(core, modifier, a, b, |s, _| s);
}

/// For each field-op that the modifier specifies, write
/// `f(a_field_of_a_operand, b_field_of_b_operand)` into the
/// destination field. Drives MOV (non-I) and the arithmetic family.
///
/// The per-modifier arms are spelled out (rather than iterating a
/// `field_ops()`-style table) so that each is straight-line code: the
/// table walk was a data-dependent loop with per-element field
/// decoding, executed for every arithmetic instruction. With
/// `inline(always)` the `match` merges into the caller's dispatch and
/// LLVM compiles the (op, modifier) space into jump tables of
/// specialized bodies. The `(src_a, src_b, dst)` triples mirror the
/// ICWS'94 modifier table in the module docs above.
#[inline(always)]
fn apply_field_ops<F>(core: &mut Core, modifier: Modifier, a: &Operand, b: &Operand, f: F)
where
    F: Fn(u32, u32) -> u32,
{
    let mut dest = core.get(b.addr);
    match modifier {
        Modifier::A => dest.set_a(f(a.a_field, b.a_field)),
        Modifier::B => dest.set_b(f(a.b_field, b.b_field)),
        Modifier::AB => dest.set_b(f(a.a_field, b.b_field)),
        Modifier::BA => dest.set_a(f(a.b_field, b.a_field)),
        Modifier::F | Modifier::I => {
            dest.set_a(f(a.a_field, b.a_field));
            dest.set_b(f(a.b_field, b.b_field));
        }
        Modifier::X => {
            dest.set_b(f(a.a_field, b.b_field));
            dest.set_a(f(a.b_field, b.a_field));
        }
    }
    core.set(b.addr, dest);
}

/// DIV/MOD variant: same shape as `apply_field_ops`, but skip the write
/// (and mark warrior as not surviving) when the divisor is zero. Per
/// pmars: surviving fields are still written even when the other side
/// divides by zero.
#[inline(always)]
fn apply_div_or_mod<F>(core: &mut Core, modifier: Modifier, a: &Operand, b: &Operand, f: F) -> bool
where
    F: Fn(u32, u32) -> u32,
{
    let dest = core.get(b.addr);
    let (mut da, mut db) = (dest.a(), dest.b());
    let mut survived = true;
    {
        let mut field = |divisor: u32, cur: u32, dst: &mut u32| {
            if divisor == 0 {
                survived = false;
            } else {
                *dst = f(divisor, cur);
            }
        };
        match modifier {
            Modifier::A => field(a.a_field, b.a_field, &mut da),
            Modifier::B => field(a.b_field, b.b_field, &mut db),
            Modifier::AB => field(a.a_field, b.b_field, &mut db),
            Modifier::BA => field(a.b_field, b.a_field, &mut da),
            Modifier::F | Modifier::I => {
                field(a.a_field, b.a_field, &mut da);
                field(a.b_field, b.b_field, &mut db);
            }
            Modifier::X => {
                field(a.a_field, b.b_field, &mut db);
                field(a.b_field, b.a_field, &mut da);
            }
        }
    }
    core.set(b.addr, dest.with_fields(da, db));
    survived
}

#[inline(always)]
fn compare_eq(core: &Core, modifier: Modifier, a: &Operand, b: &Operand) -> bool {
    match modifier {
        // Whole-cell compare against current state. Re-read both;
        // operand evaluation may have mutated either.
        Modifier::I => core.get(a.addr) == core.get(b.addr),
        Modifier::A => a.a_field == b.a_field,
        Modifier::B => a.b_field == b.b_field,
        Modifier::AB => a.a_field == b.b_field,
        Modifier::BA => a.b_field == b.a_field,
        Modifier::F => a.a_field == b.a_field && a.b_field == b.b_field,
        Modifier::X => a.a_field == b.b_field && a.b_field == b.a_field,
    }
}

#[inline(always)]
fn compare_lt(modifier: Modifier, a: &Operand, b: &Operand) -> bool {
    match modifier {
        Modifier::A => a.a_field < b.a_field,
        Modifier::B => a.b_field < b.b_field,
        Modifier::AB => a.a_field < b.b_field,
        Modifier::BA => a.b_field < b.a_field,
        // SLT.I has no whole-cell meaning; ICWS'94 (and pmars) treat
        // it as .F.
        Modifier::F | Modifier::I => a.a_field < b.a_field && a.b_field < b.b_field,
        Modifier::X => a.a_field < b.b_field && a.b_field < b.a_field,
    }
}

/// Format a cell as a single line of disassembly, matching pmars's
/// `disasm.c` widths closely enough that diffs are readable.
pub fn disassemble(cell: Cell) -> String {
    format!(
        "{}.{:<2} {}{:<6} {}{:<6}",
        cell.op().name(),
        cell.modifier().name(),
        cell.a_mode().glyph(),
        cell.a(),
        cell.b_mode().glyph(),
        cell.b()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asm::assemble;
    use crate::sim::core::Core;
    use crate::sim::pspace::PSpaceStore;
    use crate::sim::warrior::Warrior;

    fn one_warrior(source: &str, core_size: usize) -> (Core, Warrior, PSpaceStore) {
        let listing = assemble(source).unwrap();
        let mut core = Core::new(core_size);
        let loaded = core.load(&listing, 0, 100).unwrap();
        let mut store = PSpaceStore::new((core_size / 16).max(1), core_size as u32);
        let (_, slot) = store.add_warrior(None);
        let warrior = Warrior::new(0, None, loaded, 64, slot, store.initial_last_result());
        (core, warrior, store)
    }

    fn run_to_death(
        core: &mut Core,
        warrior: &mut Warrior,
        pspace: &mut PSpaceStore,
        max_cycles: u64,
    ) -> u64 {
        for cycle in 0..max_cycles {
            let pc = warrior.pop().unwrap();
            let cells = pspace.cells_mut(warrior.pspace_slot);
            let cs = core.size() as u32;
            if step(core, warrior, cells, pc, cs) == StepOutcome::Died && !warrior.is_alive() {
                return cycle + 1;
            }
        }
        max_cycles
    }

    #[test]
    fn dat_dies_immediately() {
        let (mut core, mut warrior, mut pspace) = one_warrior("DAT.F #0, #0\nEND\n", 8000);
        let pc = warrior.pop().unwrap();
        assert_eq!(
            {
                let cs = core.size() as u32;
                let cells = pspace.cells_mut(warrior.pspace_slot);
                step(&mut core, &mut warrior, cells, pc, cs)
            },
            StepOutcome::Died
        );
        assert!(!warrior.is_alive());
    }

    #[test]
    fn imp_runs_forever_and_writes_self_forward() {
        let (mut core, mut warrior, mut pspace) = one_warrior("MOV.I $0, $1\nEND\n", 8);
        for cycle in 0..16 {
            let pc = warrior.pop().unwrap();
            let outcome = {
                let cs = core.size() as u32;
                let cells = pspace.cells_mut(warrior.pspace_slot);
                step(&mut core, &mut warrior, cells, pc, cs)
            };
            assert_eq!(outcome, StepOutcome::Continue, "cycle {cycle}");
            // After the move, the next cell should also be a MOV.
            let next_pc = (pc + 1) % 8;
            assert_eq!(core.get(next_pc).op(), Op::Mov, "cycle {cycle}");
        }
    }

    #[test]
    fn jmp_loops_forever() {
        // JMP back to itself; warrior runs forever.
        let (mut core, mut warrior, mut pspace) = one_warrior("JMP $0, $0\nEND\n", 8000);
        for _ in 0..5 {
            let pc = warrior.pop().unwrap();
            assert_eq!(pc, 0);
            assert_eq!(
                {
                    let cs = core.size() as u32;
                    let cells = pspace.cells_mut(warrior.pspace_slot);
                    step(&mut core, &mut warrior, cells, pc, cs)
                },
                StepOutcome::Continue
            );
        }
    }

    #[test]
    fn spl_queues_continuation_then_fork() {
        // SPL.B $0, $0: queue order after one SPL is [pc+1, fork=pc].
        // Ordering matters because the FIFO determines what runs next.
        let (mut core, mut warrior, mut pspace) = one_warrior("SPL.B $0, $0\nEND\n", 8000);
        let pc = warrior.pop().unwrap();
        {
            let cs = core.size() as u32;
            let cells = pspace.cells_mut(warrior.pspace_slot);
            step(&mut core, &mut warrior, cells, pc, cs)
        };
        assert_eq!(warrior.processes(), 2);
        // Continuation pops first.
        assert_eq!(warrior.pop(), Some(1));
        // Then the fork (which would re-execute the SPL).
        assert_eq!(warrior.pop(), Some(0));
    }

    #[test]
    fn dwarf_kills_self_eventually() {
        // Dwarf bombs through core with stride 5 (coprime with 16) so it
        // eventually overwrites one of its own instructions with a DAT.
        // MOV.I (whole-cell copy) is what makes the bomb actually replace
        // the opcode, not just mutate a B-field.
        let source = "
            ADD.AB #5, bomb
            MOV.I  bomb, @bomb
            JMP    -2
        bomb DAT.F  #0, #0
            END
        ";
        let (mut core, mut warrior, mut pspace) = one_warrior(source, 16);
        let cycles = run_to_death(&mut core, &mut warrior, &mut pspace, 200);
        assert!(cycles > 0 && cycles < 200, "dwarf died in {cycles} cycles");
    }

    #[test]
    fn add_ab_writes_to_b_field() {
        let source = "
            ADD.AB #5, $1
            DAT.F  #0, #10
            END
        ";
        let (mut core, mut warrior, mut pspace) = one_warrior(source, 8000);
        let pc = warrior.pop().unwrap();
        {
            let cs = core.size() as u32;
            let cells = pspace.cells_mut(warrior.pspace_slot);
            step(&mut core, &mut warrior, cells, pc, cs)
        };
        let target = core.get(1);
        assert_eq!(target.b(), 15); // 10 + 5
        assert_eq!(target.a(), 0); // unchanged
    }

    #[test]
    fn cmp_skips_when_equal() {
        let source = "
            CMP.AB #5, $1
            DAT.F  #0, #0
            DAT.F  #0, #5
            END
        ";
        let (mut core, mut warrior, mut pspace) = one_warrior(source, 8000);
        let pc = warrior.pop().unwrap();
        {
            let cs = core.size() as u32;
            let cells = pspace.cells_mut(warrior.pspace_slot);
            step(&mut core, &mut warrior, cells, pc, cs)
        };
        // 5 == core[pc+1].b == 0? No. So next pc = 1.
        assert_eq!(warrior.pop().unwrap(), 1);

        let source = "
            CMP.AB #5, $2
            DAT.F  #0, #0
            DAT.F  #0, #5
            END
        ";
        let (mut core, mut warrior, mut pspace) = one_warrior(source, 8000);
        let pc = warrior.pop().unwrap();
        {
            let cs = core.size() as u32;
            let cells = pspace.cells_mut(warrior.pspace_slot);
            step(&mut core, &mut warrior, cells, pc, cs)
        };
        // 5 == core[pc+2].b == 5? Yes, skip → next pc = 2.
        assert_eq!(warrior.pop().unwrap(), 2);
    }

    #[test]
    fn fold_is_identity_when_limit_equals_core() {
        // limit == cs → fold(pc, off, cs, cs) == add_mod(pc, off, cs).
        for pc in [0u32, 1, 100, 7999] {
            for off in [0u32, 1, 50, 7999] {
                assert_eq!(
                    super::fold(pc, off, 8000, 8000),
                    super::add_mod(pc, off, 8000),
                    "pc={pc} off={off}"
                );
            }
        }
    }

    #[test]
    fn fold_restricts_offsets_to_limit_window() {
        // pc=1000, cs=8000, limit=500: relative offsets are reduced
        // mod 500, then upper-half-of-500 treated as negative (wraps
        // through core).
        let cs = 8000;
        let limit = 500;
        // offset=200: relative=200, <=250 so stays positive → pc + 200 = 1200.
        assert_eq!(super::fold(1000, 200, cs, limit), 1200);
        // offset=300: relative=300, >250 so negative → pc + 300 + (cs -
        // limit) = 1000 + 300 + 7500 = 8800 mod cs = 800.
        assert_eq!(super::fold(1000, 300, cs, limit), 800);
        // offset=500: relative=0 (500 % 500) → pc + 0 = 1000.
        assert_eq!(super::fold(1000, 500, cs, limit), 1000);
        // offset=700: relative=200, positive → pc + 200 = 1200.
        assert_eq!(super::fold(1000, 700, cs, limit), 1200);
    }

    #[test]
    fn fold_folds_negative_wraparound_offsets() {
        // offset represented as cs-N means "N behind pc". With
        // limit=500 pc=1000, an offset of cs-100=7900 has
        // relative=7900 % 500=400; 400 > 250 so shift by (cs-limit)=
        // 7500 → pc + 7900 - 500 + cs = 1000 + 7400 + ... let me trust
        // the algorithm: (7900 + 7500) mod 8000 = 15400 mod 8000 =
        // 7400. Wait, that doesn't seem right semantically.
        //
        // Actually: relative = 7900 % 500 = 400 (> 250, becomes
        // "negative"); rel = 400 + cs - limit = 400 + 7500 = 7900.
        // Final: (pc + 7900) mod cs = 900. So offset cs-100 folds to
        // pc - 100 = 900. ✓
        assert_eq!(super::fold(1000, 7900, 8000, 500), 900);
    }

    #[test]
    fn predec_modifies_base_cell() {
        // < addresses pre-decrement the B-field of the cell at offset.
        let source = "
            MOV.I $0, <2
            DAT.F #0, #0
            DAT.F #0, #5
            END
        ";
        let (mut core, mut warrior, mut pspace) = one_warrior(source, 8000);
        let pc = warrior.pop().unwrap();
        {
            let cs = core.size() as u32;
            let cells = pspace.cells_mut(warrior.pspace_slot);
            step(&mut core, &mut warrior, cells, pc, cs)
        };
        // base cell at pc+2 had b=5, predec to 4, then MOV writes the
        // instruction to pc+2+4 = pc+6.
        assert_eq!(core.get(2).b(), 4);
        assert_eq!(core.get(6).op(), Op::Mov);
    }
}
