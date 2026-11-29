; Finite abstract edge sets. No assumption that the recorder is complete.
(set-logic QF_BV)
(declare-const recorded (_ BitVec 64))
(declare-const emitted (_ BitVec 64))
(declare-const actual (_ BitVec 64))
(assert (= emitted recorded))
(assert (= (bvand recorded actual) recorded))
; Exact declared projection cannot omit or add a recorded edge.
(push) (assert (not (= (bvand recorded (bvnot emitted)) #x0000000000000000))) (check-sat) (pop)
(push) (assert (not (= (bvand emitted (bvnot recorded)) #x0000000000000000))) (check-sat) (pop)
; Exact projection does not prove completeness of the recorder.
(push) (assert (not (= actual emitted))) (check-sat) (pop)
; Nonvacuity: a nonempty complete graph is also admitted.
(push) (assert (= actual emitted)) (assert (not (= emitted #x0000000000000000))) (check-sat) (pop)
