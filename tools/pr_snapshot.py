#!/usr/bin/env python3
"""Atto PR snapshot v1 reference. Trusted local Git object database only."""
import argparse
import hashlib
import json
import os
import re
import subprocess
import sys

HEX = re.compile(r"(?:[0-9a-f]{40}|[0-9a-f]{64})\Z")
DIGEST = re.compile(r"[0-9a-f]{64}\Z")
REPO = re.compile(r"[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+\Z")


def git(root, *args, allowed=(0,)):
    env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
    env.update(GIT_NO_REPLACE_OBJECTS="1", GIT_CONFIG_NOSYSTEM="1",
               GIT_CONFIG_GLOBAL=os.devnull, GIT_TERMINAL_PROMPT="0", GIT_NO_LAZY_FETCH="1")
    p = subprocess.run(["git", "-C", root, *args], env=env, stdout=subprocess.PIPE,
                       stderr=subprocess.PIPE, timeout=120, check=False)
    if p.returncode not in allowed:
        raise ValueError(f"git {args[0]} failed ({p.returncode})")
    return p.returncode, p.stdout


def oid(raw, size):
    v = raw.decode("ascii").strip()
    if len(v) != size or not HEX.fullmatch(v):
        raise ValueError("invalid Git object identity")
    return v


def digest(obj):
    return hashlib.sha256(json.dumps(obj, sort_keys=True, separators=(",", ":"),
                                     ensure_ascii=True).encode("ascii")).hexdigest()


def paths(root, left, right):
    _, raw = git(root, "diff", "--no-ext-diff", "--no-textconv", "--no-renames",
                 "--name-only", "-z", left, right, "--")
    # Hex preserves arbitrary Git path bytes without collisions or JSON surrogates.
    return sorted(p.hex() for p in raw.split(b"\0") if p)


def snapshot(root, repository, number, base, head):
    if not REPO.fullmatch(repository) or any(p in (".", "..") for p in repository.split("/")):
        raise ValueError("invalid repository")
    if type(number) is not int or not 0 < number < 2**63:
        raise ValueError("invalid PR number")
    fmt = git(root, "rev-parse", "--show-object-format")[1].strip()
    size = {b"sha1": 40, b"sha256": 64}.get(fmt)
    if size is None:
        raise ValueError("unsupported Git object format")
    if git(root, "rev-parse", "--is-shallow-repository")[1].strip() != b"false":
        raise ValueError("shallow history is not sufficient")
    for v in (base, head):
        if not HEX.fullmatch(v) or len(v) != size:
            raise ValueError("full lowercase commit OIDs required")
        if git(root, "cat-file", "-t", v)[1].strip() != b"commit":
            raise ValueError("expected commit object")
    bases = git(root, "merge-base", "--all", base, head, allowed=(0, 1))[1].splitlines()
    if len(bases) != 1:
        raise ValueError("no unique merge base; cannot qualify this reference")
    ancestor = oid(bases[0], size)
    rc, output = git(root, "merge-tree", "--write-tree", base, head, allowed=(0, 1))
    tree = oid(output.splitlines()[0], size) if output else None
    if tree is None or git(root, "cat-file", "-t", tree)[1].strip() != b"tree":
        raise ValueError("merge-tree did not emit a tree")
    key = dict(schema="atto-pr-snapshot-v1", repository=repository, pull_request=number,
               object_format=fmt.decode(), merge_base=ancestor, base=base, head=head,
               candidate_tree=tree if rc == 0 else None, state="clean" if rc == 0 else "conflicted")
    return dict(snapshot=key, snapshot_id=digest(key),
                base_changes=paths(root, ancestor, base), head_changes=paths(root, ancestor, head),
                candidate_changes=paths(root, base, tree) if rc == 0 else None,
                semantic_status="UNKNOWN", coverage_status="NOT_EXECUTED", merge_authorized=False)


def match_evidence(expected, observed):
    """Identity match only, not attestation, proof, or qualification."""
    keys = {"snapshot_id", "candidate_tree", "compiler_sha256", "config_sha256",
            "static_manifest_sha256", "test_inventory_sha256", "coverage_map_id", "artifact_sha256",
            "backend", "target"}
    for obj in (expected, observed):
        if not isinstance(obj, dict) or set(obj) != keys:
            return "UNKNOWN"
        if any(not isinstance(v, str) for v in obj.values()):
            return "UNKNOWN"
        if not HEX.fullmatch(obj["candidate_tree"]) or any(
            not DIGEST.fullmatch(obj[k]) for k in keys - {"candidate_tree", "backend", "target"}
        ) or any(not obj[k] or len(obj[k]) > 256 or not obj[k].isascii() or
                 any(ord(c) < 33 or ord(c) > 126 for c in obj[k]) for k in ("backend", "target")):
            return "UNKNOWN"
    return "IDENTITY_MATCH" if expected == observed else "STALE"


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--root", required=True)
    p.add_argument("--repository", required=True)
    p.add_argument("--pr", required=True, type=int)
    p.add_argument("--base", required=True)
    p.add_argument("--head", required=True)
    a = p.parse_args()
    try:
        print(json.dumps(snapshot(a.root, a.repository, a.pr, a.base, a.head), sort_keys=True))
    except (ValueError, OSError, subprocess.SubprocessError, UnicodeError) as e:
        print(str(e), file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
