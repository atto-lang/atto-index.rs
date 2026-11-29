"""Strict UTF-8 scalar JSON for dependency evidence; no float or duplicate keys."""
import json

MAX_DEPTH = 64


def strict_json(raw):
    if not isinstance(raw, str):
        raise ValueError('expected decoded UTF-8 JSON text')

    def pairs(items):
        result = {}
        for key, value in items:
            if key in result:
                raise ValueError('duplicate JSON key')
            result[key] = value
        return result

    def bad(value):
        raise ValueError('unsupported JSON number: ' + value)

    def visit(value, depth):
        if depth > MAX_DEPTH:
            raise ValueError('JSON nesting budget exceeded')
        if isinstance(value, str):
            value.encode('utf-8', errors='strict')
        elif isinstance(value, list):
            for item in value:
                visit(item, depth + 1)
        elif isinstance(value, dict):
            for key, item in value.items():
                key.encode('utf-8', errors='strict')
                visit(item, depth + 1)

    try:
        value = json.loads(raw, object_pairs_hook=pairs, parse_constant=bad, parse_float=bad)
    except RecursionError as exc:
        raise ValueError('JSON parser nesting budget exceeded') from exc
    visit(value, 0)
    return value
