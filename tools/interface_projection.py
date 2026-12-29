#!/usr/bin/env python3
"""Source-bound scalar declaration projection; never a complete ABI or manifest."""
import argparse
import hashlib
import json
import re
import sys
import unicodedata

LIMIT = 16 * 1024 * 1024
NAME = re.compile(r'[A-Za-z_][A-Za-z0-9_]{0,127}\Z')
SHA = re.compile(r'[0-9a-f]{64}\Z')
PRODUCERS = {'atto-source.' + k for k in ('rs', 'java', 'llvm', 'js', 'net', 'forge', 'cranelift')}


def require(ok, message):
    if not ok:
        raise ValueError(message)


def sha(data):
    return hashlib.sha256(data).hexdigest()


def canonical(value):
    return json.dumps(value, ensure_ascii=False, separators=(',', ':'), allow_nan=False).encode('utf-8')


def strict(raw):
    def pairs(items):
        out = {}
        for key, value in items:
            require(key not in out, 'duplicate JSON key')
            out[key] = value
        return out
    def bad(_):
        raise ValueError('unsupported JSON number')
    return json.loads(raw, object_pairs_hook=pairs, parse_float=bad, parse_constant=bad)


def text(s):
    return isinstance(s, str) and bool(s) and not any(unicodedata.category(c) in ('Cc', 'Cs') for c in s)


def name(s):
    return isinstance(s, str) and NAME.fullmatch(s) is not None


def project(facts, source, unit, producer, version, expected_sha):
    require(text(unit) and ':' not in unit and '\\' not in unit and
            all(p not in ('', '.', '..') for p in unit.split('/')), 'invalid unit')
    require(isinstance(producer, str) and producer in PRODUCERS and text(version), 'invalid producer pin')
    require(isinstance(expected_sha, str) and SHA.fullmatch(expected_sha), 'invalid fact digest pin')
    require(len(facts) <= LIMIT and len(source) <= LIMIT and sha(facts) == expected_sha, 'input size or fact digest mismatch')
    source.decode('utf-8', errors='strict')
    lines = facts.decode('utf-8', errors='strict').split('\n')
    require(len(lines) >= 3 and lines[-1] == '' and all(lines[:-1]), 'invalid JSONL framing')
    header = strict(lines[0])
    expected = dict(kind='unit', schema='atto-index-facts-v1', unit=unit,
                    source_sha256=sha(source), compiler=producer, compiler_version=version,
                    outcome='accepted', diagnostic=None)
    require(isinstance(header, dict) and all(k in header and header[k] == v for k,v in expected.items()), 'header mismatch')
    fns, params, bindings, owners = {}, {}, set(), set()
    for line in lines[1:-1]:
        row = strict(line)
        require(isinstance(row, dict), 'nonobject record')
        kind = row.get('kind')
        if kind == 'function':
            qname, arity = row.get('qname'), row.get('arity')
            require(name(qname) and type(arity) is int and 0 <= arity <= 4096, 'invalid function identity')
            key = f'{qname}/{arity}'
            require(row.get('id') == key and key not in fns and len(fns) < 4096 and
                    row.get('owner') == 'top' and row.get('ret') in ('int','bool','void') and
                    row.get('suspends') is False and row.get('coverage') in ('full','partial') and
                    'rejected' in row and row['rejected'] is None, 'unsupported or duplicate function')
            gaps = row.get('gaps')
            require(isinstance(gaps, list) and all(text(g) for g in gaps) and
                    (row['coverage'] == 'full') == (not gaps), 'inconsistent coverage declaration')
            fns[key] = (qname, arity, row['ret'])
        else:
            require(kind in ('binding','ref','field_ref','call','flow','guard','site'), 'unsupported fact kind')
            owner = row.get('fn')
            require(text(owner) and len(owner) <= 160, 'invalid fact owner')
            owners.add(owner)
            if kind != 'binding':
                continue
            ident = row.get('id')
            require(text(ident) and ident not in bindings, 'duplicate or invalid binding key')
            bindings.add(ident)
            role = row.get('role')
            require(role in ('local','param'), 'unsupported binding role')
            if role == 'local':
                require('param_index' in row and row['param_index'] is None, 'local has parameter index')
                continue
            n, ordinal, ty, mutable = (row.get(k) for k in ('name','param_index','type','mutable'))
            require(name(n) and type(ordinal) is int and 0 <= ordinal < 4096 and
                    ty in ('int','bool') and type(mutable) is bool and ident == f'{owner}#{n}@0', 'invalid parameter declaration')
            group = params.setdefault(owner,{})
            require(ordinal not in group, 'duplicate parameter ordinal')
            group[ordinal] = [ordinal,n,ty,mutable]
    require(bool(fns) and owners <= fns.keys(), 'empty or unknown function inventory')
    signatures = {}
    for key, (qname, arity, ret) in sorted(fns.items()):
        group = params.get(key,{})
        require(set(group) == set(range(arity)) and len({v[1] for v in group.values()}) == arity, 'incomplete or duplicate parameter inventory')
        material = ['atto-declared-scalar-interface-v1',unit,key,qname,arity,'top',ret,False,
                    [group[i] for i in range(arity)]]
        signatures[key] = sha(canonical(material))
    return dict(schema='atto-declared-interface-projection-v1', unit=unit, source_sha256=sha(source),
                producer=producer, compiler_version=version, facts_sha256=expected_sha,
                signatures=signatures, interface_complete=False, manifest_eligible=False,
                can_reuse_analysis=False, can_skip_tests=False, merge_eligible=False)


def read(path):
    with open(path, 'rb') as f:
        data = f.read(LIMIT + 1)
    require(len(data) <= LIMIT, 'input size exceeded')
    return data


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for field in ('facts','source','unit','producer','version','facts-sha256'):
        parser.add_argument('--'+field, required=True)
    args = parser.parse_args()
    try:
        result = project(read(args.facts),read(args.source),args.unit,args.producer,args.version,args.facts_sha256)
        print(json.dumps(result, sort_keys=True))
    except (ValueError,OSError,RecursionError) as e:
        print(str(e), file=sys.stderr)
        return 1
    return 0


if __name__ == '__main__':
    sys.exit(main())
