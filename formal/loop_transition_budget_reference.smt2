; Bounded reference for unsigned counter and transition budget.
; Not a proof of production lowering or resource isolation.
(set-logic QF_BV)
(declare-const n (_ BitVec 8))
(declare-const fuel (_ BitVec 8))
(declare-const a (_ BitVec 64))
(declare-const b (_ BitVec 64))
(define-fun allowed () Bool (and (bvugt n #x00) (bvugt fuel #x00)))
(push)(assert allowed)(assert (not (bvult (bvsub n #x01) n)))(check-sat)(pop)
(push)(assert allowed)(assert (not (bvult (bvsub fuel #x01) fuel)))(check-sat)(pop)
(push)(assert (= n #x00))(assert allowed)(check-sat)(pop)
(push)(assert (= fuel #x00))(assert allowed)(check-sat)(pop)
(push)(assert allowed)(assert (distinct a b))(check-sat)(pop)
(push)(assert (= fuel #x00))(assert (bvugt n #x00))(check-sat)(pop)
