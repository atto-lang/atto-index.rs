"""Strict host-side admission for the three-producer declaration test."""
import hashlib
import json
import math


def strict_json(data):
    if isinstance(data, bytes):
        data = data.decode('utf-8', errors='strict')
    def unique(pairs):
        out = {}
        for k, v in pairs:
            if k in out:
                raise ValueError(f"duplicate JSON member: {k}")
            out[k] = v
        return out
    def invalid(value):
        raise ValueError(f"nonfinite JSON constant: {value}")
    def finite(value):
        number = float(value)
        if not math.isfinite(number):
            return invalid(value)
        return number
    value = json.loads(data, object_pairs_hook=unique, parse_constant=invalid,
                       parse_float=finite)
    pending = [value]
    while pending:
        item = pending.pop()
        if isinstance(item, str):
            item.encode('utf-8', errors='strict')
        elif isinstance(item, list):
            pending.extend(item)
        elif isinstance(item, dict):
            pending.extend(item.keys())
            pending.extend(item.values())
    return value


def same_value(a, b):
    # Compare recursively: Python otherwise considers [True] == [1].
    if type(a) is not type(b):
        return False
    if isinstance(a, list):
        return len(a) == len(b) and all(same_value(x, y) for x, y in zip(a, b))
    if isinstance(a, dict):
        return a.keys() == b.keys() and all(same_value(a[k], b[k]) for k in a)
    if isinstance(a, float):
        return math.isfinite(a) and math.isfinite(b) and a.hex() == b.hex()
    return a == b


def canonical_rows(rows):
    return sorted(json.dumps(row, ensure_ascii=True, allow_nan=False,
                             sort_keys=True, separators=(",", ":")) for row in rows)


def require_fields(row, expected):
    if not isinstance(row, dict):
        raise ValueError("JSON object required")
    for key, value in expected.items():
        if key not in row or not same_value(row[key], value):
            raise ValueError(f"incorrect or missing {key}")


def require_report(report, source, unit, left, right, count):
    if type(count) is not int or count <= 0 or left == right:
        raise ValueError("invalid expected declaration count or producer pair")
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
    def check(ok):
        if not ok:
            raise AssertionError("strict JSON oracle mismatch")
    def rejected(fn):
        try:
            fn()
        except ValueError:
            return
        raise AssertionError("invalid receipt admitted")
    values = [False, True, 0, 1, 0.0, -0.0, 1.0, "0", "1", None, [], {}]
    nested = values + [[v] for v in values] + [{"x": v} for v in values]
    nested += [[{"x": v}] for v in values]
    cases = 0
    for a, b in itertools.product(nested, repeat=2):
        expected = json.dumps(a, sort_keys=True, separators=(",", ":")) == json.dumps(b, sort_keys=True, separators=(",", ":"))
        check(same_value(a, b) == expected)
        check((canonical_rows([[a]]) == canonical_rows([[b]])) == expected)
        cases += 1
    for bad in ['{"a":1,"a":2}', '{"a":{"b":1,"b":2}}', '[NaN]', '[Infinity]', '[-Infinity]', '[1e400]', '{"x":[-1e400]}',
                r'"\ud800"', r'{"\udfff":0}', r'{"a":["\ud800"]}',
                b'\xff', '[]'.encode('utf-16'), '[]'.encode('utf-32')]:
        rejected(lambda: strict_json(bad))
        cases += 1
    for raw, expected in [(b'[1e2]', [100.0]), (r'"\ud83d\ude00"', '😀'),
                          ('{"日本": 1}'.encode(), {'日本': 1})]:
        check(same_value(strict_json(raw), expected))
        cases += 1
    source = b"fnc main(): int { return 42; }"
    unit = "src/main.atto"
    valid = {"equal": True, "full_fact_parity": False, "scope": "closed-scalar-declarations-v1",
             "source_sha256": hashlib.sha256(source).hexdigest(), "unit": unit,
             "left_compiler": "atto-source.rs", "right_compiler": "atto-source.java",
             "left_functions": 1, "right_functions": 1, "differing_functions": []}
    require_report(valid, source, unit, "rs", "java", 1)
    cases += 1
    for key, value in valid.items():
        for replacement in nested:
            if same_value(value, replacement):
                continue
            altered = dict(valid, **{key: replacement})
            rejected(lambda: require_report(altered, source, unit, "rs", "java", 1))
            cases += 1
        altered = dict(valid)
        del altered[key]
        rejected(lambda: require_report(altered, source, unit, "rs", "java", 1))
        cases += 1
    for count in (0, -1, True, 1.0):
        rejected(lambda: require_report(valid, source, unit, "rs", "java", count))
        cases += 1
    rejected(lambda: require_report(valid, source, unit, "rs", "rs", 1))
    cases += 1
    print(f"{cases}/{cases} strict JSON and report-admission checks passed")


if __name__ == "__main__":
    selftest()
