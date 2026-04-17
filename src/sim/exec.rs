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

impl Operand {
    /// Read the captured value of `field`.
    #[inline]
    fn read(&self, field: Field) -> u32 {
        match field {
            Field::A => self.a_field,
            Field::B => self.b_field,
        }
    }
}

/// Evaluate one operand, applying any pre-decrement / post-increment side
/// effects to the *base* cell (the cell at `pc + value`).
fn eval_operand(core: &mut Core, pc: u32, mode: Mode, value: u32, ir_a: u32, ir_b: u32) -> Operand {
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
            let addr = add_mod(pc, value, cs);
            let cell = core.get(addr);
            Operand {
                addr,
                a_field: cell.a,
                b_field: cell.b,
            }
        }
        Mode::BIndirect
        | Mode::BPredecrement
        | Mode::BPostincrement
        | Mode::AIndirect
        | Mode::APredecrement
        | Mode::APostincrement => {
            let base_addr = add_mod(pc, value, cs);
            let mut base = core.get(base_addr);
            let use_a_field = matches!(
                mode,
                Mode::AIndirect | Mode::APredecrement | Mode::APostincrement
            );

            let mut offset = if use_a_field { base.a } else { base.b };

            // Predecrement: do the decrement *before* using the offset.
            if matches!(mode, Mode::BPredecrement | Mode::APredecrement) {
                offset = if offset == 0 { cs - 1 } else { offset - 1 };
                if use_a_field {
                    base.a = offset;
                } else {
                    base.b = offset;
                }
                core.set(base_addr, base);
            }

            let addr = add_mod(base_addr, offset, cs);
            let final_cell = core.get(addr);
            let a_field = final_cell.a;
            let b_field = final_cell.b;

            // Postincrement: bump *after* the read.
            if matches!(mode, Mode::BPostincrement | Mode::APostincrement) {
                let new = if offset + 1 == cs { 0 } else { offset + 1 };
                if use_a_field {
                    base.a = new;
                } else {
                    base.b = new;
                }
                core.set(base_addr, base);
            }

            Operand { addr, a_field, b_field }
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

#[inline]
fn sub_mod(a: u32, b: u32, cs: u32) -> u32 {
    // Both operands are in [0, cs), so a + (cs - b) is in [0, 2*cs).
    let s = a + (cs - b);
    if s >= cs { s - cs } else { s }
}

/// Execute one cycle for the given warrior, consuming `pc`.
pub fn step(
    core: &mut Core,
    warrior: &mut Warrior,
    pspace: &mut PSpaceView<'_>,
    pc: u32,
) -> StepOutcome {
    let cs = core.size() as u32;
    let ir = core.get(pc);
    let a_op = eval_operand(core, pc, ir.a_mode(), ir.a, ir.a, ir.b);
    let b_op = eval_operand(core, pc, ir.b_mode(), ir.b, ir.a, ir.b);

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
            // Jump if every tested field of B-operand is zero.
            let take = modifier.b_test_fields().iter().all(|f| b_op.read(*f) == 0);
            warrior.push(if take { a_op.addr } else { next_pc });
            StepOutcome::Continue
        }
        Op::Jmn => {
            // Jump if any tested field of B-operand is non-zero.
            let take = modifier.b_test_fields().iter().any(|f| b_op.read(*f) != 0);
            warrior.push(if take { a_op.addr } else { next_pc });
            StepOutcome::Continue
        }
        Op::Djn => {
            // Decrement each tested field of the cell at b_op.addr.
            // Jump if any post-decrement value is non-zero (matches
            // pmars's `if (... == 1) break` convention: pre-dec == 1
            // ⟺ post-dec == 0).
            let mut c = core.get(b_op.addr);
            let mut any_nonzero = false;
            for &f in modifier.b_test_fields() {
                let cur = f.of_cell(&c);
                let new = if cur == 0 { cs - 1 } else { cur - 1 };
                f.set_in_cell(&mut c, new);
                if new != 0 {
                    any_nonzero = true;
                }
            }
            core.set(b_op.addr, c);
            warrior.push(if any_nonzero { a_op.addr } else { next_pc });
            StepOutcome::Continue
        }

        Op::Cmp | Op::Seq => {
            let equal = compare_eq(core, modifier, &a_op, &b_op);
            warrior.push(if equal { add_mod(next_pc, 1, cs) } else { next_pc });
            StepOutcome::Continue
        }
        Op::Sne => {
            let equal = compare_eq(core, modifier, &a_op, &b_op);
            warrior.push(if !equal { add_mod(next_pc, 1, cs) } else { next_pc });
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
            exec_ldp(core, pspace, modifier, ir, &a_op, &b_op);
            warrior.push(next_pc);
            StepOutcome::Continue
        }
        Op::Stp => {
            exec_stp(pspace, modifier, ir, &a_op, &b_op);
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
        Modifier::B | Modifier::F | Modifier::X | Modifier::I => (ir.a, Field::B),
        Modifier::AB => (a.a_field, Field::B),
        Modifier::BA => (ir.a, Field::A),
    };
    let mut dest = core.get(b.addr);
    dest_field.set_in_cell(&mut dest, pspace.read(index));
    core.set(b.addr, dest);
}

