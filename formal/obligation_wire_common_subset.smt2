; Bounded dense/sparse common-subset normalization laws.
; Abstract record model: not compiler, wire parser or storage refinement.
(set-logic QF_BV)
; Parent node kind: 0 STEP, 1 recoverable event, 2 transfer, 3 other terminal.
(declare-const kind (_ BitVec 2))
; Dense action: 0 PASS, 1 ISSUE, 2 TRANSFER, 3 inherited terminal,
; 4 CLAIM, 5 DISCHARGE, 6 TRAP, 7 invalid.
(declare-const dense (_ BitVec 3))
; Sparse representation: 0 absent, 1 slot, 2 transfer, 3 claim,
; 4 discharge, 5 unsupported trap, 6/7 invalid.
(declare-const sparse (_ BitVec 3))
(define-fun common-valid () Bool
  (or (and (= kind #b00) (or (= dense #b000) (= dense #b100) (= dense #b101)))
      (and (= kind #b01) (= dense #b001))
      (and (= kind #b10) (= dense #b010))
      (and (= kind #b11) (= dense #b011))))
(define-fun encode () (_ BitVec 3)
  (ite (= dense #b001) #b001
  (ite (= dense #b010) #b010
  (ite (= dense #b100) #b011
  (ite (= dense #b101) #b100
  (ite (= dense #b110) #b101 #b000))))))
(define-fun decode ((s (_ BitVec 3))) (_ BitVec 3)
  (ite (= s #b001) #b001
  (ite (= s #b010) #b010
  (ite (= s #b011) #b100
  (ite (= s #b100) #b101
  (ite (and (= s #b000) (= kind #b11)) #b011
  (ite (and (= s #b000) (= kind #b00)) #b000 #b111)))))))
(define-fun sparse-valid () Bool
  (or (and (= kind #b00) (or (= sparse #b000) (= sparse #b011) (= sparse #b100)))
      (and (= kind #b01) (= sparse #b001))
      (and (= kind #b10) (= sparse #b010))
      (and (= kind #b11) (= sparse #b000))))
; Dense common actions round-trip via sparse record and exact parent kind.
(push)
(assert common-valid)
(assert (distinct (decode encode) dense))
(check-sat)
(pop)
; A sparse event may not disappear into an implicit PASS.
(push)
(assert sparse-valid)
(assert (= kind #b01))
(assert (distinct sparse #b001))
(check-sat)
(pop)
; A transfer needs explicit slot selection.
(push)
(assert sparse-valid)
(assert (= kind #b10))
(assert (= sparse #b000))
(check-sat)
(pop)
; TRAP is outside the sparse format; do not silently rewrite it.
(push)
(assert (= dense #b110))
(assert common-valid)
(check-sat)
(pop)
(push)
(assert sparse-valid)
(assert (= sparse #b101))
(check-sat)
(pop)
; Nonvacuity: valid issue, inherited terminal, unsupported trap mutant.
(push)
(assert common-valid)
(assert (= dense #b001))
(assert (= (decode encode) dense))
(check-sat)
(pop)
(push)
(assert common-valid)
(assert (= kind #b11))
(assert (= encode #b000))
(check-sat)
(pop)
(push)
(assert (= kind #b00))
(assert (= dense #b110))
(assert (distinct (decode #b000) dense))
(check-sat)
(pop)
