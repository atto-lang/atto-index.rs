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


def selftest():
    from itertools import permutations
    fn=["function","f/2","日本語",2,"top","int",False]
    a=["param","f/2#a@0","f/2","a","int",0,False]
    b=["param","f/2#b@0","f/2","b","int",1,True]
    rows=[fn,a,b]
    expected={"f/2":digest([TEMPLATE,"日本語","top","int",False,[["a","int",False],["b","int",True]]])}
    for order in permutations(rows):
        if projection(list(order))!=expected:
            raise RuntimeError("order-dependent projection")
    rejected=0
    for bad in ([fn,a],[fn,a,b,a],[fn,fn,a,b],[fn,a,[*b[:5],0,True]],
                [fn,a,[*b[:5],True,True]],[fn,a,[*b[:6],1]],
                [fn,a,[*b[:2],"other/2",*b[3:]]],
                [[*fn[:2],"bad\x00name",*fn[3:]],a,b]):
        try:
            projection(bad)
        except ValueError:
            rejected+=1
        else:
            raise RuntimeError("invalid projection accepted")
    mutations=0
    for changed in ([[*fn[:4],"class",*fn[5:]],a,b],
                    [[*fn[:5],"bool",False],a,b],
                    [[*fn[:6],True],a,b],
                    [fn,[*a[:4],"bool",0,False],b],
                    [fn,a,[*b[:6],False]],
                    [fn,[*a[:5],1,False],[*b[:5],0,True]]):
        if projection(changed)==expected:
            raise RuntimeError("semantic mutation ignored")
        mutations+=1
    print(f"6 orderings, {rejected} rejects, {mutations} mutations")


if __name__ == "__main__":
    selftest()