/// STP: store into pspace[index]. Matches pmars sim.c:1334-1355. As
/// with LDP, modifiers with source B use the raw IR values for both
/// the pspace index and the stored value; modifier .A and .AB source
/// from resolved A-operand / B-operand A-fields.
fn exec_stp(
    pspace: &mut PSpaceView<'_>,
    modifier: Modifier,
    ir: Cell,
    a: &Operand,
    b: &Operand,
) {
    let (index, value) = match modifier {
        Modifier::A => (b.a_field, a.a_field),
        Modifier::B | Modifier::F | Modifier::X | Modifier::I => (ir.b, ir.a),
        Modifier::AB => (ir.b, a.a_field),
        Modifier::BA => (b.a_field, ir.a),
    };
    pspace.write(index, value);
}

fn exec_mov(core: &mut Core, modifier: Modifier, a: &Operand, b: &Operand) {
    if modifier == Modifier::I {
        // Whole-cell copy with a quirk: pmars copies opcode/modes from
        // the *current* state of the source cell, but the A/B fields
        // use the *captured* values from operand evaluation (i.e.
        // pre-postincrement). Matters when the A operand was a
        // postincrement that mutated the source cell itself. See pmars
        // sim.c ~line 1357.
        let src = core.get(a.addr);
        let mut dest = core.get(b.addr);
        dest.op = src.op;
        dest.modes = src.modes;
        dest.a = a.a_field;
        dest.b = a.b_field;
        core.set(b.addr, dest);
        return;
    }
    apply_field_ops(core, modifier, a, b, |s, _| s);
}

/// For each field-op that the modifier specifies, write
/// `f(a_field_of_a_operand, b_field_of_b_operand)` into the
/// destination field. Drives MOV (non-I) and the arithmetic family.
fn apply_field_ops<F>(core: &mut Core, modifier: Modifier, a: &Operand, b: &Operand, f: F)
where
    F: Fn(u32, u32) -> u32,
{
    let mut dest = core.get(b.addr);
    for &(sa, sb, dst) in modifier.field_ops() {
        dst.set_in_cell(&mut dest, f(a.read(sa), b.read(sb)));
    }
    core.set(b.addr, dest);
}

/// DIV/MOD variant: same shape as `apply_field_ops`, but skip the write
/// (and mark warrior as not surviving) when the divisor is zero. Per
/// pmars: surviving fields are still written even when the other side
/// divides by zero.
fn apply_div_or_mod<F>(
    core: &mut Core,
    modifier: Modifier,
    a: &Operand,
    b: &Operand,
    f: F,
) -> bool
where
    F: Fn(u32, u32) -> u32,
{
    let mut dest = core.get(b.addr);
    let mut survived = true;
    for &(sa, sb, dst) in modifier.field_ops() {
        let divisor = a.read(sa);
        if divisor == 0 {
            survived = false;
            continue;
        }
        dst.set_in_cell(&mut dest, f(divisor, b.read(sb)));
    }
    core.set(b.addr, dest);
    survived
}

