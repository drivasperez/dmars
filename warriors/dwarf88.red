;redcode
;name Dwarf
;author A.K. Dewdney (adapted for DMARS tests)
;assert 1

; Canonical ICWS'88 dwarf. No explicit modifiers, only '88 opcodes
; (ADD/MOV/JMP/DAT), only '88 addressing modes (#, $, @), and no
; immediate operand where '88 forbids it (MOV.B can't be #, JMP.A
; can't be #). Must assemble identically under pmars/dmars `-8`
; *and* under pmars/dmars default '94 mode — any divergence
; indicates a default-modifier regression.

start   add #4, target
        mov target, @target
        jmp start
target  dat #0, #0
        end start
