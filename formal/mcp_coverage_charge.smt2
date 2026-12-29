; Abstract shared typed row preflight: integer allowance, no Rust correspondence.
(set-logic QF_LIA)
(declare-const s Int)
(declare-const r Int)
(declare-const c Int)
(declare-const d Int)
(declare-const exhausted Bool)
(assert (and (<= 0 s) (<= 0 r) (<= 0 c) (<= 0 d)))
(define-fun admit ((s Int) (r Int) (c Int) (e Bool)) Bool
  (and (not e) (<= c s) (<= c r)))
(define-fun ns ((s Int) (r Int) (c Int) (e Bool)) Int
  (ite (admit s r c e) (- s c) s))
(define-fun nr ((s Int) (r Int) (c Int) (e Bool)) Int
  (ite (admit s r c e) (- r c) r))
(define-fun ne ((s Int) (r Int) (c Int) (e Bool)) Bool
  (or e (and (<= c s) (> c r))))
; Admitted rows never exceed either allowance.
(push) (assert (admit s r c exhausted)) (assert (or (< (ns s r c exhausted) 0) (< (nr s r c exhausted) 0))) (check-sat) (pop)
; Rejecting a row preserves both allowances.
(push) (assert (not (admit s r c exhausted))) (assert (or (distinct s (ns s r c exhausted)) (distinct r (nr s r c exhausted)))) (check-sat) (pop)
; Exact fit of both budgets admits the row.
(push) (assert (not exhausted)) (assert (= s r c)) (assert (not (and (admit s r c exhausted) (= (ns s r c exhausted) 0) (= (nr s r c exhausted) 0)))) (check-sat) (pop)
; A request-budget rejection cannot admit a later row, even after statement reset.
(push) (assert (<= c s)) (assert (> c r)) (assert (admit s r d (ne s r c exhausted))) (check-sat) (pop)
; Two admitted statements share the remaining request allowance.
(push) (assert (admit s r c exhausted)) (assert (admit s (nr s r c exhausted) d (ne s r c exhausted))) (assert (> (+ c d) r)) (check-sat) (pop)
; Positive admission witness.
(push) (assert (not exhausted)) (assert (= s r c 1)) (assert (admit s r c exhausted)) (check-sat) (pop)
; Request budget is independently binding.
(push) (assert (not exhausted)) (assert (<= c s)) (assert (> c r)) (assert (ne s r c exhausted)) (check-sat) (pop)
; Mutant ignoring request allowance accepts an over-budget row.
(push) (assert (not exhausted)) (assert (<= c s)) (assert (> c r)) (check-sat) (pop)
; Mutant resetting request allowance between statements admits excess total.
(push) (assert (not exhausted)) (assert (admit s r c exhausted)) (assert (admit s r d exhausted)) (assert (> (+ c d) r)) (check-sat) (pop)
