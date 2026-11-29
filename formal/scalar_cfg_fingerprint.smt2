; Bounded abstract rank/operand material, not a proof of SHA-256 or JS.
(set-logic QF_BV)
(declare-const r0 (_ BitVec 2))
(declare-const r1 (_ BitVec 2))
(declare-const r2 (_ BitVec 2))
(assert (and (bvult r0 #b11) (bvult r1 #b11) (bvult r2 #b11) (distinct r0 r1 r2)))
(define-fun rank ((x (_ BitVec 2))) (_ BitVec 2) (ite (= x #b00) r0 (ite (= x #b01) r1 r2)))
(declare-const a (_ BitVec 2))
(declare-const b (_ BitVec 2))
(declare-const c (_ BitVec 2))
(declare-const d (_ BitVec 2))
(assert (and (bvult a #b11) (bvult b #b11) (bvult c #b11) (bvult d #b11)))
; Equal ordered edge material implies equal ordered endpoints.
(push) (assert (= (concat (rank a) (rank b)) (concat (rank c) (rank d)))) (assert (or (distinct a c) (distinct b d))) (check-sat) (pop)
; Swapping distinct branch arms cannot preserve ordered material.
(push) (assert (distinct a b)) (assert (= (concat (rank a) (rank b)) (concat (rank b) (rank a)))) (check-sat) (pop)
; Treating a branch as an unordered edge set loses information.
(push) (assert (distinct a b)) (assert (= a d)) (assert (= b c)) (check-sat) (pop)
; Two different literals remain distinct before hashing.
(declare-const l0 (_ BitVec 64))
(declare-const l1 (_ BitVec 64))
(push) (assert (= (concat (rank a) l0) (concat (rank a) l1))) (assert (distinct l0 l1)) (check-sat) (pop)
; Omitting the literal admits different values; no semantic equivalence.
(push) (assert (distinct l0 l1)) (check-sat) (pop)
; Nonvacuity of the rank encoding.
(push) (assert (= a c)) (assert (= b d)) (assert (distinct a b)) (check-sat) (pop)
