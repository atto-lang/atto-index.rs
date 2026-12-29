; Abstract atomic publication transition; not a proof of Rust/SQLite refinement.
; Expected answers: unsat x6, sat x2. Cache state is an opaque mathematical value.
(set-logic QF_LIA)
(declare-const old-present Bool)
(declare-const old-inventory Int)
(declare-const candidate Int)
(declare-const cache-old Int)
(declare-const cache-candidate Int)
(declare-const other Int)
(declare-const valid Bool)
(define-fun accepted () Bool (and valid (or (not old-present) (= old-inventory candidate))))
(define-fun next-present () Bool (or old-present accepted))
(define-fun next-inventory () Int (ite (and accepted (not old-present)) candidate old-inventory))
(define-fun next-cache () Int (ite accepted cache-candidate cache-old))
(define-fun next-other () Int other)
; immutable existing inventory — expected unsat
(push 1)
(assert (and old-present (not (= next-inventory old-inventory))))
(check-sat)
(pop 1)

; reject preserves state — expected unsat
(push 1)
(assert (and (not accepted) (or (not (= next-present old-present)) (not (= next-inventory old-inventory)) (not (= next-cache cache-old)))))
(check-sat)
(pop 1)

; identical valid retry succeeds — expected unsat
(push 1)
(assert (and old-present valid (= candidate old-inventory) (not accepted)))
(check-sat)
(pop 1)

; divergent valid retry rejected — expected unsat
(push 1)
(assert (and old-present valid (distinct candidate old-inventory) accepted))
(check-sat)
(pop 1)

; first valid publish visible — expected unsat
(push 1)
(assert (and (not old-present) valid (or (not next-present) (distinct next-inventory candidate))))
(check-sat)
(pop 1)

; unrelated inventory preserved — expected unsat
(push 1)
(assert (distinct next-other other))
(check-sat)
(pop 1)

; negative control: mutant overwrites existing — expected sat
(push 1)
(assert (and old-present valid (distinct candidate old-inventory) (distinct (ite valid candidate old-inventory) old-inventory)))
(check-sat)
(pop 1)

; negative control: mutant commits cache despite rejection — expected sat
(push 1)
(assert (and (not accepted) (distinct cache-old cache-candidate)))
(check-sat)
(pop 1)
