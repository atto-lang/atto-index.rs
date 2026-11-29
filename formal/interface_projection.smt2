; Abstract fixed-width tuple encoding, NOT a SHA-256 injectivity proof.
(set-logic QF_BV)
(declare-const a_type (_ BitVec 1))
(declare-const b_type (_ BitVec 1))
(declare-const a_mut (_ BitVec 1))
(declare-const b_mut (_ BitVec 1))
(declare-const a_ret (_ BitVec 2))
(declare-const b_ret (_ BitVec 2))
(declare-const a_order (_ BitVec 1))
(declare-const b_order (_ BitVec 1))
(declare-const a_body (_ BitVec 8))
(declare-const b_body (_ BitVec 8))
(declare-const a_config (_ BitVec 8))
(declare-const b_config (_ BitVec 8))
(define-fun a () (_ BitVec 5) (concat a_type (concat a_mut (concat a_ret a_order))))
(define-fun b () (_ BitVec 5) (concat b_type (concat b_mut (concat b_ret b_order))))
; Equal material implies equal modeled fields.
(push) (assert (= a b)) (assert (or (distinct a_type b_type) (distinct a_mut b_mut) (distinct a_ret b_ret) (distinct a_order b_order))) (check-sat) (pop)
; Omitting parameter ordinal permits collision of material, even before hashing.
(push) (assert (= (concat a_type (concat a_mut a_ret)) (concat b_type (concat b_mut b_ret)))) (assert (distinct a_order b_order)) (check-sat) (pop)
; Interface equality cannot establish body/configuration equality.
(push) (assert (= a b)) (assert (distinct a_body b_body)) (check-sat) (pop)
(push) (assert (= a b)) (assert (distinct a_config b_config)) (check-sat) (pop)
; Nonvacuity: all fields and body/configuration can agree.
(push) (assert (= a b)) (assert (= a_body b_body)) (assert (= a_config b_config)) (check-sat) (pop)
