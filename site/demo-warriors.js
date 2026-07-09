/**
 * Warriors for the landing-page demo battle, embedded verbatim from
 * this repo's hill corpus (warriors/corpus/n1LS/). Chosen to span the
 * classic archetypes — replicator, stone, scanner, paper, imp spiral —
 * and auditioned for battles that stay visually busy for tens of
 * thousands of cycles. Regenerate by re-running the embed script if
 * the corpus copies ever change (they shouldn't; they're historical).
 */

export const MATCHUPS = [
  {
    label: "Mice vs Cannonade",
    a: { name: "Mice", src: `;redcode-88
;name mice
        org     start
ptr     dat     #0,  #0
start   mov     #12,  ptr
loop    mov     @ptr,  <copy
        djn     loop,  ptr
        spl     @copy,  0
        add     #653,  copy
        jmz     start,  ptr
copy    dat     #0,  #833
` },
    b: { name: "Cannonade", src: `;redcode
;name Cannonade
;author P.Kline
;strategy break gates, score points
;strategy stone and gate-busting imp-spiral(s)
;assert CORESIZE==8000
impsize2 equ 2667
impsize1 equ 2668
offset1  equ (1833-impsize2)
offset2  equ (offset1+15)
offset3  equ (offset1+15+2)
decst    equ (400-(start*57))
stinc    equ 190

start    mov imp1,imp1+offset2+5
         mov imp1,<start
         mov imp1,<start
         mov imp1,<start
         mov imp1,<start
         mov imp1,<start
         mov imp2,imp1+offset1+impsize2
         mov <copystf,copystf-701
         mov <copystf,<copystt
         mov <copystf,<copystt
         mov <copystf,<copystt
         spl @copystt,<decst
         mov <copystf,<copystt
         spl lnch1,<decst
         spl lnch3,<decst
         
lnch2    spl lnch2b,<decst
lnch2a   spl lnch2ab,<decst
lnch2aa  spl 2,<decst
         jmp imp1+offset2+(impsize1*0),<decst
         jmp imp1+offset2+(impsize1*1),<decst
lnch2ab  spl 2,<decst
         jmp imp1+offset2+(impsize1*2),<decst
         jmp imp1+offset2+(impsize1*3),<decst
lnch2b   spl lnch2bb,<decst
lnch2ba  spl 2,<decst
         jmp imp1+offset2+(impsize1*4),<decst
         jmp imp1+offset2+(impsize1*5),<decst
lnch2bb  spl 2,<decst
         jmp imp1+offset2+(impsize1*6),<decst
         jmp imp1+offset2+(impsize1*7),<decst
         
lnch3    spl lnch3b,<decst
lnch3a   spl lnch3ab,<decst
lnch3aa  spl 2,<decst
         jmp imp1+offset3+(impsize1*0),<decst
         jmp imp1+offset3+(impsize1*1),<decst
lnch3ab  spl 2,<decst
         jmp imp1+offset3+(impsize1*2),<decst
         jmp imp1+offset3+(impsize1*3),<decst
lnch3b   spl lnch3bb,<decst
lnch3ba  spl 2,<decst
         jmp imp1+offset3+(impsize1*4),<decst
         jmp imp1+offset3+(impsize1*5),<decst
lnch3bb  spl 2,<decst
         jmp imp1+offset3+(impsize1*6),<decst
         jmp imp1+offset3+(impsize1*7),<decst
         
lnch1    spl lnch1b,<decst
lnch1a   spl lnch1ab,<decst
lnch1aa  spl 2,<decst
         jmp imp1+offset1+(impsize2*1),<decst
         jmp imp1+offset1+(impsize2*2),<decst
lnch1ab  spl 2,<decst
         jmp imp1+offset1+(impsize2*3),<decst
         jmp imp1+offset1+(impsize2*4),<decst
lnch1b   spl lnch1bb,<decst
lnch1ba  spl 2,<decst
         jmp imp1+offset1+(impsize2*5),<decst
         jmp imp1+offset1+(impsize2*6),<decst
lnch1bb  spl 2,<decst
         jmp imp1+offset1+(impsize2*7),<decst
         jmp imp1+offset1+(impsize2*8),<decst
         
imp2     mov 0,impsize2
imp1     mov 0,impsize1

stone    mov <stspl+5+(stinc*800),stspl
stspl    spl -1,<2+5141+1
stadd    add 3,stone
         djn -2,<5141+1
inc      mov stinc,<-stinc
copystf  dat #0
copystt  dat #copystf-702
         mov 0,2667
         mov 0,2667
         mov 0,2667
         mov 0,2667
         mov 0,2667
         mov 0,2667
         mov 0,2667
         mov 0,2667
         mov 0,2667
         mov 0,2667
         mov 0,2667
         mov 0,2667
         mov 0,2667
         mov 0,2667
         mov 0,2667
         mov 0,2667
         mov 0,2667
         mov 0,2667
         mov 0,2667
         mov 0,2667
         mov 0,2667
         mov 0,2667
         mov 0,2667
         mov 0,2667
         mov 0,2667
         mov 0,2667
         mov 0,2667
         mov 0,2667
         mov 0,2667
         mov 0,2667
         mov 0,2667
         end start
` },
  },
  {
    label: "Agony 3.1 vs Gamma Paper 3.0",
    a: { name: "Agony 3.1", src: `;redcode
;name Agony 3.1
;author Stefan Strack
;strategy Small-interval CMP scanner that bombs with a SPL 0 carpet.
;assert 1
 
CDIST   equ 12
IVAL    equ 42
FIRST   equ (scan+OFFSET+IVAL)
OFFSET  equ (2*IVAL)
DJNOFF  equ -431
 
scan    sub incr,comp
comp    cmp FIRST-CDIST,FIRST
        slt #incr-comp+CDIST+(bptr-comp)+1,comp
        djn scan,<FIRST+DJNOFF
        mov #CDIST+(bptr-comp)+1,count
        mov comp,bptr
bptr    dat #0
split   mov bomb,<bptr
count   djn split,#0
        jmn scan,scan
bomb    spl 0
        mov incr,<count
incr    dat <0-IVAL,<0-IVAL
 
        end comp
 
` },
    b: { name: "Gamma Paper 3.0", src: `;redcode
;name Gamma Paper 3.0
;author W. Mintardjo
;strategy Stone/Paper, designed to beat some bombers and to tie others
;strategy Version history
;strategy 1.0: Stone/Paper
;strategy 1.2: Better Paper structure
;strategy 1.3: Constant modified
;strategy 2.0: PLASMA protection
;strategy 3.0: A little imp-defense
;assert 1
        MOV #8, 8
Paper2  MOV <-1, <1
        SPL @0, 6501
        MOV 3, <-1
        MOV 3, <-2
        JMZ -5, -5
        MOV @-2667, 2667
        DAT <-1, <-1

label1  SPL 1, <-5550
        SPL 1, <-6101
        SPL 1, <-1212

        SPL Paper4, <-4113
        SPL Paper3, <-4614

        DJN 0, #10
        MOV 102, <1
        JMP -1, label1

        MOV #8, 8
Paper3  MOV <-1, <1
        SPL @0, 6701
        MOV 3, <-1
        MOV 3, <-2
        JMZ -5, -5
        MOV @-2667, 2667
        DAT <-1, <-1

        MOV #8, 8
Paper4  MOV <-1, <1
        SPL @0, 6901
        MOV 3, <-1
        MOV 3, <-2
        JMZ -5, -5
        MOV @-2667, 2667
        DAT <-1, <-1

        MOV #8, 8
Paper5  MOV <-1, <1
        SPL @0, 5901
        MOV 3, <-1
        MOV 3, <-2
        JMZ -5, -5
        MOV @-2667, 2667
        DAT <-1, <-1

        MOV #8, 8
Paper6  MOV <-1, <1
        SPL @0, 5701
        MOV 3, <-1
        MOV 3, <-2
        JMZ -5, -5
        MOV @-2667, 2667
        DAT <-1, <-1

label2  SPL 1, <-7107
        SPL 1, <-6608
        SPL 1, <-4449

        SPL Paper8, <-2220
        JMP Paper7, <-1231

        DAT #2222
        DAT #3333
        DAT #5555

        MOV #8, 8
Paper7  MOV <-1, <1
        SPL @0, 5501
        MOV 3, <-1
        MOV 3, <-2
        JMZ -5, -5
        MOV @-2667, 2667
        DAT <-1, <-1

        MOV #8, 8
Paper8  MOV <-1, <1
        SPL @0, 5301
        MOV 3, <-1
        MOV 3, <-2
        JMZ -5, -5
        MOV @-2667, 2667
        DAT <-1, <-1

label   SPL label2, <-3334

        SPL 1, <-4005
        SPL 1, <-5156
        SPL 1, <-3337

        SPL Paper6, <-6028
        JMP Paper5, <-4319

        DAT #4048, #-4048
        MOV <8, 0
start   SUB -2, -1
        DJN -2, #500       ;Better than DJN A, <B. Avoid scissor decoys

        SPL label, <-516
        SPL label1, <-1517

        SPL 1, <-1018
        SPL 1, <-2019
        SPL 1, <-4000

        SPL Paper2, <-3121

        MOV #8, 0
Paper1  MOV <-1, <1
        SPL @0, 6301
        MOV 3, <-1
        MOV 3, <-2
        JMZ -5, -5
        MOV @-2667, 2667
        DAT <-1, <-1

        END start
` },
  },
  {
    label: "Nightfall vs Medusa's v7X",
    a: { name: "Nightfall", src: `;redcode
;name Nightfall
;author David Moore
;strategy a silk replicator for the 88 standard
;assert CORESIZE==8000

aaa equ 3907
bbb equ 3333
ccc equ 6380

length equ 8

boot   spl 1,0
       spl 1,paper+length+aaa
       spl 1,paper+length

       mov <-1, <-2        ; must boot one copy in advance for silk

paper  spl aaa, length+(aaa*2)
       mov <paper+length+aaa, <paper

       mov <length, <1     ; use empty core as pointer to self
       spl      @0,  bbb

inner  mov <length, <1
       spl      @0,  ccc

       mov      #0,  inner+length
       jmp   inner, <inner+1

end boot
` },
    b: { name: "Medusa's v7X", src: `;redcode quiet
;name Medusa's v7X
;author W. Mintardjo
;strategy Medusa's is based on Agony 2.4b which was a cmp-scanner with
;strategy SPL carpet bombing
;strategy Submitted: Fri May 14 11:03:42 PDT 1993
;assert 1
CDIST   equ 12
IVAL    equ 28
FIRST   equ (scan-OFFSET+IVAL)
OFFSET  equ 5324
n       equ 1

redo    mov #CDIST+n,count
scan    sub data,@split
comp    cmp FIRST-CDIST,FIRST
        slt #data-comp+1+CDIST+1+n,@split
        djn scan,<FIRST+163
        mov jump,@comp
split   mov bomb,<comp
count   djn split,#CDIST+n
        add #CDIST+n,@split
        jmz redo,redo-2
bomb    spl 0, <0-IVAL+1
incr    mov data, <count
jump    jmp incr, <0-IVAL+1
data    DAT <0-IVAL, <0-IVAL

        end comp
` },
  },
  {
    label: "Stormbringer vs Blur '88",
    a: { name: "Stormbringer", src: `;redcode
;name +0 Stormbringer
;strategy optimized Imprimis 3
;author D.Nabutovsky, P.Kline
;assert CORESIZE==8000
d        equ 2667
r        equ 1333
datzero  equ (inc-5)

inc      dat #0-2365,#2365
dwarf    spl 0
loop     mov <cnt-2365-2,<cnt+2365-1
         add inc,loop
cnt      djn loop,<5061

datz1   dat #0
        dat #0
        dat #0
        dat #0
        dat #0
        dat #0
        dat #0
        dat #0
        dat #0
        dat #0
        dat #0
        dat #0
        dat #0
        dat #0
        dat #0
        dat #0
        dat #0
        dat #0
        dat #0
        dat #0
        dat #0
        dat #0
        dat #0
        dat #0
        dat #0
        dat #0
        dat #0
        dat #0
        dat #0
rf34    dat #5635,#2365
        spl 0
        mov <5635,<2366
        add 7997,7999
        djn 7998,<5061
datz2   dat #0
        dat #0
        dat #0
        dat #0
        dat #0
        dat #0
        dat #0
        dat #0
        dat #0
        dat #0
rf49    dat #5635,#2365
        spl 0
        mov <5635,<2366
        add 7997,7999
        djn 7998,<5061
datz3   dat #0
        dat #0
        dat #0
        dat #0
        dat #0
        dat #0

start: spl 32
spl 1
spl 16
spl 8
spl 4
spl 2
jmp i+d*0
jmp i+d*1
spl 2
jmp i+d*2
jmp i+d*3
spl 4
spl 2
jmp i+d*4
jmp i+d*5
spl 2
jmp i+d*6
jmp i+d*7
spl 8
spl 4
spl 2
jmp i+d*8
jmp dwarf
spl 2
jmp dwarf+3
jmp dwarf+2
spl 4
spl 2
jmp dwarf+1
jmp dwarf
spl 2
jmp <0, dwarf+4
jmp <0, dwarf+2

        DAT #0
        DAT #0
        DAT #0
        DAT #0
        DAT #0
        DAT #0

i       mov 0,2667

end start
` },
    b: { name: "Blur '88", src: `;redcode
;name Blur '88
;author Anton Marsden
;strategy Carpet goes backwards
;assert CORESIZE==8000

step EQU 70

top:  mov bomb,<ptr
a:    add inc,scan
scan: cmp -3*step+5,-3*step
      mov scan,@-3
      jmn top,@-3
bomb: spl 0,<1-step
      mov inc,<bomb-2
      djn -1,@-1-step
inc:  dat <-step,<-step
ptr:  dat #0,#-2*step

END scan
` },
  },
];
