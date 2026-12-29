; Abstract cache invalidation planning law, not a production cache or hash proof.
; A changed endpoint represents any change in its independently pinned source, producer or fact identity.
; A changed global context represents a change in shared schema, comparison policy or configuration.
(set-logic QF_LIA)
(declare-const n Int)
(declare-const context_changed Bool)
(assert (<= 3 n 9))
(declare-const c0 Bool)
(declare-const c1 Bool)
(declare-const c2 Bool)
(declare-const c3 Bool)
(declare-const c4 Bool)
(declare-const c5 Bool)
(declare-const c6 Bool)
(declare-const c7 Bool)
(declare-const c8 Bool)
(define-fun changed () Int (+ (ite (and (< 0 n) c0) 1 0) (ite (and (< 1 n) c1) 1 0) (ite (and (< 2 n) c2) 1 0) (ite (and (< 3 n) c3) 1 0) (ite (and (< 4 n) c4) 1 0) (ite (and (< 5 n) c5) 1 0) (ite (and (< 6 n) c6) 1 0) (ite (and (< 7 n) c7) 1 0) (ite (and (< 8 n) c8) 1 0)))
(define-fun stale () Int (+ (ite (and (< 1 n) (or context_changed c0 c1)) 1 0) (ite (and (< 2 n) (or context_changed c0 c2)) 1 0) (ite (and (< 3 n) (or context_changed c0 c3)) 1 0) (ite (and (< 4 n) (or context_changed c0 c4)) 1 0) (ite (and (< 5 n) (or context_changed c0 c5)) 1 0) (ite (and (< 6 n) (or context_changed c0 c6)) 1 0) (ite (and (< 7 n) (or context_changed c0 c7)) 1 0) (ite (and (< 8 n) (or context_changed c0 c8)) 1 0) (ite (and (< 2 n) (or context_changed c1 c2)) 1 0) (ite (and (< 3 n) (or context_changed c1 c3)) 1 0) (ite (and (< 4 n) (or context_changed c1 c4)) 1 0) (ite (and (< 5 n) (or context_changed c1 c5)) 1 0) (ite (and (< 6 n) (or context_changed c1 c6)) 1 0) (ite (and (< 7 n) (or context_changed c1 c7)) 1 0) (ite (and (< 8 n) (or context_changed c1 c8)) 1 0) (ite (and (< 3 n) (or context_changed c2 c3)) 1 0) (ite (and (< 4 n) (or context_changed c2 c4)) 1 0) (ite (and (< 5 n) (or context_changed c2 c5)) 1 0) (ite (and (< 6 n) (or context_changed c2 c6)) 1 0) (ite (and (< 7 n) (or context_changed c2 c7)) 1 0) (ite (and (< 8 n) (or context_changed c2 c8)) 1 0) (ite (and (< 4 n) (or context_changed c3 c4)) 1 0) (ite (and (< 5 n) (or context_changed c3 c5)) 1 0) (ite (and (< 6 n) (or context_changed c3 c6)) 1 0) (ite (and (< 7 n) (or context_changed c3 c7)) 1 0) (ite (and (< 8 n) (or context_changed c3 c8)) 1 0) (ite (and (< 5 n) (or context_changed c4 c5)) 1 0) (ite (and (< 6 n) (or context_changed c4 c6)) 1 0) (ite (and (< 7 n) (or context_changed c4 c7)) 1 0) (ite (and (< 8 n) (or context_changed c4 c8)) 1 0) (ite (and (< 6 n) (or context_changed c5 c6)) 1 0) (ite (and (< 7 n) (or context_changed c5 c7)) 1 0) (ite (and (< 8 n) (or context_changed c5 c8)) 1 0) (ite (and (< 7 n) (or context_changed c6 c7)) 1 0) (ite (and (< 8 n) (or context_changed c6 c8)) 1 0) (ite (and (< 8 n) (or context_changed c7 c8)) 1 0)))
(define-fun pairs ((x Int)) Int (ite (= x 0) 0 (ite (= x 1) 0 (ite (= x 2) 1 (ite (= x 3) 3 (ite (= x 4) 6 (ite (= x 5) 10 (ite (= x 6) 15 (ite (= x 7) 21 (ite (= x 8) 28 36))))))))))
(define-fun expected () Int (ite context_changed (pairs n) (- (pairs n) (pairs (- n changed)))))
; Exact cardinality for every 3..9 producer inventory and every change subset.
(push) (assert (distinct stale expected)) (check-sat) (pop)
; No endpoint changes and identical context retain all pairs.
(push) (assert (not context_changed)) (assert (= changed 0)) (assert (distinct stale 0)) (check-sat) (pop)
; One changed endpoint invalidates exactly n-1 pairs.
(push) (assert (not context_changed)) (assert (= changed 1)) (assert (distinct stale (- n 1))) (check-sat) (pop)
; Shared context change invalidates every pair.
(push) (assert context_changed) (assert (distinct stale (pairs n))) (check-sat) (pop)
; All endpoints changed invalidates all pairs even if shared context is unchanged.
(push) (assert (not context_changed)) (assert (= changed n)) (assert (distinct stale (pairs n))) (check-sat) (pop)
; Mutant: invalidating only pairs of changed endpoints misses cross-boundary pairs.
(push) (assert (not context_changed)) (assert (= changed 1)) (assert (distinct stale (pairs changed))) (check-sat) (pop)
; Mutant: ignoring global context admits stale results.
(push) (assert context_changed) (assert (= changed 0)) (assert (> stale 0)) (check-sat) (pop)
