; Abstract synchronous request charge state machine, not Rust correspondence.
(set-logic QF_LIA)
(declare-const cap Int)
(declare-const rem Int)
(declare-const cost Int)
(declare-const cost2 Int)
(declare-const exhausted Bool)
(assert (and (<= 0 rem cap) (<= 0 cost) (<= 0 cost2)))
(define-fun admit ((e Bool) (r Int) (c Int)) Bool (and (not e) (<= c r)))
(define-fun next-rem ((e Bool) (r Int) (c Int)) Int (ite (admit e r c) (- r c) r))
(define-fun next-exhausted ((e Bool) (r Int) (c Int)) Bool (or e (> c r)))
; Range preservation.
(push) (assert (not (<= 0 (next-rem exhausted rem cost) cap))) (check-sat) (pop)
; Rejected charges preserve the remaining allowance.
(push) (assert (not (admit exhausted rem cost))) (assert (distinct rem (next-rem exhausted rem cost))) (check-sat) (pop)
; Exhaustion is absorbing for subsequent charges.
(push) (assert (next-exhausted exhausted rem cost)) (assert (admit (next-exhausted exhausted rem cost) (next-rem exhausted rem cost) cost2)) (check-sat) (pop)
; Two accepted charges compose to one mathematical debit.
(push) (assert (admit exhausted rem cost)) (assert (admit (next-exhausted exhausted rem cost) (next-rem exhausted rem cost) cost2)) (assert (distinct (next-rem (next-exhausted exhausted rem cost) (next-rem exhausted rem cost) cost2) (- rem (+ cost cost2)))) (check-sat) (pop)
; Exact-fit charges are admitted and leave zero.
(push) (assert (not exhausted)) (assert (= cost rem)) (assert (not (and (admit exhausted rem cost) (= (next-rem exhausted rem cost) 0)))) (check-sat) (pop)
; Any admitted pair is within original capacity.
(push) (assert (admit exhausted rem cost)) (assert (admit (next-exhausted exhausted rem cost) (next-rem exhausted rem cost) cost2)) (assert (> (+ cost cost2) cap)) (check-sat) (pop)
; Nonvacuity: exact-fit acceptance and over-budget rejection.
(push) (assert (not exhausted)) (assert (= cap 8)) (assert (= rem 8)) (assert (= cost 8)) (assert (admit exhausted rem cost)) (check-sat) (pop)
(push) (assert (not exhausted)) (assert (> cost rem)) (assert (next-exhausted exhausted rem cost)) (check-sat) (pop)
; Mutant: per-statement reset permits cumulative overrun.
(push) (assert (not exhausted)) (assert (= rem cap)) (assert (admit exhausted rem cost)) (assert (admit exhausted cap cost2)) (assert (> (+ cost cost2) cap)) (check-sat) (pop)
; Mutant: clearing exhaustion admits another charge after rejection.
(push) (assert (not exhausted)) (assert (> cost rem)) (assert (admit false rem cost2)) (check-sat) (pop)
