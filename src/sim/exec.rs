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

use crate::sim::cell::{Cell, Mode, Modifier, Op};
use crate::sim::core::Core;
use crate::sim::pspace::PSpace;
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
    pspace: &mut PSpace,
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
            apply_arith(core, modifier, &a_op, &b_op, f);
            warrior.push(next_pc);
            StepOutcome::Continue
        }
        Op::Sub => {
            let f = |s: u32, d: u32| sub_mod(d, s, cs);
            apply_arith(core, modifier, &a_op, &b_op, f);
            warrior.push(next_pc);
            StepOutcome::Continue
        }
        Op::Mul => {
            let f = |s: u32, d: u32| ((s as u64 * d as u64) % cs as u64) as u32;
            apply_arith(core, modifier, &a_op, &b_op, f);
            warrior.push(next_pc);
            StepOutcome::Continue
        }
        Op::Div => {
            if exec_div_or_mod(core, modifier, &a_op, &b_op, |s, d| d / s) {
                warrior.push(next_pc);
                StepOutcome::Continue
            } else {
                StepOutcome::Died
            }
        }
        Op::Mod => {
            if exec_div_or_mod(core, modifier, &a_op, &b_op, |s, d| d % s) {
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
            let take = match modifier {
                Modifier::A | Modifier::BA => b_op.a_field == 0,
                Modifier::B | Modifier::AB => b_op.b_field == 0,
                Modifier::F | Modifier::X | Modifier::I => b_op.a_field == 0 && b_op.b_field == 0,
            };
            warrior.push(if take { a_op.addr } else { next_pc });
            StepOutcome::Continue
        }
        Op::Jmn => {
            let take = match modifier {
                Modifier::A | Modifier::BA => b_op.a_field != 0,
                Modifier::B | Modifier::AB => b_op.b_field != 0,
                Modifier::F | Modifier::X | Modifier::I => b_op.a_field != 0 || b_op.b_field != 0,
            };
            warrior.push(if take { a_op.addr } else { next_pc });
            StepOutcome::Continue
        }
        Op::Djn => {
            // Decrement first, then compare *post-decrement* value to zero.
            // pmars matches its `--memory[addrB].X_value == ... break`
            // convention: A/BA touches A-field; B/AB touches B-field;
            // F/X/I touches both.
            let mut c = core.get(b_op.addr);
            let (after_a, after_b) = match modifier {
                Modifier::A | Modifier::BA => {
                    let v = if c.a == 0 { cs - 1 } else { c.a - 1 };
                    c.a = v;
                    (Some(v), None)
                }
                Modifier::B | Modifier::AB => {
                    let v = if c.b == 0 { cs - 1 } else { c.b - 1 };
                    c.b = v;
                    (None, Some(v))
                }
                Modifier::F | Modifier::X | Modifier::I => {
                    let va = if c.a == 0 { cs - 1 } else { c.a - 1 };
                    let vb = if c.b == 0 { cs - 1 } else { c.b - 1 };
                    c.a = va;
                    c.b = vb;
                    (Some(va), Some(vb))
                }
            };
            core.set(b_op.addr, c);
            // Take the jump if the decremented field(s) are non-zero.
            // For F/X/I: jump if either field non-zero (i.e. not both zero).
            let take = match (after_a, after_b) {
                (Some(a), None) => a != 0,
                (None, Some(b)) => b != 0,
                (Some(a), Some(b)) => a != 0 || b != 0,
                (None, None) => unreachable!(),
            };
            warrior.push(if take { a_op.addr } else { next_pc });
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
            exec_ldp(core, pspace, modifier, &a_op, &b_op);
            warrior.push(next_pc);
            StepOutcome::Continue
        }
        Op::Stp => {
            exec_stp(pspace, modifier, &a_op, &b_op);
            warrior.push(next_pc);
            StepOutcome::Continue
        }
    }
}

