; Abstract atomic reader permit transition, not Rust or process-tree proof.
(set-logic QF_LIA)
(declare-const n Int)
(declare-const k Int)
(declare-const release Bool)
(assert (and (<= 0 n 16) (<= 0 k n)))
(define-fun acquire ((x Int)) Int (ite (< x 16) (+ x 1) x))
(define-fun drop-owned ((x Int)) Int (ite (> x 0) (- x 1) x))
; Acquisition preserves capacity.
(push) (assert (not (<= 0 (acquire n) 16))) (check-sat) (pop)
; Capacity rejection preserves state.
(push) (assert (= n 16)) (assert (distinct (acquire n) n)) (check-sat) (pop)
; An owned permit implies a positive count, so release cannot underflow.
(push) (assert (> k 0)) (assert (< (- n 1) 0)) (check-sat) (pop)
; Successful acquisition followed by exactly one release restores count.
(push) (assert (< n 16)) (assert (distinct (drop-owned (acquire n)) n)) (check-sat) (pop)
; Two serial acquisitions never exceed capacity.
(push) (assert (> (acquire (acquire n)) 16)) (check-sat) (pop)
; Positive control at exact capacity boundary.
(push) (assert (= n 15)) (assert (= (acquire n) 16)) (check-sat) (pop)
; Mutant unconditional increment exceeds capacity.
(push) (assert (> (+ n 1) 16)) (check-sat) (pop)
; Mutant double release can underflow.
(push) (assert (= k 1)) (assert (< (- n 2) 0)) (check-sat) (pop)
