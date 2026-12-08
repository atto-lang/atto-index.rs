"""Strict UTF-8 scalar JSON for dependency evidence; no float or duplicate keys."""
import json
import re

MAX_DEPTH = 64
_STRUCTURAL = re.compile(r'["\\\[\]{}]')


def _preflight_depth(raw):
    """Bound container nesting before the decoder allocates a parsed tree."""
    depth = 0
    quoted = False
    escaped = -1
    for match in _STRUCTURAL.finditer(raw):
        pos = match.start()
        token = match.group()
        if quoted:
            if pos == escaped:
                continue
            if token == '\\':
                escaped = pos + 1
            elif token == '"':
                quoted = False
        elif token == '"':
            quoted = True
        elif token in '[{':
            depth += 1
            # A container at semantic depth MAX_DEPTH may itself be empty.
            if depth > MAX_DEPTH + 1:
                raise ValueError('JSON nesting budget exceeded before decoding')
        elif token in ']}':
            depth -= 1
            if depth < 0:
                raise ValueError('unbalanced JSON containers')


def strict_json(raw):
    if not isinstance(raw, str):
        raise ValueError('expected decoded UTF-8 JSON text')
    _preflight_depth(raw)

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
