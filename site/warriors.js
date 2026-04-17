/**
 * A small library of built-in warriors used by the preset selector.
 * Sourced from the project's `warriors/` directory and edited to fit on
 * screen without hurting their semantics.
 */

export const IMP = `;redcode-94
;name Imp
;author A. K. Dewdney
;strategy The original imp from Core War (1984): a single MOV.I that
;strategy copies itself one cell forward each cycle.

        MOV.I $0, $1
        END
`;

export const DWARF = `;redcode-94
;name Dwarf
;author A. K. Dewdney
;strategy Bombs every 4th cell with DAT. Classic stone.

start   ADD.AB #4, $target
        MOV.I  $target, @target
        JMP.B  $start
target  DAT.F  #0, #0
        END    start
`;

export const CORE_CLEAR = `;redcode-94
;name Core Clearer
;author dmars demo
;strategy Bomb every cell with a DAT from a moving pointer. A cheap
;strategy "stone" that's harder to dodge than dwarf.

        MOV.I  bomb, @ptr
        ADD.AB #7,   ptr
        JMP.B  -2
ptr     DAT.F  #0,   #0
bomb    DAT.F  #0,   #0
        END
`;

export const PAPER = `;redcode-94
;name Mini Paper
;author dmars demo
;strategy A tiny paper: spawn, copy self, spawn again. Slower to bomb
;strategy than a stone but annoyingly hard to fully kill.

start   SPL.B  1,     0
        MOV.I  -1,    2
        JMP.B  -2
        DAT.F  #0,    #0
        END    start
`;

export const PRESETS = {
  'imp-vs-dwarf': ['Imp', IMP, 'Dwarf', DWARF],
  'imp-vs-imp': ['Imp A', IMP, 'Imp B', IMP],
  'dwarf-vs-stone': ['Dwarf', DWARF, 'Stone', CORE_CLEAR],
  'single-imp': ['Imp', IMP, '', ''],
};
