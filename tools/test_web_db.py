"""Run the installed CLI, stdio MCP and loopback HTTP against the same real SQLite fixture.
This is a functional integration test, not a release/security certification."""
import http.client
import json
import os
from pathlib import Path
import re
import secrets
import select
import subprocess
import sys
import tempfile

SERVICE, executable = sys.argv[1:]
EXE = str(Path(executable).resolve())
ROOT = Path(__file__).resolve().parents[1]
FIXTURES = ROOT / "tests" / "fixtures"

def run(*args):
    p = subprocess.run([EXE, *map(str, args)], cwd=ROOT, text=True,
                       capture_output=True, timeout=30, check=False)
    assert p.returncode == 0, (args, p.returncode, p.stderr, p.stdout)
    return p.stdout.strip()

def mcp(db, query):
    args = ["mcp", db] if SERVICE == "coverage" else ["serve", "--mcp", "--db", db]
    protocol = "2025-03-26" if SERVICE == "coverage" else "2025-06-18"
    messages = [
        {"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":protocol,"capabilities":{},"clientInfo":{"name":"web-db-test","version":"1"}}},
        {"jsonrpc":"2.0","method":"notifications/initialized"},
        {"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"atto_query","arguments":{"query":query}}},
    ]
    p = subprocess.run([EXE,*map(str,args)],input="\n".join(map(json.dumps,messages))+"\n",
                       capture_output=True,text=True,timeout=30,check=True)
    replies = [json.loads(line) for line in p.stdout.splitlines() if line.strip()]
    result = next(r["result"] for r in replies if r.get("id")==2)
    assert result["isError"] is False, result
    return json.loads(result["content"][0]["text"])

def query_cli(db, query):
    args = ["query",db,query] if SERVICE=="coverage" else ["aql-preview",query,"--db",db]
    return json.loads(run(*args))

def main():
    with tempfile.TemporaryDirectory(prefix="atto-web-db-") as temp:
        db = Path(temp)/"fixture.sqlite"
        if SERVICE == "coverage":
            ident = run("import-map",db,FIXTURES/"pay.map.json")
            assert re.fullmatch("[0-9a-f]{64}",ident), ident
            cases = [
                ("FROM coverage.maps LIMIT 30", lambda v: len(v)==1 and v[0]["map_id"]==ident),
                ('FROM coverage.summary WHERE map_id eq "'+ident+'"', lambda v: v["declared_sites_gate"] is False),
                ('FROM coverage.uncovered WHERE map_id eq "'+ident+'" LIMIT 2', lambda v: len(v)==2),
            ]
        elif SERVICE == "index":
            run("ingest", FIXTURES/"pay.jsonl","--source",FIXTURES/"src/pay.atto","--db",db)
            cases = [
                ('FROM index.symbol WHERE target eq "main" LIMIT 30', lambda v: bool(v["matches"])),
                ('FROM index.callers WHERE target eq "calculate_tax" AND depth eq 2 LIMIT 30', lambda v: bool(v["edges"]) and v["direction"]=="callers"),
                ('FROM index.callees WHERE target eq "process" LIMIT 30', lambda v: bool(v["edges"]) and v["direction"]=="callees"),
                ('FROM index.references WHERE target eq "calculate_tax" LIMIT 30', lambda v: bool(v["references"])),
            ]
        else:
            raise AssertionError("unsupported service")
        token=secrets.token_urlsafe(32)
        env=dict(os.environ, ATTO_WEB_TOKEN=token)
        proc=subprocess.Popen([EXE,"serve","--db",str(db),"--port","0"], cwd=ROOT,
                              env=env,stdout=subprocess.DEVNULL,stderr=subprocess.PIPE,text=True)
        try:
            assert select.select([proc.stderr],[],[],10)[0], "server startup timeout"
            line=proc.stderr.readline()
            match=re.search(r"http://127\.0\.0\.1:(\d+)/",line)
            assert match, line
            port=int(match.group(1))
            def post(path, payload):
                with_connection=http.client.HTTPConnection("127.0.0.1",port,timeout=10)
                try:
                    with_connection.request("POST",path,body=json.dumps(payload),headers={
                        "Origin":f"http://127.0.0.1:{port}","Authorization":"Bearer "+token,
                        "Content-Type":"application/json"})
                    response=with_connection.getresponse()
                    return response.status,json.loads(response.read())
                finally:
                    with_connection.close()
            code,schema=post("/api/schema",None)
            assert code==200 and schema["version"]=="aql-preview-1"
            for query, oracle in cases:
                expected=query_cli(db,query)
                assert oracle(expected), (query,expected)
                assert mcp(db,query)==expected, query
                code, actual=post("/api/query",query)
                assert code==200 and actual["data"]==expected, (query,code,actual)
                print("PASS CLI/MCP/HTTP real SQLite:",query)
            code, result=post("/api/query","FROM unknown.dataset")
            assert code==400 and "error" in result
            # Read-only queries must leave the previously observed facts unchanged.
            assert query_cli(db,cases[0][0])==mcp(db,cases[0][0])
        finally:
            proc.terminate()
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait(timeout=5)
        print(f"{SERVICE}: {len(cases)} complete transport-equivalence checks")
if __name__=="__main__":
    main()
