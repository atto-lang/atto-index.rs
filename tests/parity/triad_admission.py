"""Strict host-side admission for the three-producer declaration test."""
import hashlib
import json


def strict_json(data):
    def unique(pairs):
        out = {}
        for k, v in pairs:
            if k in out:
                raise ValueError(f"duplicate JSON member: {k}")
            out[k] = v
        return out
    def invalid(value):
        raise ValueError(f"nonfinite JSON constant: {value}")
    return json.loads(data, object_pairs_hook=unique, parse_constant=invalid)


def same_value(a, b):
    # Python's True == 1 and 1 == 1.0 are not JSON contract equivalence.
    return type(a) is type(b) and a == b


def canonical_rows(rows):
    return sorted(json.dumps(row, ensure_ascii=True, allow_nan=False,
                             separators=(",", ":")) for row in rows)


def require_fields(row, expected):
    if not isinstance(row, dict):
        raise ValueError("JSON object required")
    for key, value in expected.items():
        if key not in row or not same_value(row[key], value):
            raise ValueError(f"incorrect or missing {key}")


def require_report(report, source, unit, left, right, count):
    require_fields(report, {
        "equal": True, "full_fact_parity": False,
        "scope": "closed-scalar-declarations-v1",
        "source_sha256": hashlib.sha256(source).hexdigest(),
        "unit": unit, "left_compiler": "atto-source." + left,
        "right_compiler": "atto-source." + right,
        "left_functions": count, "right_functions": count,
        "differing_functions": [],
    })


def selftest():
    import itertools
    values = [False, True, 0, 1, 0.0, 1.0, "0", "1", None, [], {}]
    cases = 0
    for a, b in itertools.product(values, repeat=2):
        expected = json.dumps(a, separators=(",", ":")) == json.dumps(b, separators=(",", ":"))
        assert same_value(a, b) == expected
        assert (canonical_rows([[a]]) == canonical_rows([[b]])) == expected
        cases += 1
    for bad in ['{"a":1,"a":2}', '{"a":{"b":1,"b":2}}', '[NaN]', '[Infinity]', '[-Infinity]']:
        try:
            strict_json(bad)
        except ValueError:
            cases += 1
        else:
            raise AssertionError(bad)
    source = b"fnc main(): int { return 42; }"
    unit = "src/main.atto"
    valid = {"equal": True, "full_fact_parity": False, "scope": "closed-scalar-declarations-v1",
             "source_sha256": hashlib.sha256(source).hexdigest(), "unit": unit,
             "left_compiler": "atto-source.rs", "right_compiler": "atto-source.java",
             "left_functions": 1, "right_functions": 1, "differing_functions": []}
    require_report(valid, source, unit, "rs", "java", 1)
    cases += 1
    for key, value in valid.items():
        for replacement in values:
            if same_value(value, replacement):
                continue
            altered = dict(valid, **{key: replacement})
            try:
                require_report(altered, source, unit, "rs", "java", 1)
            except ValueError:
                cases += 1
            else:
                raise AssertionError((key, replacement))
        altered = dict(valid)
        del altered[key]
        try:
            require_report(altered, source, unit, "rs", "java", 1)
        except ValueError:
            cases += 1
        else:
            raise AssertionError(key)
    print(f"{cases}/{cases} strict JSON and report-admission checks passed")


if __name__ == "__main__":
    selftest()
