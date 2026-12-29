; Abstract exact multiset rollup under valid ABORT-policy writes.
; This is not a proof of the SQLite trigger implementation.
(set-logic QF_LIA)
(declare-const a Int)
(declare-const b Int)
(declare-const n Int)
(declare-const cap Int)
(assert (and (>= a 0) (>= b 0) (= n (+ a b)) (= cap 9223372036854775807) (<= n cap)))
; Insertion into one unit preserves exact aggregate.
(push)
(assert (< n cap))
(assert (not (= (+ n 1) (+ (+ a 1) b))))
(check-sat)
(pop)
; Deletion never underflows if the unit actually contains the fact.
(push)
(assert (> a 0))
(assert (or (< (- n 1) 0) (not (= (- n 1) (+ (- a 1) b)))))
(check-sat)
(pop)
; Cascading removal of one unit retains the other unit's count.
(push)
(assert (not (= (- n a) b)))
(check-sat)
(pop)
; No positive count means no facts anywhere.
(push)
(assert (not (= (= n 0) (and (= a 0) (= b 0)))))
(check-sat)
(pop)
; Move one occurrence between units does not change the count.
(push)
(assert (> a 0))
(assert (not (= (+ (- a 1) (+ b 1)) n)))
(check-sat)
(pop)
; An admitted increment cannot exceed signed SQLite integer capacity.
(push)
(assert (< n cap))
(assert (> (+ n 1) cap))
(check-sat)
(pop)
; Mutant: missing delete trigger leaves a stale nonzero count.
(push)
(assert (> a 0))
(assert (not (= n (+ (- a 1) b))))
(check-sat)
(pop)
; Mutant: old-generation count cannot describe a newly committed insertion.
(push)
(assert (< n cap))
(assert (not (= n (+ (+ a 1) b))))
(check-sat)
(pop)
