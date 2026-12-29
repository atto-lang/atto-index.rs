#!/usr/bin/env python3
# Deliberately synthetic compiler transport fixture; not Atto language evidence.
import hashlib,json,pathlib,sys
a=sys.argv[1:]
def option(k):return a[a.index(k)+1]
source=pathlib.Path(option('--check')).read_bytes()
unit=option('--index-unit')
code=2 if b'FAIL_OPERATION' in source else (137 if b'FAIL_KILLED' in source else (1 if b'REJECT' in source else 0))
diagnostic=None if code==0 else {"code":"E_TEST","message":"synthetic","line":1,"col":1}
header={"kind":"unit","schema":"atto-index-facts-v1","unit":unit,"source_sha256":hashlib.sha256(source).hexdigest(),
 "compiler":"atto-source.test-fixture","compiler_version":"1","compiler_git_sha":None,
 "outcome":"accepted" if code==0 else "rejected","diagnostic":diagnostic,"precision":"start-pos","lines":len(source.splitlines())}
fn={"kind":"function","id":"main/0","qname":"main","arity":0,"owner":"top","ret":"int","suspends":False,
 "line":1,"col":1,"end_line":1,"coverage":"full" if code==0 else "partial",
 "gaps":[] if code==0 else ["synthetic rejection"],"rejected":diagnostic}
pathlib.Path(option('--index')).write_text(json.dumps(header)+'\n'+json.dumps(fn)+'\n',encoding='utf-8')
sys.exit(code)
