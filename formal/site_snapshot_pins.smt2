; Abstract snapshot membership: three independent pins and a site predicate.
; Equality models pinned identity, not cryptographic injectivity or Rust refinement.
(set-logic QF_BV)
(declare-const want_manifest (_ BitVec 2))
(declare-const want_facts (_ BitVec 2))
(declare-const want_config (_ BitVec 2))
(declare-const manifest_a (_ BitVec 2))
(declare-const facts_a (_ BitVec 2))
(declare-const config_a (_ BitVec 2))
(declare-const member_a Bool)
(declare-const manifest_b (_ BitVec 2))
(declare-const facts_b (_ BitVec 2))
(declare-const config_b (_ BitVec 2))
(declare-const member_b Bool)
(define-fun pins_a () Bool (and (= want_manifest manifest_a) (= want_facts facts_a) (= want_config config_a)))
(define-fun pins_b () Bool (and (= want_manifest manifest_b) (= want_facts facts_b) (= want_config config_b)))
(define-fun admitted () Bool (and pins_a member_a))
(push) (assert admitted) (assert (not (= want_manifest manifest_a))) (check-sat) (pop)
(push) (assert admitted) (assert (not (= want_facts facts_a))) (check-sat) (pop)
(push) (assert admitted) (assert (not (= want_config config_a))) (check-sat) (pop)
(push) (assert admitted) (assert (not member_a)) (check-sat) (pop)
; Negative controls: dropping each pin admits a mismatch.
(push) (assert (= want_facts facts_a)) (assert (= want_config config_a)) (assert member_a) (assert (not (= want_manifest manifest_a))) (check-sat) (pop)
(push) (assert (= want_manifest manifest_a)) (assert (= want_config config_a)) (assert member_a) (assert (not (= want_facts facts_a))) (check-sat) (pop)
(push) (assert (= want_manifest manifest_a)) (assert (= want_facts facts_a)) (assert member_a) (assert (not (= want_config config_a))) (check-sat) (pop)
; Mixing pins from A and membership from B can falsely admit a site.
(push) (assert pins_a) (assert (not member_a)) (assert member_b) (assert (not pins_b)) (check-sat) (pop)
; Positive control: the complete predicate is satisfiable.
(push) (assert admitted) (check-sat) (pop)
