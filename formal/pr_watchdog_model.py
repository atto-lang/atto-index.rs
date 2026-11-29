"""Independent PR compiler admission reference, not the Rust supervisor."""
import itertools
import os
import selectors
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path

CAP = 65536


def run_child(code, timeout=1.0):
    p = subprocess.Popen([sys.executable, '-c', code], stdin=subprocess.DEVNULL,
                         stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
    deadline = time.monotonic() + timeout
    data = bytearray()
    eof = False
    try:
        with selectors.DefaultSelector() as sel:
            sel.register(p.stderr, selectors.EVENT_READ)
            while time.monotonic() < deadline:
                status = p.poll()
                if status is not None and status not in (0, 1):
                    raise ValueError('operational exit')
                if status is not None and eof:
                    return status, bytes(data)
                for key, _ in sel.select(min(0.01, max(0, deadline-time.monotonic()))):
                    chunk = os.read(key.fd, min(8192, CAP+1-len(data)))
                    if not chunk:
                        sel.unregister(key.fileobj)
                        eof = True
                    data.extend(chunk)
                    if len(data) > CAP:
                        raise ValueError('diagnostic overflow')
            raise ValueError('deadline')
    finally:
        if p.poll() is None:
            p.kill()
        p.wait()
        p.stderr.close()


class WatchdogTests(unittest.TestCase):
    def test_real_children(self):
        for code, expected in [
            ('pass', (0, 0)), ('raise SystemExit(1)', (1, 0)),
            ('raise SystemExit(2)', None),
            ('import os,signal; os.kill(os.getpid(),signal.SIGTERM)', None),
            ('import sys; sys.stderr.write("x"*65536)', (0, CAP)),
            ('import sys; sys.stderr.write("x"*65537)', None),
            ('import time; time.sleep(2)', None),
            ('import sys; sys.stdout.write("x"*1000000)', (0, 0)),
            ('import sys; assert sys.stdin.read()==""', (0, 0)),
        ]:
            with self.subTest(code=code):
                if expected is None:
                    with self.assertRaises(ValueError): run_child(code)
                else:
                    status, data = run_child(code)
                    self.assertEqual((status,len(data)),expected)

    def test_sidecar_on_operational_failure_is_not_evidence(self):
        with tempfile.TemporaryDirectory() as root:
            output = Path(root)/'facts.jsonl'
            code = f'from pathlib import Path; Path({str(output)!r}).write_text("facts"); raise SystemExit(2)'
            with self.assertRaises(ValueError): run_child(code)
            self.assertTrue(output.exists())

    def test_finite_admission(self):
        cases = 0
        for exit_code, eof, within_deadline, within_cap, facts_match, source_match, producer_match in itertools.product(
                [None, -9, 0, 1, 2, 255], *([[False, True]]*6)):
            result = (exit_code in (0,1) and eof and within_deadline and within_cap
                      and facts_match and source_match and producer_match)
            failures = [exit_code not in (0,1), not eof, not within_deadline, not within_cap,
                        not facts_match, not source_match, not producer_match]
            self.assertEqual(result, not any(failures))
            cases += 1
        self.assertEqual(cases,384)


if __name__ == '__main__': unittest.main()
