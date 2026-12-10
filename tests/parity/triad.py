"""Execute Rust, Java and LLVM on the same source bytes, then compare the
closed-scalar declaration projection. This is not full semantic/AOT parity.

Required environment: ATTOC, JAVA_CP, LLVM_ATTOC, ATTO_INDEX; optional JAVA.
All are trusted local toolchains. No checkout, network, or fixture overwrite.
"""
import hashlib
import sys
import itertools
import json
import os
from pathlib import Path
import shutil
from bounded_process import run_bounded
import tempfile
from triad_admission import strict_json, canonical_rows, require_fields, require_report
from pair_inventory import pair_inventory
from vector_projection import TEMPLATE as VECTOR_TEMPLATE, projection as vector_projection
from frozen_inputs import read_regular, verify_frozen
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / 'tools'))
from interface_projection import project as interface_projection, canonical as interface_canonical

def executable(key, default=None):
    value=os.environ.get(key,default)
    if not value:
        raise RuntimeError(f"missing {key}")
    path=shutil.which(value)
    if not path:
        raise RuntimeError(f"cannot locate {key}: {value}")
    return str(Path(path).resolve())

def sha(data):
    return hashlib.sha256(data).hexdigest()

def run(args, root):
    return run_bounded(args, root)

def projection(facts, source, key, producer):
    rows=[strict_json(line) for line in facts.splitlines() if line.strip()]
    if not rows or any(not isinstance(row, dict) for row in rows) or rows[0].get("kind")!="unit":
        raise RuntimeError("missing unit header")
    header=rows[0]
    expected={"schema":"atto-index-facts-v1","unit":key,"source_sha256":sha(source),
              "compiler":producer,"outcome":"accepted","diagnostic":None}
    require_fields(header,expected)
    if not isinstance(header.get("compiler_version"),str) or not header["compiler_version"].strip():
        raise RuntimeError("missing producer version")
    result=[]
    for r in rows[1:]:
        if r["kind"]=="unit":
            raise RuntimeError("duplicate unit header")
        if r["kind"]=="function":
            result.append(["function",r["id"],r["qname"],r["arity"],r["owner"],r["ret"],r["suspends"]])
        elif r["kind"]=="binding" and r["role"]=="param":
            result.append(["param",r["id"],r["fn"],r["name"],r["type"],r["param_index"],r["mutable"]])
    return canonical_rows(result),header

# Independently specified shared declarations; not generated from one backend.
FIXTURES=[
("scalar_order",b"fnc choose(bool enabled, int first, int second): int {\n  if enabled { return first; }\n  return second;\n}\nfnc main(): int { return choose(true, 21, 42); }\n",
 [["function","choose/3","choose",3,"top","int",False],["function","main/0","main",0,"top","int",False],
  ["param","choose/3#enabled@0","choose/3","enabled","bool",0,False],["param","choose/3#first@0","choose/3","first","int",1,False],
  ["param","choose/3#second@0","choose/3","second","int",2,False]]),
("scalar_chain",b"fnc increment(int input): int { return input + 1; }\nfnc twice(int input): int { return input + input; }\nfnc main(): int { return twice(increment(10)); }\n",
 [["function","increment/1","increment",1,"top","int",False],["function","twice/1","twice",1,"top","int",False],
  ["function","main/0","main",0,"top","int",False],["param","increment/1#input@0","increment/1","input","int",0,False],
  ["param","twice/1#input@0","twice/1","input","int",0,False]])
]

# JS currently supports closed int-only callables. Preserve the existing
# triad's bool case; the opt-in quartet has its own independent int fixtures.
INT_ORDER=("int_order",b"fnc choose(int first, int second): int { return first - second; }\nfnc main(): int { return choose(42, 21); }\n",
 [["function","choose/2","choose",2,"top","int",False],["function","main/0","main",0,"top","int",False],
  ["param","choose/2#first@0","choose/2","first","int",0,False],
  ["param","choose/2#second@0","choose/2","second","int",1,False]])

