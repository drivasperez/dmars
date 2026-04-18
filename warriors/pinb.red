;redcode-94
;name pinB
;author dmars-tests
;assert 1
pin 42

; Paired with pinA via `;pin 42`. Writes 777 into shared pspace[5]
; once per round, then loops forever. pinA's behaviour depends on
; reading this value on subsequent rounds — see pina.red for details.

start:  stp.ab #777, #5
loop:   jmp    loop
        END    start
