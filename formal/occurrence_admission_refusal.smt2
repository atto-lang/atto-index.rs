; Abstract bounded admission/refusal model; not implementation refinement.
(set-logic QF_LIA)
(declare-const pathOk Bool)
(declare-const nominalOk Bool)
(declare-const transitionOk Bool)
(declare-const issued Int)
(declare-const limit Int)
(declare-const occupied Int)
(declare-const capacity Int)
(declare-const outstanding Int)
(declare-const origin Int)
(assert (and (<= 1 capacity) (<= capacity 4) (<= 1 limit)
             (<= 0 issued) (<= issued limit) (<= 0 outstanding)
             (<= outstanding occupied) (<= occupied capacity)
             (<= occupied issued)))
(define-fun accept () Bool (and pathOk nominalOk transitionOk (< issued limit) (< occupied capacity)))
(define-fun issuedNext () Int (ite accept (+ issued 1) issued))
(define-fun occupiedNext () Int (ite accept (+ occupied 1) occupied))
(define-fun outstandingNext () Int (ite accept (+ outstanding 1) outstanding))
(define-fun callerOwnsNext () Bool (not accept))
(define-fun ledgerOwnsNext () Bool accept)
(define-fun returnedOrigin () Int origin)
; Refusal must not change accounting.
(push) (assert (and (not accept) (or (not (= issuedNext issued)) (not (= occupiedNext occupied)) (not (= outstandingNext outstanding))))) (check-sat) (pop)
; Exactly one owner of the candidate after either outcome.
(push) (assert (= callerOwnsNext ledgerOwnsNext)) (check-sat) (pop)
; Admission conserves outstanding responsibilities including the incoming one.
(push) (assert (not (= (+ outstandingNext (ite callerOwnsNext 1 0)) (+ outstanding 1)))) (check-sat) (pop)
; Successful issue stays within sequence and capacity limits.
(push) (assert (or (> issuedNext limit) (> occupiedNext capacity) (> outstandingNext occupiedNext))) (check-sat) (pop)
; Invalid, exhausted or failed transition never admits.
(push) (assert (and accept (or (not pathOk) (not nominalOk) (not transitionOk) (>= issued limit) (>= occupied capacity)))) (check-sat) (pop)
; Refusal retains the symbolic origin identity (axiomatized in model).
(push) (assert (and (not accept) (not (= returnedOrigin origin)))) (check-sat) (pop)
; Nonvacuity: admissible case, capacity refusal, sequence refusal.
(push) (assert accept) (check-sat) (pop)
(push) (assert (and pathOk nominalOk transitionOk (< issued limit) (= occupied capacity) (not accept))) (check-sat) (pop)
(push) (assert (and pathOk nominalOk transitionOk (= issued limit) (< occupied capacity) (not accept))) (check-sat) (pop)
; Negative control: a lossy refusal drops the caller's incoming obligation.
(push) (assert (and (not accept) (not (= outstandingNext (+ outstanding 1))))) (check-sat) (pop)
