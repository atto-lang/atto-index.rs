#!/usr/bin/env python3
"""Strict differential of selected straight-line functions against stored
Rust and Java compiler receipts. Requires a real LLVM compiler executable.
No skip-success mode and no private source transfer to another repository.
"""
import argparse
from collections import Counter
import hashlib
import json
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parent
SELECTED = {"normalize/1", "parse/1", "main/0"}
KINDS = {"binding", "ref", "call", "flow"}


def require(ok, message):
    if not ok:
        raise RuntimeError(message)


def projection(text, producer, digest, llvm=False):
    rows = [json.loads(line) for line in text.splitlines() if line.strip()]
    require(bool(rows), "empty fact stream")
    header, *body = rows
    require(header["kind"] == "unit" and header["schema"] == "atto-index-facts-v1",
            "wrong fact schema")
    require(header["compiler"] == producer and header["outcome"] == "accepted",
            "wrong producer or rejected unit")
    require(header["unit"] == "src/chain.atto" and header["source_sha256"] == digest,
            "unit or source digest mismatch")
    functions = [r for r in body if r["kind"] == "function"]
    require(len({r["id"] for r in functions}) == len(functions), "duplicate function")
    chosen = {r["id"]: r for r in functions if r["id"] in SELECTED}
    require(set(chosen) == SELECTED, "missing selected functions")
    for row in chosen.values():
        require(row["rejected"] is None and row["owner"] == "top" and not row["suspends"],
                "unsupported callable")
        if llvm:
            require(row["coverage"] == "partial" and "control-and-sites-not-exported" in row["gaps"]
                    and "body-not-exported" not in row["gaps"], "LLVM body not projected")
        else:
            require(row["coverage"] == "full" and not row["gaps"], "incomplete stored reference")
    result = Counter()
    for record in body:
        if record["kind"] not in KINDS or record.get("fn") not in SELECTED:
            continue
        clean = {k: v for k, v in record.items() if k not in ("line", "col", "end_line")}
        result[json.dumps(clean, sort_keys=True, separators=(",", ":"))] += 1
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--llvm", required=True, type=Path)
    args = parser.parse_args()
    compiler = args.llvm.resolve(strict=True)
    source = ROOT / "chain.atto"
    digest = hashlib.sha256(source.read_bytes()).hexdigest()
    rust = projection((ROOT / "chain.rs.jsonl").read_text(), "atto-source.rs", digest)
    java = projection((ROOT / "chain.java.jsonl").read_text(), "atto-source.java", digest)
    require(rust == java and sum(rust.values()) == 33, "stored reference disagreement or corpus shrinkage")
    result = subprocess.run([str(compiler), "--index-facts-v1", str(source), "src/chain.atto"],
                            capture_output=True, text=True, encoding="utf-8", timeout=60, check=True)
    llvm = projection(result.stdout, "atto-source.llvm", digest, llvm=True)
    if llvm != rust:
        raise RuntimeError(json.dumps({"missing": list((rust - llvm).elements()),
                                       "unexpected": list((llvm - rust).elements())}, indent=2))
    print(json.dumps({"scope": "selected-straightline-binding-ref-call-flow",
                      "matched": sum(llvm.values()), "full_fact_parity": False,
                      "source_sha256": digest,
                      "llvm_binary_sha256": hashlib.sha256(compiler.read_bytes()).hexdigest(),
                      "rust_and_java_evidence": "stored receipts, not fresh compiler execution"}))


if __name__ == "__main__":
    main()
