"""Independent executable watchdog reference; not execution of the Rust host."""
import itertools
import os
import selectors
import sqlite3
import subprocess
import sys
import time

CAP = 65536

def supervise(script, timeout=1):
    p = subprocess.Popen([sys.executable, '-c', script], stdin=subprocess.DEVNULL,
                         stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
    deadline = time.monotonic() + timeout
    data = bytearray()
    sel = selectors.DefaultSelector()
    sel.register(p.stderr, selectors.EVENT_READ)
    try:
        while True:
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                return None
            for key, _ in sel.select(min(remaining, .01)):
                block = os.read(key.fd, min(8192, CAP + 1 - len(data)))
                if not block:
                    sel.unregister(key.fileobj)
                else:
                    data.extend(block)
                    if len(data) > CAP:
                        return None
            code = p.poll()
            if code is not None and not sel.get_map():
                return code if code in (0, 1) else None
    finally:
        if p.poll() is None:
            p.kill()
        p.wait()
        sel.close()
        p.stderr.close()

# Real subprocesses: both admitted semantic outcomes, other exits, signal,
# ignored stdout, diagnostic boundaries, stalled and continuously noisy child.
cases = [
    ('pass', 'pass', 0), ('reject', 'raise SystemExit(1)', 1),
    ('operational', 'raise SystemExit(2)', None),
    ('signal', 'import os,signal;os.kill(os.getpid(),signal.SIGKILL)', None),
    ('stdout', 'import sys;sys.stdout.write("x"*2000000)', 0),
    ('stderr-limit', 'import sys;sys.stderr.write("x"*65536)', 0),
    ('stderr-over', 'import sys;sys.stderr.write("x"*65537)', None),
    ('stalled', 'import time;time.sleep(30)', None),
    ('noisy', 'import os\nwhile True: os.write(2,b"x"*4096)', None),
]
db = sqlite3.connect(':memory:')
db.execute('create table generation(n integer)')
for name, script, expected in cases:
    db.execute('delete from generation')
    db.execute('insert into generation values(7)')
    db.commit()
    code = supervise(script)
    assert code == expected, (name, code, expected)
    if code is not None:
        with db:
            db.execute('update generation set n=8')
    assert db.execute('select n from generation').fetchone()[0] == (8 if expected is not None else 7)
    print(name, 'PASS')
# Event order admission: both a semantic exit and complete bounded diagnostics
# must be observed before an error or timeout. Other exits never qualify.
labels = ('accepted', 'rejected', 'diagnostic_eof', 'timeout', 'overflow', 'operational')
count = 0
for n in range(len(labels) + 1):
    for seq in itertools.permutations(labels, n):
        if 'accepted' in seq and 'rejected' in seq:
            continue
        observed = set()
        publish = False
        for e in seq:
            if e in labels[3:]:
                break
            observed.add(e)
            if 'diagnostic_eof' in observed and observed.intersection(labels[:2]):
                publish = True
                break
        successes = [seq.index(e) for e in labels[:2] if e in seq]
        failures = [seq.index(e) for e in labels[3:] if e in seq]
        expected = bool(successes) and 'diagnostic_eof' in seq and max(successes[0], seq.index('diagnostic_eof')) < min(failures or [len(seq)])
        assert publish == expected, seq
        count += 1
print(f'{len(cases)}/{len(cases)} real reference subprocess cases; {count}/{count} finite event order cases')