/// LDP: load from pspace[index] into B-operand cell. Index source and
/// destination field depend on the modifier (matches pmars sim.c).
fn exec_ldp(core: &mut Core, pspace: &PSpace, modifier: Modifier, a: &Operand, b: &Operand) {
    let mut dest = core.get(b.addr);
    match modifier {
        Modifier::A => dest.a = pspace.read(a.a_field),
        Modifier::B | Modifier::F | Modifier::X | Modifier::I => {
            dest.b = pspace.read(a.b_field);
        }
        Modifier::AB => dest.b = pspace.read(a.a_field),
        Modifier::BA => dest.a = pspace.read(a.b_field),
    }
    core.set(b.addr, dest);
}

/// STP: store A-operand value into pspace[index]. Index from B-operand.
fn exec_stp(pspace: &mut PSpace, modifier: Modifier, a: &Operand, b: &Operand) {
    match modifier {
        Modifier::A => pspace.write(b.a_field, a.a_field),
        Modifier::B | Modifier::F | Modifier::X | Modifier::I => {
            pspace.write(b.b_field, a.b_field);
        }
        Modifier::AB => pspace.write(b.b_field, a.a_field),
        Modifier::BA => pspace.write(b.a_field, a.b_field),
    }
}

fn exec_mov(core: &mut Core, modifier: Modifier, a: &Operand, b: &Operand) {
    let mut dest = core.get(b.addr);
    match modifier {
        Modifier::A => dest.a = a.a_field,
        Modifier::B => dest.b = a.b_field,
        Modifier::AB => dest.b = a.a_field,
        Modifier::BA => dest.a = a.b_field,
        Modifier::F => {
            dest.a = a.a_field;
            dest.b = a.b_field;
        }
        Modifier::X => {
            dest.b = a.a_field;
            dest.a = a.b_field;
        }
        Modifier::I => {
            // Whole-cell copy with a quirk: pmars copies opcode/modes
            // from the *current* state of the source cell, but for the
            // A/B fields uses the *captured* values from operand
            // evaluation (i.e. pre-postincrement). Matters when the A
            // operand was a postincrement that mutated the source cell
            // itself. See pmars sim.c around line 1357 (MOV.I).
            let src = core.get(a.addr);
            dest.op = src.op;
            dest.modes = src.modes;
            dest.a = a.a_field;
            dest.b = a.b_field;
        }
    }
    core.set(b.addr, dest);
}

fn apply_arith<F>(core: &mut Core, modifier: Modifier, a: &Operand, b: &Operand, f: F)
where
    F: Fn(u32, u32) -> u32,
{
    let mut dest = core.get(b.addr);
    match modifier {
        Modifier::A => dest.a = f(a.a_field, b.a_field),
        Modifier::B => dest.b = f(a.b_field, b.b_field),
        Modifier::AB => dest.b = f(a.a_field, b.b_field),
        Modifier::BA => dest.a = f(a.b_field, b.a_field),
        Modifier::F | Modifier::I => {
            dest.a = f(a.a_field, b.a_field);
            dest.b = f(a.b_field, b.b_field);
        }
        Modifier::X => {
            dest.b = f(a.a_field, b.b_field);
            dest.a = f(a.b_field, b.a_field);
        }
    }
    core.set(b.addr, dest);
}

/// Returns true if the warrior survives. For `.F`/`.I`/`.X` modifiers,
/// pmars writes the surviving field even when the other side divides by
/// zero, then dies. We mirror that.
fn exec_div_or_mod<F>(core: &mut Core, modifier: Modifier, a: &Operand, b: &Operand, f: F) -> bool
where
    F: Fn(u32, u32) -> u32,
{
    let mut dest = core.get(b.addr);
    let mut survived = true;
    match modifier {
        Modifier::A => {
            if a.a_field == 0 {
                return false;
            }
            dest.a = f(a.a_field, b.a_field);
        }
        Modifier::B => {
            if a.b_field == 0 {
                return false;
            }
            dest.b = f(a.b_field, b.b_field);
        }
        Modifier::AB => {
            if a.a_field == 0 {
                return false;
            }
            dest.b = f(a.a_field, b.b_field);
        }
        Modifier::BA => {
            if a.b_field == 0 {
                return false;
            }
            dest.a = f(a.b_field, b.a_field);
        }
        Modifier::F | Modifier::I => {
            if a.a_field != 0 {
                dest.a = f(a.a_field, b.a_field);
            } else {
                survived = false;
            }
            if a.b_field != 0 {
                dest.b = f(a.b_field, b.b_field);
            } else {
                survived = false;
            }
        }
        Modifier::X => {
            if a.b_field != 0 {
                dest.b = f(a.b_field, b.b_field);
            } else {
                survived = false;
            }
            if a.a_field != 0 {
                dest.a = f(a.a_field, b.a_field);
            } else {
                survived = false;
            }
        }
    }
    core.set(b.addr, dest);
    survived
}

