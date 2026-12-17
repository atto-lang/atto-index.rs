; Abstract serialized immediate transactions; identity hashes are opaque labels.
; Models two contenders prepared at one generation and no-op/failure handling.
(set-logic QF_BV)
(declare-const g (_ BitVec 64))
(declare-const baseA (_ BitVec 64))
(declare-const baseB (_ BitVec 64))
(declare-const validA Bool)
(declare-const validB Bool)
(declare-const changedA Bool)
(declare-const changedB Bool)
(declare-const commitA Bool)
(declare-const commitB Bool)
(assert (bvsge g #x0000000000000000))
(define-fun maxg () (_ BitVec 64) #x7fffffffffffffff)
(define-fun one () (_ BitVec 64) #x0000000000000001)
(define-fun admitA () Bool (and (= g baseA) (or (not changedA) (distinct g maxg)) validA commitA))
(define-fun afterA () (_ BitVec 64) (ite (and admitA changedA) (bvadd g one) g))
(define-fun admitB () Bool (and (= afterA baseB) (or (not changedB) (distinct afterA maxg)) validB commitB))
(define-fun afterB () (_ BitVec 64) (ite (and admitB changedB) (bvadd afterA one) afterA))
; A stale contender with the same expected generation cannot commit after a change.
(push) (assert (= baseA baseB)) (assert admitA) (assert changedA) (assert admitB) (check-sat) (pop)
; Failure/no-op cannot alter generation, and successful commits never wrap or decrease it.
(push) (assert (or (not admitA) (not changedA))) (assert (distinct afterA g)) (check-sat) (pop)
(push) (assert (bvslt afterB g)) (check-sat) (pop)
(push) (assert (= g maxg)) (assert (or (and admitA changedA) (and admitB changedB))) (check-sat) (pop)
; Mutation: omitting CAS allows stale B admission after A changes state.
(push) (assert (= baseA baseB)) (assert admitA) (assert changedA) (assert validB) (assert commitB) (assert (distinct afterA maxg)) (check-sat) (pop)
; Mutation: unchecked increment wraps at the signed maximum.
(push) (assert (= g maxg)) (assert (bvslt (bvadd g one) g)) (check-sat) (pop)
; Nonvacuity: a no-op first writer may leave the second eligible.
(push) (assert (= baseA baseB)) (assert admitA) (assert (not changedA)) (assert admitB) (assert changedB) (check-sat) (pop)
; Both contenders may observe an unchanged exhausted generation.
(push) (assert (= g maxg)) (assert admitA) (assert admitB) (check-sat) (pop)
