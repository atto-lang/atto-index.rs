; Abstract no-clobber publication model. Assumes atomic hard-link semantics,
; trusted destination parent, and no external deletions between attempts.
(set-logic QF_LIA)
(declare-const initial Int)
(assert (or (= initial 0) (= initial 1))) ; absent / preexisting
(declare-const acceptedA Bool)
(declare-const acceptedB Bool)
(declare-const completeA Bool)
(declare-const completeB Bool)
(declare-const sealedA Bool)
(declare-const sealedB Bool)
(declare-const receiptA Bool)
(declare-const receiptB Bool)
(declare-const noSidecarA Bool)
(declare-const noSidecarB Bool)
(define-fun readyA () Bool (and acceptedA completeA sealedA receiptA noSidecarA))
(define-fun readyB () Bool (and acceptedB completeB sealedB receiptB noSidecarB))
(define-fun afterA () Int (ite (and (= initial 0) readyA) 2 initial))
(define-fun afterB () Int (ite (and (= afterA 0) readyB) 3 afterA))
; Existing entry never overwritten.
(push) (assert (= initial 1)) (assert (not (= afterB 1))) (check-sat) (pop)
; A published winner cannot be replaced by B.
(push) (assert (= afterA 2)) (assert (not (= afterB 2))) (check-sat) (pop)
; No unready publisher may become visible.
(push) (assert (or (and (= afterB 2) (not readyA)) (and (= afterB 3) (not readyB)))) (check-sat) (pop)
; If initially absent, visibility is equivalent to at least one ready publisher.
(push) (assert (= initial 0)) (assert (not (= (not (= afterB 0)) (or readyA readyB)))) (check-sat) (pop)
; Nonvacuity: both publishers ready, first wins.
(push) (assert (= initial 0)) (assert readyA) (assert readyB) (assert (= afterB 2)) (check-sat) (pop)
; Nonvacuity: second wins if first is unready.
(push) (assert (= initial 0)) (assert (not readyA)) (assert readyB) (assert (= afterB 3)) (check-sat) (pop)
