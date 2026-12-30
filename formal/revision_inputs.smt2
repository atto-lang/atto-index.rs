; Abstract equality of input material, not SHA-256 or compiler correctness.
(set-logic QF_BV)
(declare-const old (_ BitVec 8))
(declare-const new (_ BitVec 8))
; Bits represent source, producer, version, facts, toolchain, config, backend, target.
(define-fun impl-old () (_ BitVec 1) ((_ extract 7 7) old))
(define-fun impl-new () (_ BitVec 1) ((_ extract 7 7) new))
; Full material equality implies source equality.
(push) (assert (= old new)) (assert (distinct impl-old impl-new)) (check-sat) (pop)
; Source equality alone does not bind any of the other inputs.
(push) (assert (= impl-old impl-new)) (assert (distinct old new)) (check-sat) (pop)
; Omitting each individual field permits a distinction to be lost.
(push) (assert (= (bvand old #x7f) (bvand new #x7f))) (assert (distinct old new)) (check-sat) (pop)
(push) (assert (= (bvand old #xbf) (bvand new #xbf))) (assert (distinct old new)) (check-sat) (pop)
(push) (assert (= (bvand old #xdf) (bvand new #xdf))) (assert (distinct old new)) (check-sat) (pop)
(push) (assert (= (bvand old #xef) (bvand new #xef))) (assert (distinct old new)) (check-sat) (pop)
(push) (assert (= (bvand old #xf7) (bvand new #xf7))) (assert (distinct old new)) (check-sat) (pop)
(push) (assert (= (bvand old #xfb) (bvand new #xfb))) (assert (distinct old new)) (check-sat) (pop)
(push) (assert (= (bvand old #xfd) (bvand new #xfd))) (assert (distinct old new)) (check-sat) (pop)
(push) (assert (= (bvand old #xfe) (bvand new #xfe))) (assert (distinct old new)) (check-sat) (pop)
; Nonvacuity: equality is reachable.
(push) (assert (= old new)) (check-sat) (pop)