fn compare_eq(core: &Core, modifier: Modifier, a: &Operand, b: &Operand) -> bool {
    if modifier == Modifier::I {
        // Whole-cell compare against current state. Re-read both;
        // operand evaluation may have mutated either.
        return core.get(a.addr) == core.get(b.addr);
    }
    modifier
        .field_ops()
        .iter()
        .all(|&(sa, sb, _)| a.read(sa) == b.read(sb))
}

fn compare_lt(modifier: Modifier, a: &Operand, b: &Operand) -> bool {
    modifier
        .field_ops()
        .iter()
        .all(|&(sa, sb, _)| a.read(sa) < b.read(sb))
}

/// Format a cell as a single line of disassembly, matching pmars's
/// `disasm.c` widths closely enough that diffs are readable.
pub fn disassemble(cell: Cell) -> String {
    format!(
        "{}.{:<2} {}{:<6} {}{:<6}",
        cell.op().name(),
        cell.modifier().name(),
        cell.a_mode().glyph(),
        cell.a,
        cell.b_mode().glyph(),
        cell.b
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
        let warrior = Warrior::new(0, None, loaded, 64);
        let mut store = PSpaceStore::new((core_size / 16).max(1), core_size as u32);
        store.add_warrior(None);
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
            let mut view = pspace.view_mut(0);
            if step(core, warrior, &mut view, pc) == StepOutcome::Died && !warrior.is_alive() {
                return cycle + 1;
            }
        }
        max_cycles
    }

    #[test]
    fn dat_dies_immediately() {
        let (mut core, mut warrior, mut pspace) = one_warrior("DAT.F #0, #0\nEND\n", 8000);
        let pc = warrior.pop().unwrap();
        assert_eq!(step(&mut core, &mut warrior, &mut pspace.view_mut(0), pc), StepOutcome::Died);
        assert!(!warrior.is_alive());
    }

    #[test]
    fn imp_runs_forever_and_writes_self_forward() {
        let (mut core, mut warrior, mut pspace) = one_warrior("MOV.I $0, $1\nEND\n", 8);
        for cycle in 0..16 {
            let pc = warrior.pop().unwrap();
            let outcome = step(&mut core, &mut warrior, &mut pspace.view_mut(0), pc);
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
            assert_eq!(step(&mut core, &mut warrior, &mut pspace.view_mut(0), pc), StepOutcome::Continue);
        }
    }

    #[test]
    fn spl_queues_continuation_then_fork() {
        // SPL.B $0, $0: queue order after one SPL is [pc+1, fork=pc].
        // Ordering matters because the FIFO determines what runs next.
        let (mut core, mut warrior, mut pspace) = one_warrior("SPL.B $0, $0\nEND\n", 8000);
        let pc = warrior.pop().unwrap();
        step(&mut core, &mut warrior, &mut pspace.view_mut(0), pc);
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
        step(&mut core, &mut warrior, &mut pspace.view_mut(0), pc);
        let target = core.get(1);
        assert_eq!(target.b, 15); // 10 + 5
        assert_eq!(target.a, 0); // unchanged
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
        step(&mut core, &mut warrior, &mut pspace.view_mut(0), pc);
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
        step(&mut core, &mut warrior, &mut pspace.view_mut(0), pc);
        // 5 == core[pc+2].b == 5? Yes, skip → next pc = 2.
        assert_eq!(warrior.pop().unwrap(), 2);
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
        step(&mut core, &mut warrior, &mut pspace.view_mut(0), pc);
        // base cell at pc+2 had b=5, predec to 4, then MOV writes the
        // instruction to pc+2+4 = pc+6.
        assert_eq!(core.get(2).b, 4);
        assert_eq!(core.get(6).op(), Op::Mov);
    }
}
