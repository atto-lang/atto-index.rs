; Abstract snapshot receipt identity. Nonnegative generations can repeat after rebuild.
; Assumes publication updates facts and totals atomically within an incarnation.
(set-logic QF_LIA)
(declare-const reader_inc Int)
(declare-const reader_gen Int)
(declare-const summary_inc Int)
(declare-const summary_gen Int)
(declare-const reader_count Int)
(declare-const summary_count Int)
(assert (and (>= reader_inc 0) (>= summary_inc 0) (>= reader_gen 0)
             (>= summary_gen 0) (>= reader_count 0) (>= summary_count 0)))
; Within one trusted incarnation, one generation identifies one committed state.
(assert (=> (and (= reader_inc summary_inc) (= reader_gen summary_gen)) (= reader_count summary_count)))
(define-fun admitted () Bool (and (= reader_inc summary_inc) (= reader_gen summary_gen)))
(push) (assert admitted) (assert (distinct reader_count summary_count)) (check-sat) (pop)
(push) (assert admitted) (assert (distinct reader_inc summary_inc)) (check-sat) (pop)
(push) (assert admitted) (assert (distinct reader_gen summary_gen)) (check-sat) (pop)
; Mutation: generation-only matching admits a stale summary after rebuild.
(push) (assert (= reader_gen summary_gen)) (assert (distinct reader_inc summary_inc))
(assert (distinct reader_count summary_count)) (check-sat) (pop)
; Mutation: incarnation-only matching admits a stale summary after publication.
(push) (assert (= reader_inc summary_inc)) (assert (distinct reader_gen summary_gen))
(assert (distinct reader_count summary_count)) (check-sat) (pop)
