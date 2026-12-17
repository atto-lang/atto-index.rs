; Abstract grouped publication with one changing unit and an unchanged remainder.
; Assumes exact prior aggregate and a serialized writer, not SQL refinement.
(set-logic QF_LIA)
(declare-const old Int)
(declare-const fresh Int)
(declare-const rest Int)
(declare-const total Int)
(declare-const generation Int)
(declare-const expected Int)
(declare-const changed Bool)
(declare-const failure Bool)
(define-fun cap () Int 9223372036854775807)
(assert (and (>= old 0) (>= fresh 0) (>= rest 0)
             (= total (+ old rest)) (<= total cap)
             (>= generation 0) (<= generation cap)))
; An unchanged unit has an unchanged projection. The converse need not hold.
(assert (=> (not changed) (= old fresh)))
(define-fun candidate () Int (+ (- total old) fresh))
(define-fun commit () Bool (and (= expected generation) changed (not failure)
                                (< generation cap) (<= candidate cap)))
(define-fun post_total () Int (ite commit candidate total))
(define-fun post_unit () Int (ite commit fresh old))
(define-fun post_generation () Int (ite commit (+ generation 1) generation))
; 1. Exact aggregate survives accepted and rejected transitions.
(push) (assert (not (= post_total (+ post_unit rest)))) (check-sat) (pop)
; 2. Arithmetic never leaves SQLite's signed nonnegative range.
(push) (assert (or (< post_total 0) (> post_total cap))) (check-sat) (pop)
; 3. A stale writer changes neither fact count nor generation.
(push) (assert (distinct expected generation))
(assert (or (distinct post_unit old) (distinct post_total total) (distinct post_generation generation))) (check-sat) (pop)
; 4. Failure after staged mutations has no observable effect.
(push) (assert failure)
(assert (or (distinct post_unit old) (distinct post_total total) (distinct post_generation generation))) (check-sat) (pop)
; 5. No-op or exhausted generation cannot advance.
(push) (assert (or (not changed) (= generation cap)))
(assert (distinct post_generation generation)) (check-sat) (pop)
; 6. A committed mutation advances exactly once, within range.
(push) (assert commit) (assert (or (distinct post_generation (+ generation 1)) (> post_generation cap))) (check-sat) (pop)
; 7. Counterexample: publishing only the new contribution erases the remainder.
(push) (assert commit) (assert (> rest 0)) (assert (distinct fresh post_total)) (check-sat) (pop)
; 8. Counterexample: a stale writer would be accepted if the generation fence were removed.
(push) (assert (and (distinct expected generation) changed (not failure) (< generation cap) (<= candidate cap)))
(assert (distinct candidate total)) (check-sat) (pop)
