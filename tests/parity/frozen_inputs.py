"""Bounded regular-file input checks for trusted local parity toolchains.

Checks stable bytes at process boundaries, not an adversarial filesystem
sandbox or evidence of what a child read between those boundaries.
"""
import hashlib
import os
from pathlib import Path
import stat
import tempfile

LIMIT = 16 * 1024 * 1024


def read_regular(path, limit=LIMIT):
    path = Path(path)
    before = path.lstat()
    if not stat.S_ISREG(before.st_mode) or before.st_size > limit:
        raise ValueError(f"not a bounded regular input: {path}")
    flags = os.O_RDONLY | getattr(os, "O_BINARY", 0) | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_NONBLOCK", 0)
    fd = os.open(path, flags)
    with os.fdopen(fd, "rb") as stream:
        opened = os.fstat(stream.fileno())
        if not stat.S_ISREG(opened.st_mode) or not os.path.samestat(before, opened) or opened.st_size > limit:
            raise ValueError(f"input replaced or oversized: {path}")
        data = stream.read(limit + 1)
        after = os.fstat(stream.fileno())
    final = path.lstat()
    if (len(data) > limit or len(data) != opened.st_size or
            not stat.S_ISREG(final.st_mode) or not os.path.samestat(opened, final) or
            (opened.st_size, opened.st_mtime_ns, opened.st_ctime_ns) !=
            (after.st_size, after.st_mtime_ns, after.st_ctime_ns) or
            (after.st_size, after.st_mtime_ns, after.st_ctime_ns) !=
            (final.st_size, final.st_mtime_ns, final.st_ctime_ns)):
        raise ValueError(f"input changed or exceeded budget: {path}")
    return data


def digest(data):
    return hashlib.sha256(data).hexdigest()


def verify_frozen(expected):
    for path, sha in expected.items():
        if digest(read_regular(path)) != sha:
            raise ValueError(f"frozen input changed: {path}")


def selftest():
    def check(ok):
        if not ok:
            raise AssertionError("frozen-input oracle mismatch")

    def reject(fn):
        try:
            fn()
        except (ValueError, OSError):
            return
        raise AssertionError("invalid input admitted")

    cases = 0
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        paths = [root / name for name in ("source", "rs", "java", "llvm", "js")]
        original = [bytes([i]) * (i + 1) for i in range(len(paths))]
        for path, data in zip(paths, original):
            path.write_bytes(data)
        for mask in range(1 << len(paths)):
            frozen = {p: digest(data) for i, (p, data) in enumerate(zip(paths, original)) if mask & (1 << i)}
            verify_frozen(frozen)
            for i, (path, data) in enumerate(zip(paths, original)):
                path.write_bytes(bytes([255]) * len(data))
                if mask & (1 << i):
                    reject(lambda: verify_frozen(frozen))
                else:
                    verify_frozen(frozen)
                path.write_bytes(data)
                cases += 1
        p = root / "boundary"
        for length in range(18):
            p.write_bytes(b'x' * length)
            if length <= 16:
                check(read_regular(p, 16) == b'x' * length)
            else:
                reject(lambda: read_regular(p, 16))
            cases += 1
        reject(lambda: read_regular(root)); cases += 1
        reject(lambda: read_regular(root / "absent")); cases += 1
        if os.name == "posix":
            link = root / "link"
            link.symlink_to(paths[0])
            reject(lambda: read_regular(link)); cases += 1
            fifo = root / "fifo"
            os.mkfifo(fifo)
            reject(lambda: read_regular(fifo)); cases += 1
    print(f"{cases}/{cases} frozen-input boundary checks passed")


if __name__ == "__main__":
    selftest()