fn compare_eq(core: &Core, modifier: Modifier, a: &Operand, b: &Operand) -> bool {
    match modifier {
        Modifier::A => a.a_field == b.a_field,
        Modifier::B => a.b_field == b.b_field,
        Modifier::AB => a.a_field == b.b_field,
        Modifier::BA => a.b_field == b.a_field,
        Modifier::F => a.a_field == b.a_field && a.b_field == b.b_field,
        Modifier::X => a.a_field == b.b_field && a.b_field == b.a_field,
        Modifier::I => {
            // Whole-cell compare against current state. Re-read both;
            // operand evaluation may have mutated either.
            let ca = core.get(a.addr);
            let cb = core.get(b.addr);
            ca == cb
        }
    }
}

fn compare_lt(modifier: Modifier, a: &Operand, b: &Operand) -> bool {
    match modifier {
        Modifier::A => a.a_field < b.a_field,
        Modifier::B => a.b_field < b.b_field,
        Modifier::AB => a.a_field < b.b_field,
        Modifier::BA => a.b_field < b.a_field,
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
    use crate::sim::warrior::Warrior;

    fn one_warrior(source: &str, core_size: usize) -> (Core, Warrior, PSpace) {
        let listing = assemble(source).unwrap();
        let mut core = Core::new(core_size);
        let loaded = core.load(&listing, 0, 100).unwrap();
        let warrior = Warrior::new(0, None, loaded, 64);
        let pspace = PSpace::new((core_size / 16).max(1), core_size as u32);
        (core, warrior, pspace)
    }

    fn run_to_death(
        core: &mut Core,
        warrior: &mut Warrior,
        pspace: &mut PSpace,
        max_cycles: u64,
    ) -> u64 {
        for cycle in 0..max_cycles {
            let pc = warrior.pop().unwrap();
            if step(core, warrior, pspace, pc) == StepOutcome::Died && !warrior.is_alive() {
                return cycle + 1;
            }
        }
        max_cycles
    }

    #[test]
    fn dat_dies_immediately() {
        let (mut core, mut warrior, mut pspace) = one_warrior("DAT.F #0, #0\nEND\n", 8000);
        let pc = warrior.pop().unwrap();
        assert_eq!(step(&mut core, &mut warrior, &mut pspace, pc), StepOutcome::Died);
        assert!(!warrior.is_alive());
    }

    #[test]
    fn imp_runs_forever_and_writes_self_forward() {
        let (mut core, mut warrior, mut pspace) = one_warrior("MOV.I $0, $1\nEND\n", 8);
        for cycle in 0..16 {
            let pc = warrior.pop().unwrap();
            let outcome = step(&mut core, &mut warrior, &mut pspace, pc);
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
            assert_eq!(step(&mut core, &mut warrior, &mut pspace, pc), StepOutcome::Continue);
        }
    }

    #[test]
    fn spl_queues_continuation_then_fork() {
        // SPL.B $0, $0: queue order after one SPL is [pc+1, fork=pc].
        // Ordering matters because the FIFO determines what runs next.
        let (mut core, mut warrior, mut pspace) = one_warrior("SPL.B $0, $0\nEND\n", 8000);
        let pc = warrior.pop().unwrap();
        step(&mut core, &mut warrior, &mut pspace, pc);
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
        step(&mut core, &mut warrior, &mut pspace, pc);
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
        step(&mut core, &mut warrior, &mut pspace, pc);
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
        step(&mut core, &mut warrior, &mut pspace, pc);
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
        step(&mut core, &mut warrior, &mut pspace, pc);
        // base cell at pc+2 had b=5, predec to 4, then MOV writes the
        // instruction to pc+2+4 = pc+6.
        assert_eq!(core.get(2).b, 4);
        assert_eq!(core.get(6).op(), Op::Mov);
    }
}
