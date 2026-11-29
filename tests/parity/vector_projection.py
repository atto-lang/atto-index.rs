"""Reference serialization for atto-declaration-embedding-v1.
Consumes already admitted closed-scalar declaration rows, not raw compiler facts.
Independent of the Rust vector module. No embedding inference or full fact parity.
"""
import hashlib
import json

TEMPLATE = "atto-declaration-embedding-v1"

def digest(value):
    return hashlib.sha256(json.dumps(value,ensure_ascii=False,allow_nan=False,
                        separators=(",",":")).encode("utf-8")).hexdigest()

def text(value):
    if not isinstance(value,str) or not value or len(value.encode("utf-8")) > 1024:
        raise ValueError("invalid declaration text")
    if any(ord(c)<32 or 127<=ord(c)<=159 for c in value):
        raise ValueError("invalid declaration control character")
    return value

def projection(rows):
    functions = {}
    params = {}
    for row in rows:
        if not isinstance(row,list) or not row:
            raise ValueError("invalid declaration row")
        if row[0]=="function" and len(row)==7:
            _,key,name,arity,owner,ret,suspends=row
            if key in functions or type(arity) is not int or not 0<=arity<=1024 or type(suspends) is not bool:
                raise ValueError("invalid or duplicate function")
            functions[text(key)]=(text(name),arity,text(owner),text(ret),suspends)
        elif row[0]=="param" and len(row)==7:
            _,_,key,name,ty,ordinal,mutable=row
            if type(ordinal) is not int or not 0<=ordinal<1024 or type(mutable) is not bool:
                raise ValueError("invalid parameter")
            bucket=params.setdefault(text(key),{})
            if ordinal in bucket:
                raise ValueError("duplicate parameter ordinal")
            bucket[ordinal]=[text(name),text(ty),mutable]
        else:
            raise ValueError("unsupported declaration row")
    if set(params)-set(functions):
        raise ValueError("unknown parameter owner")
    out={}
    for key,(name,arity,owner,ret,suspends) in sorted(functions.items()):
        ordered=params.get(key,{})
        if set(ordered)!=set(range(arity)):
            raise ValueError("incomplete parameter inventory")
        out[key]=digest([TEMPLATE,name,owner,ret,suspends,[ordered[i] for i in range(arity)]])
    return out
