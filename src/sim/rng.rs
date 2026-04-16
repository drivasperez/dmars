//! Park & Miller "Minimum Standard" 32-bit LCG, identical to pmars's
//! `rng()` in `pos.c`. Matters for multi-round oracle compatibility:
//! pmars derives warrior 2's per-round position from this generator
//! seeded by `-F <value> - separation`, so reproducing the exact tally
//! across `-r N` requires bit-exact RNG parity.
//!
//! `next(seed)` returns the next seed in the sequence; the previous
//! `seed` is then discarded by the caller. This mirrors pmars's
//! `seed = rng(seed)` idiom.

/// Returns the next pseudo-random value in the Park-Miller sequence.
/// Range: `1 ..= 2^31 - 2`. Matches pmars `pos.c` `rng()` exactly.
#[inline]
pub fn next(seed: i32) -> i32 {
    // 16807 * (seed % 127773) - 2836 * (seed / 127773); add 2^31-1 if
    // negative. Schrage's method to avoid 32-bit overflow on the
    // multiplication.
    let temp = 16807i64 * ((seed as i64) % 127773) - 2836i64 * ((seed as i64) / 127773);
    if temp < 0 {
        (temp + 2_147_483_647) as i32
    } else {
        temp as i32
    }
}

/// pmars per-round positioning for a 2-warrior battle. Given the initial
/// `-F`-style seed (= `f_value - separation`), `core_size`, and
/// `separation` (= min_distance), returns warrior 1's position for each
/// round in order. Matches `sim.c`'s `simulator1()` loop:
///
///   ```text
///   warrior[1].position = separation + seed % positions;
///   seed = rng(seed);
///   ```
///
/// `positions = core_size + 1 - 2 * separation` (the legal-position
/// range), so the result lies in `[separation, core_size - separation]`.
pub fn positions_for_2warrior_battle(
    f_value: i32,
    rounds: u32,
    core_size: u32,
    separation: u32,
) -> Vec<u32> {
    let positions_range = (core_size as i32) + 1 - 2 * (separation as i32);
    let mut seed = f_value - (separation as i32);
    let mut out = Vec::with_capacity(rounds as usize);
    for _ in 0..rounds {
        let pos = (separation as i32) + seed.rem_euclid(positions_range);
        out.push(pos as u32);
        seed = next(seed);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rng_matches_pmars_first_steps() {
        // Verified against pmars: rng(2900) = 48740300, rng(48740300) =
        // ... (computed via the same formula).
        assert_eq!(next(2900), 48_740_300);
        // Park-Miller invariant: small positive seed → multiplicand only.
        assert_eq!(next(1), 16807);
        assert_eq!(next(16807), 282_475_249);
    }

    #[test]
    fn positions_for_f3000_match_pmars() {
        // -F 3000 with separation=100 → seed=2900, positions_range=7801.
        // Round 1: 100 + 2900 % 7801 = 3000.
        // Round 2: seed becomes rng(2900)=48740300; 48740300 % 7801 = 7453; pos=7553.
        let pos = positions_for_2warrior_battle(3000, 2, 8000, 100);
        assert_eq!(pos, vec![3000, 7553]);
    }

    #[test]
    fn positions_for_f100_round1_is_100() {
        let pos = positions_for_2warrior_battle(100, 1, 8000, 100);
        assert_eq!(pos, vec![100]);
    }
}
