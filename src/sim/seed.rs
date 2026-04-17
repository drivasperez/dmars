//! Seed derivation for the positioning RNG.
//!
//! pmars offers two deterministic modes for setting the initial seed
//! (sim.c:321):
//!   * `-F <num>`: seed = `num - separation`.
//!   * `-f`     : seed = `rng(checksum_warriors())` where the checksum
//!     is a deterministic hash over every warrior's assembled bytes.
//!
//! Reproducing `-f` bit-for-bit requires matching pmars's packed byte
//! representation (op<<3 | modifier, addr-mode encoded per pmars's
//! `SYM_TO_INDIR_A`) and the exact XOR-with-shuffle-counter loop from
//! `checksum_warriors` (sim.c:186).

use crate::asm::listing::ListingOutput;
use crate::sim::cell::{Mode, cell_from_instruction};

/// Deterministic checksum over every instruction of every warrior, in
/// load order. Matches pmars `checksum_warriors()` (sim.c:186).
///
/// Wrapping i32 arithmetic matches pmars's `S32_T` accumulator.
/// Instructions with unknown opcodes/modifiers/modes surface as an
/// error — the caller shouldn't have reached this point with an
/// unassembled warrior.
pub fn checksum_warriors(
    listings: &[&ListingOutput],
    core_size: u32,
) -> Result<i32, crate::sim::cell::CellDecodeError> {
    let mut shuffle: i32 = 0;
    let mut checksum: i32 = 0;
    let bump = |value: i32, shuffle: &mut i32| {
        let xored = value ^ *shuffle;
        *shuffle = shuffle.wrapping_add(1);
        xored
    };
    for listing in listings {
        for inst in &listing.instructions {
            let cell = cell_from_instruction(inst, core_size as i64)?;
            // pmars packs opcode = (op << 3) | modifier into the cell's
            // opcode byte. Our internal `Op` enum intentionally mirrors
            // the pmars order, so the numeric values line up.
            let opcode_byte =
                ((cell.op() as u8 as i32) << 3) | (cell.modifier() as u8 as i32);
            checksum = checksum.wrapping_add(bump(opcode_byte, &mut shuffle));
            checksum =
                checksum.wrapping_add(bump(pmars_mode_byte(cell.a_mode()), &mut shuffle));
            checksum =
                checksum.wrapping_add(bump(pmars_mode_byte(cell.b_mode()), &mut shuffle));
            checksum = checksum.wrapping_add(bump(cell.a as i32, &mut shuffle));
            checksum = checksum.wrapping_add(bump(cell.b as i32, &mut shuffle));
        }
    }
    Ok(checksum)
}

/// Translate our `Mode` enum into the byte value pmars stores in
/// `FIELD_T A_mode` / `B_mode`. pmars leaves the '88 modes as plain
/// indices into its `addr_sym[]` table (0..4) but packs the three '94
/// A-side modes through `SYM_TO_INDIR_A(x) = (x - 3) | 0x80` —
/// yielding 0x82/0x83/0x84 for `*`/`{`/`}` respectively (global.h:186).
/// Matching that encoding is what keeps our checksum byte-compatible
/// with pmars on warriors that use the new modes.
fn pmars_mode_byte(mode: Mode) -> i32 {
    match mode {
        Mode::Immediate => 0,
        Mode::Direct => 1,
        Mode::BIndirect => 2,
        Mode::BPredecrement => 3,
        Mode::BPostincrement => 4,
        Mode::AIndirect => 0x82,
        Mode::APredecrement => 0x83,
        Mode::APostincrement => 0x84,
    }
}

/// Derive the final positioning seed from a checksum, matching
/// `seed = rng(checksum_warriors())` in sim.c:324.
pub fn seed_from_checksum(checksum: i32) -> i32 {
    crate::sim::rng::next(checksum)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asm::assemble;

    #[test]
    fn empty_listings_checksum_to_zero() {
        let listings: Vec<&ListingOutput> = Vec::new();
        assert_eq!(checksum_warriors(&listings, 8000).unwrap(), 0);
    }

    #[test]
    fn single_instruction_checksum_matches_hand_trace() {
        // `mov 1, 2` → Op::Mov (0), Modifier::I (6), a_mode=Direct (1),
        // b_mode=Direct (1), a=1, b=2.
        // opcode byte = (0 << 3) | 6 = 6.
        // shuffle=0: 6 ^ 0 = 6.        → cs=6
        // shuffle=1: 1 ^ 1 = 0.        → cs=6
        // shuffle=2: 1 ^ 2 = 3.        → cs=9
        // shuffle=3: 1 ^ 3 = 2.        → cs=11
        // shuffle=4: 2 ^ 4 = 6.        → cs=17
        let listing = assemble("mov 1, 2\n").unwrap();
        let cs = checksum_warriors(&[&listing], 8000).unwrap();
        assert_eq!(cs, 17);
    }

    #[test]
    fn checksum_is_order_sensitive() {
        // Swapping the warrior order must change the checksum —
        // otherwise the RNG path wouldn't differentiate e.g. `W1 vs W2`
        // from `W2 vs W1` seeds.
        let w1 = assemble("mov 1, 2\nend\n").unwrap();
        let w2 = assemble("jmp 0\nend\n").unwrap();
        let a = checksum_warriors(&[&w1, &w2], 8000).unwrap();
        let b = checksum_warriors(&[&w2, &w1], 8000).unwrap();
        assert_ne!(a, b);
    }

    #[test]
    fn checksum_is_deterministic_across_runs() {
        // The whole point of `-f` is determinism — two calls must
        // agree for a given set of assembled warriors.
        let w = assemble("mov 1, 2\nadd #1, 3\njmp -1\nend\n").unwrap();
        let a = checksum_warriors(&[&w], 8000).unwrap();
        let b = checksum_warriors(&[&w], 8000).unwrap();
        assert_eq!(a, b);
    }
}
