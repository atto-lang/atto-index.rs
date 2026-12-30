; Canonical binary opcode projection: eq/ne share tokens across operand types.
; Prove the typed projection retains the original operation identity.
(set-logic QF_LIA)
(declare-const a Int)
(declare-const b Int)
(define-fun valid ((x Int)) Bool (and (<= 0 x) (< x 13)))
; 0..3 checked arithmetic, 4..9 integer comparisons,
; 10..12 Boolean equality, inequality and XOR.
(define-fun token ((x Int)) Int
  (ite (= x 10) 4 (ite (= x 11) 5 x)))
(define-fun operand ((x Int)) Int (ite (>= x 10) 1 0))
(define-fun result ((x Int)) Int (ite (< x 4) 0 1))
(assert (valid a))
(assert (valid b))
(assert (distinct a b))
(push)
(assert (= (token a) (token b)))
(assert (= (operand a) (operand b)))
(assert (= (result a) (result b)))
(check-sat)
(pop)
; Negative control: erasing the operand type loses int/bool equality identity.
(push)
(assert (= (token a) (token b)))
(assert (= (result a) (result b)))
(check-sat)
(pop)
; Negative control: collapsing greater-than to less-than loses identity.
(define-fun broken ((x Int)) Int (ite (= x 8) 6 (token x)))
(push)
(assert (= (broken a) (broken b)))
(assert (= (operand a) (operand b)))
(assert (= (result a) (result b)))
(check-sat)
(pop)
