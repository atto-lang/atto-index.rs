"""Trusted local parity subprocesses; direct-child supervision, not a sandbox."""
import queue
import subprocess
import threading
import time


def run_bounded(args, root, *, timeout=60, stdout_cap=16*1024*1024, stderr_cap=64*1024):
    if timeout <= 0 or stdout_cap < 0 or stderr_cap < 0:
        raise ValueError('invalid subprocess budget')
    deadline = time.monotonic() + timeout
    child = subprocess.Popen(args, cwd=root, stdin=subprocess.DEVNULL,
                             stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    results = queue.Queue(maxsize=2)

    def reader(name, pipe, cap):
        try:
            data = bytearray()
            while True:
                chunk = pipe.read1(min(65536, cap+1-len(data)))
                if not chunk:
                    results.put((name, bytes(data), None))
                    return
                data.extend(chunk)
                if len(data)>cap:
                    raise RuntimeError(name+' exceeds fixture profile budget')
        except Exception as error:
            results.put((name, None, error))
        finally:
            pipe.close()

    started = []
    try:
        for name, pipe, cap in [('stdout',child.stdout,stdout_cap),('stderr',child.stderr,stderr_cap)]:
            worker = threading.Thread(target=reader,args=(name,pipe,cap),daemon=True)
            worker.start()
            started.append(pipe)
        outputs = {}
        while True:
            remaining = deadline-time.monotonic()
            if remaining<=0:
                raise RuntimeError('parity subprocess deadline exceeded')
            status = child.poll()
            if status is not None and len(outputs)==2:
                if status!=0:
                    raise RuntimeError(f'{args[0]} failed: {status}: {outputs["stderr"][-4096:]!r}')
                return outputs['stdout']
            try:
                name, data, error = results.get(timeout=min(0.01,remaining))
            except queue.Empty:
                continue
            if error is not None:
                raise error
            outputs[name]=data
    finally:
        if child.poll() is None:
            child.kill()
        child.wait()
        # Readers own started pipes. A descendant retaining a pipe can keep
        # a daemon reader alive; this helper is not a process-tree sandbox.
        for pipe in (child.stdout,child.stderr):
            if pipe not in started:
                pipe.close()


if __name__=='__main__':
    import sys
    import tempfile
    import unittest

    class Cases(unittest.TestCase):
        def test_children(self):
            with tempfile.TemporaryDirectory() as root:
                def run(code, **kw):
                    return run_bounded([sys.executable,'-c',code],root,**kw)
                self.assertEqual(run('print("ok")'),b'ok\n')
                self.assertEqual(run('import sys; assert sys.stdin.read()==""'),b'')
                self.assertEqual(run('import sys; sys.stdout.write("a"*32); sys.stderr.write("b"*32)',stdout_cap=32,stderr_cap=32),b'a'*32)
                self.assertEqual(run('pass',stdout_cap=0,stderr_cap=0),b'')
                for code,kw,match in [
                    ('print("x")',{'stdout_cap':0},'stdout'),
                    ('import sys; sys.stdout.write("x"*33)',{'stdout_cap':32},'stdout'),
                    ('import sys; sys.stderr.write("x"*33)',{'stderr_cap':32},'stderr'),
                    ('import sys; sys.stderr.write("bad"); raise SystemExit(2)',{},'failed: 2'),
                    ('import time; time.sleep(2)',{'timeout':0.1},'deadline'),
                    ('import sys; sys.stdout.buffer.write(b"x"*2000000); sys.stderr.write("y"*100)',{'stdout_cap':64},'stdout'),
                ]:
                    with self.subTest(code=code),self.assertRaisesRegex(RuntimeError,match):
                        run(code,**kw)

    unittest.main()
