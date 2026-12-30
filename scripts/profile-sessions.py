"""Measure a release CLI under a private HOME and a real PTY (macOS/Linux)."""
import argparse
import errno
import fcntl
import gzip
import math
import os
import pathlib
import pty
import select
import socket
import struct
import subprocess
import tempfile
import termios
import time

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument('directory', type=pathlib.Path)
parser.add_argument('-n', type=int, default=20)
parser.add_argument('--handoff', action='store_true',
                    help='Exercise crash promotion and CLI bypass paths instead of profiling')
args = parser.parse_args()
exe = (args.directory / 'oven').resolve()
clock = time.monotonic
stats = {}


def measure(label, value):
    stats.setdefault(label, []).append(value)


class Terminal:
    def __init__(self, home, name):
        self.fd, slave = pty.openpty()
        fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack('HHHH', 32, 100, 0, 0))
        start = clock()
        self.p = subprocess.Popen([exe, '--session', name], cwd=home,
            env=dict(HOME=home, PATH=os.environ['PATH'], TERM='xterm-256color',
                     OVEN_API_KEY='fixture', OVEN_BASE_URL='http://127.0.0.1:1'),
            stdin=slave, stdout=slave, stderr=slave)
        os.close(slave)
        self.first = self.until(b'\x1b[32;1H')
        self.ms = (clock()-start)*1000

    def until(self, token):
        end = clock()+10
        buf = b''
        chosen = False
        while token not in buf:
            if self.p.poll() is not None or not select.select([self.fd], [], [], max(0, end-clock()))[0]:
                raise RuntimeError(buf[-400:])
            buf += os.read(self.fd, 65536)
            if not chosen and b'Choose project environment' in buf:
                assert b'1  Sandbox' in buf
                os.write(self.fd, b'1\r')
                chosen = True
        return buf

    def close(self):
        os.write(self.fd, b'\x03')
        # Drain redraws and terminal restoration as a real terminal would.
        # A full PTY output buffer can block the child before it exits.
        deadline = clock() + 5
        try:
            while self.p.poll() is None and clock() < deadline:
                if not select.select([self.fd], [], [], max(0, deadline-clock()))[0]:
                    break
                try:
                    if not os.read(self.fd, 65536):
                        break
                except OSError as error:
                    if error.errno != errno.EIO:
                        raise
                    break  # Linux returns EIO after the slave closes.
            self.p.wait(timeout=max(0, deadline-clock()))
        finally:
            os.close(self.fd)


def rss(*terms):
    ids = {t.p.pid for t in terms}
    # Include the detached server via its PID file, then include descendants.
    for pid in pathlib.Path(home, '.oven').glob('*/pid'):
        ids.add(int(pid.read_text()))
    rows = [list(map(int, row.split())) for row in subprocess.check_output(
        ['ps', '-axo', 'pid=,ppid=,rss='], text=True).splitlines()]
    for _ in range(4):
        ids.update(p for p, parent, _ in rows if parent in ids)
    return sum(k for p, _, k in rows if p in ids)/1024


if args.handoff:
    with tempfile.TemporaryDirectory(dir='/tmp') as home:
        pathlib.Path(home, '.oven').mkdir(mode=0o700)
        env = dict(HOME=home, PATH=os.environ['PATH'], OVEN_API_KEY='fixture',
                   OVEN_BASE_URL='http://127.0.0.1:1')
        for options in [['--help'], ['--version'], ['-Q', '/permissions']]:
            subprocess.run([exe, *options], cwd=home, env=env, timeout=10,
                           stdout=subprocess.DEVNULL, check=True)
            assert not any(pathlib.Path(home, '.oven').glob('*/server.lock'))
        sessions = pathlib.Path(home, '.oven/sessions')
        sessions.mkdir(exist_ok=True)
        (sessions / 'alpha.jsonl').touch()
        for channel in ('run', 'dev'):
            run = pathlib.Path(home, '.oven', channel)
            run.mkdir(mode=0o700, exist_ok=True)
            with socket.socket(socket.AF_UNIX) as stale:
                stale.bind(str(run / 'sessions'))
        a = Terminal(home, 'alpha')
        b = Terminal(home, 'alpha')
        try:
            assert b'Read-only' in b.first, b.first[-500:]
            a.p.kill()
            a.p.wait(timeout=3)
            os.close(a.fd)
            time.sleep(.2)
            os.write(b.fd, b'promoted')
            b.until(b'promoted')
            c = Terminal(home, 'alpha')
            try:
                assert b'Read-only' in c.first
            finally:
                c.close()
        finally:
            if a.p.poll() is None:
                a.close()
            b.close()
        print('crash promotion, non-preemption and standalone paths passed')
    raise SystemExit

for i in range(args.n+1):
    with tempfile.TemporaryDirectory(dir='/tmp') as home:
        sessions = pathlib.Path(home, ".oven/sessions")
        sessions.parent.mkdir(mode=0o700)
        sessions.mkdir()
        (sessions / "alpha.jsonl").touch()
        a = Terminal(home, 'alpha')
        if i:
            measure('cold_ms', a.ms)
            measure('one_MiB', rss(a))
        b = Terminal(home, 'beta')
        if i:
            measure('warm_ms', b.ms)
            measure('two_sessions_MiB', rss(a,b))
        b.close()
        c = Terminal(home, 'alpha')
        if i:
            measure('attach_ms', c.ms)
            measure('shared_MiB', rss(a,c))
        c.close()
        t = clock()
        a.close()
        while any(pathlib.Path(home, '.oven').glob('*/pid')):
            if clock()-t > 5:
                raise RuntimeError('idle service remained')
            time.sleep(.001)
        if i:
            measure('exit_ms', (clock()-t)*1000)
for label, values in stats.items():
    print(label, *[round(sorted(values)[math.ceil(len(values)*q)-1], 2) for q in (.5,.95)])
for binary in [exe, exe.with_name('oven-desktop')]:
    if binary.exists():
        data = binary.read_bytes()
        print(binary.name, len(data), len(gzip.compress(data, mtime=0)))