MAIN_ONLY=[
 ("main_literal",b"fnc main(): int { return 42; }\n",[["function","main/0","main",0,"top","int",False]]),
 ("main_arithmetic",b"fnc main(): int { return (2 + 3) * 4; }\n",[["function","main/0","main",0,"top","int",False]])
]

def plan(with_js, with_net=False, with_seven=False):
    if with_seven:
        if not with_js or not with_net: raise RuntimeError('seven-producer profile requires JS and NET')
        return ('rs','java','llvm','js','net','cranelift','forge'), [FIXTURES[1],INT_ORDER,("main_arithmetic",b"fnc main(): int { return 2 + 3 * 4; }\n",[["function","main/0","main",0,"top","int",False]])]
    if with_net:
        if not with_js: raise RuntimeError("five-producer profile requires JS")
        return ("rs","java","llvm","js","net"), MAIN_ONLY
    return (("rs","java","llvm","js"),[FIXTURES[1],INT_ORDER]) if with_js else (("rs","java","llvm"),FIXTURES)

def main():
    if sys.argv[1:] not in ([],["--with-js"],["--with-net"],["--with-seven"]):
        raise RuntimeError("usage: triad.py [--with-js | --with-net | --with-seven]")
    with_seven=sys.argv[1:]==["--with-seven"]
    with_net=with_seven or sys.argv[1:]==["--with-net"]
    with_js=with_net or sys.argv[1:]==["--with-js"]
    producers,fixtures=plan(with_js,with_net,with_seven)
    rs=executable("ATTOC")
    llvm=executable("LLVM_ATTOC")
    java=executable("JAVA","java")
    index=executable("ATTO_INDEX")
    # Resolve relative classpath components before changing subprocess cwd.
    cp=os.pathsep.join(str(Path(x).absolute()) for x in os.environ["JAVA_CP"].split(os.pathsep))
    identities={k:{"path":p,"sha256":sha(Path(p).read_bytes())} for k,p in
                [("rust",rs),("llvm",llvm),("java_launcher",java),("index",index)]}
    if with_js:
        node=executable("NODE","node")
        js=str(Path(os.environ["JS_ATTOC"]).resolve(strict=True))
        if not Path(js).is_file(): raise RuntimeError("JS_ATTOC must be a local compiler entrypoint")
        identities.update({k:{"path":p,"sha256":sha(Path(p).read_bytes())} for k,p in [("node",node),("js_entrypoint",js)]})
    if with_net:
        net=executable("NET_ATTOC")
        identities["net"]={"path":net,"sha256":sha(Path(net).read_bytes())}
    if with_seven:
        cranelift=executable("CRANELIFT_ATTOC")
        forge=executable("FORGE_ATTOC")
        identities.update({k:{"path":p,"sha256":sha(Path(p).read_bytes())} for k,p in [("cranelift",cranelift),("forge",forge)]})
    evidence=[]
    with tempfile.TemporaryDirectory(prefix="atto-triad-") as temp:
        root=Path(temp)
        for name,source,expected in fixtures:
            src=root/(name+".atto")
            src.write_bytes(source)
            # Exercise the shared logical identity contract through every CLI.
            logical=('src/日本語/é 😀 "quoted"/scalar_chain.atto' if name=="scalar_chain" else
                     'src/日本語/é 😀 "quoted"/main_arithmetic' if name=="main_arithmetic" else "src/"+src.name)
            paths={k:root/(name+"."+k+".jsonl") for k in producers}
            frozen={src:sha(source)}
            commands={
                "rs":[rs,"--check",str(src),"--index",str(paths["rs"]),"--index-unit",logical],
                "java":[java,"-cp",cp,"dev.oreslang.launcher.OresMain","--index-facts-v1",str(src),logical],
                "llvm":[llvm,"--index-facts-v1",str(src),logical],
            }
            if with_js:
                commands["js"]=[node,js,"--index-facts-v1",str(src),logical]
            if with_net:
                commands["net"]=[net,"--index-facts-v1",str(src),logical]
            if with_seven:
                commands["cranelift"]=[cranelift,"--index-facts-v1",str(src),logical]
                commands["forge"]=[forge,"--index-facts-v1",str(src),logical]
            declarations={}
            # Independent fixture rows pin each projected interface. These
            # are declarations, not complete ABI/analysis fingerprints.
            expected_interfaces={}
            for row in expected:
                if row[0]!="function":
                    continue
                _,key,name_,arity,owner,ret,suspends=row
                ordered=sorted([[p[5],p[3],p[4],p[6]] for p in expected if p[0]=="param" and p[2]==key])
                expected_interfaces[key]=sha(interface_canonical([
                    "atto-declared-scalar-interface-v1",logical,key,name_,arity,owner,ret,suspends,ordered]))

            expected_vector_inputs=vector_projection(expected)
            for kind in producers:
                verify_frozen(frozen)
                path=paths[kind]
                output=run(commands[kind],root)
                verify_frozen(frozen)
                if kind!="rs":
                    with path.open("xb") as out:
                        out.write(output)
                data=read_regular(path)
                actual,header=projection(data,source,logical,"atto-source."+kind)
                if actual!=canonical_rows(expected):
                    raise RuntimeError(f"{name}/{kind}: declaration inventory differs from independent oracle")
                report=interface_projection(data,source,logical,"atto-source."+kind,header["compiler_version"],sha(data))
                if report["signatures"]!=expected_interfaces:
                    raise RuntimeError(f"{name}/{kind}: interface projection differs from independent fixture")
                vector_inputs=vector_projection([strict_json(row) for row in actual])
                if vector_inputs!=expected_vector_inputs:
                    raise RuntimeError(f"{name}/{kind}: declaration embedding input differs from independent fixture")
                declarations[kind]={"vector_input_template":VECTOR_TEMPLATE,"vector_input_sha256":vector_inputs,"fact_sha256":sha(data),"declared_version":header["compiler_version"],
                                    "declared_revision":header.get("compiler_git_sha"),"rows":len(actual),
                                    "declared_interface_sha256":report["signatures"],"interface_complete":False}
                frozen[path]=sha(data)
                verify_frozen(frozen)
            receipts=[]
            for left,right in itertools.combinations(paths,2):
                verify_frozen(frozen)
                report_bytes=run([index,"parity-declarations",str(src),str(paths[left]),str(paths[right])],root)
                report=strict_json(report_bytes)
                verify_frozen(frozen)
                require_report(report,source,logical,left,right,sum(row[0]=="function" for row in expected))
                receipts.append((left,right,report_bytes))
            pair_receipts=pair_inventory(producers,declarations,receipts)
            verify_frozen(frozen)
            evidence.append({"case":name,"unit":logical,"source_sha256":sha(source),"producers":declarations,"pairs":len(pair_receipts),"pair_receipts":pair_receipts})
    for key,entry in identities.items():
        if sha(Path(entry["path"]).read_bytes())!=entry["sha256"]:
            raise RuntimeError(f"executable changed during test: {key}")
    print(json.dumps({"scope":"closed-scalar-declarations-v1","full_fact_parity":False,
                      "fixtures":evidence,"executables":identities,"required_producers":producers,
                      "unsupported_profiles": ["JS bool declarations; HDL and delegated browser compiler excluded from hosted integer comparison"] if with_seven else ["JS bool declarations and .NET multi-function declarations not admitted by quintet"] if with_net else ["JS bool declarations not admitted by quartet"] if with_js else [],
                      "limits":"Launcher and JS entrypoint digests do not attest classpath/import closure; exact builds and dynamic dependencies need independent provenance; no guest execution"},indent=2))

if __name__=="__main__":
    main()
