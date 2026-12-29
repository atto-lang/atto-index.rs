"""Bounded arithmetic and actual Git blob admission reference; not Rust execution."""
import itertools
import pathlib
import subprocess
import tempfile
import unittest

LFS = b'version https://git-lfs.github.com/spec/v1\n'


def checked_budget(used, next_bytes, limit, maximum):
    if next_bytes > maximum - used or used + next_bytes > limit:
        raise ValueError('budget exceeded')
    return used + next_bytes


def git(root, *args, data=None):
    return subprocess.run(['git', '-C', str(root), *args], input=data,
                          capture_output=True, check=True).stdout


def blob(root, oid, limit):
    size = int(git(root, 'cat-file', '-s', oid))
    checked_budget(0, size, limit, (1 << 64) - 1)
    data = git(root, 'cat-file', 'blob', oid)
    if len(data) != size or data.startswith(LFS):
        raise ValueError('invalid source blob')
    return data.decode('utf-8', errors='strict')


class ModelTests(unittest.TestCase):
    def test_budget_exhaustive(self):
        maximum = 31
        cases = 0
        for used, n, limit in itertools.product(range(maximum + 1), repeat=3):
            expected = n <= limit and used <= limit - n
            try:
                actual = checked_budget(used, n, limit, maximum)
            except ValueError:
                self.assertFalse(expected)
            else:
                self.assertTrue(expected)
                self.assertEqual(actual, used + n)
            cases += 1
        self.assertEqual(cases, 32768)

    def test_real_git_blobs(self):
        with tempfile.TemporaryDirectory() as temp:
            root = pathlib.Path(temp)
            git(root, 'init', '-q')
            for data, limit, accepted in [(b'', 0, True), (b'x'*64, 64, True),
                    (b'x'*65, 64, False), (b'\xff', 64, False),
                    (LFS+b'oid sha256:' + b'a'*64, 256, False),
                    ('日本'.encode(), 6, True), ('日本'.encode(), 5, False)]:
                oid = git(root, 'hash-object', '-w', '--stdin', data=data).decode().strip()
                if accepted:
                    self.assertEqual(blob(root, oid, limit).encode(), data)
                else:
                    with self.assertRaises(ValueError):
                        blob(root, oid, limit)

    def test_actual_limit_boundary(self):
        with tempfile.TemporaryDirectory() as temp:
            root = pathlib.Path(temp)
            git(root, 'init', '-q')
            cap = 16*1024*1024
            for n in (cap, cap+1):
                data = b'x'*n
                oid = git(root, 'hash-object', '-w', '--stdin', data=data).decode().strip()
                if n == cap:
                    self.assertEqual(len(blob(root, oid, cap)), cap)
                else:
                    with self.assertRaises(ValueError): blob(root, oid, cap)


if __name__ == '__main__':
    unittest.main()
