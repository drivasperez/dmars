;redcode-94
;name pinA
;author dmars-tests
;assert 1
pin 42

; Paired with pinB via `;pin 42`. pinB writes 777 into shared pspace[5]
; on every round. pinA reads pspace[5] on each round; if it sees 777
; (i.e. pinB's marker from a prior round — only visible when PIN
; sharing works), it jumps to `die`. Otherwise it SPL-loops forever.
;
; Round 1 starter is warrior 0: pinA's LDP runs BEFORE pinB's STP, so
; check.b = 0 regardless of PIN wiring → pinA survives → tie.
;
; Rounds ≥ 2 starter rotates to warrior 1: pinB's STP runs first, so
; pinA's LDP then reads shared cell 5 = 777 → pinA dies → pinB wins.
; Without PIN sharing, pinA's private cell 5 stays at 0 → pinA
; survives both → tie.
;
; Expected 5-round tally with PIN: pinA=0, pinB=4, ties=1.
; Expected 5-round tally without PIN: pinA=0, pinB=0, ties=5.

start:  ldp.ab #5, check
        sne    #777, check
        jmp    die
        spl    0
        jmp    -1
die:    dat    #0, #0
check:  dat    #0, #0
        END    start
