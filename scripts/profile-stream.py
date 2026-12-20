"""Loopback model stream to PTY latency. Run from the repository root."""
import argparse
import fcntl
import http.server
import json
import math
import os
from pathlib import Path
import pty
import re
import select
import socket
import struct
import subprocess
import tempfile
import termios
import threading
import time

args = argparse.ArgumentParser(description=__doc__)
args.add_argument('directory', type=Path)
args.add_argument('-n', type=int, default=20)
mode = args.add_mutually_exclusive_group()
mode.add_argument('--takeover', action='store_true',
                  help='Check replay in a second TUI using a Desktop-hosted runtime')
mode.add_argument('--grace', action='store_true',
                  help='Crash the terminal during a stream and check actual expiry')
options = args.parse_args()
release = threading.Event()
exe = (options.directory / 'oven').resolve()
clock = time.monotonic
samples = []
times = {}


class Model(http.server.BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        self.send_response(200)
        self.end_headers()
        self.wfile.write(b'{"data":[]}')

    def do_POST(self):
        self.rfile.read(int(self.headers['Content-Length']))
        self.send_response(200)
        self.send_header('Content-Type', 'text/event-stream')
        self.end_headers()
        for i in range(options.n):
            word = f'Lat{i:04}'
            chunk = {'id': 'response', 'model': 'local', 'choices': [
                {'index': 0, 'delta': {'content': word + ' '}, 'finish_reason': None}]}
            data = ('data: ' + json.dumps(chunk) + '\n\n').encode()
            times[word] = clock()
            self.wfile.write(data)
            # Space writes so a single render tick rarely spans two samples.
            if options.grace:
                release.wait(75)
                return
            if options.takeover and i == 0:
                assert release.wait(15)
            time.sleep(.095)
        self.wfile.write(b'data: {"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}\n\ndata: [DONE]\n\n')


with tempfile.TemporaryDirectory(dir='/tmp') as home, http.server.ThreadingHTTPServer(('127.0.0.1', 0), Model) as server:
    threading.Thread(target=server.serve_forever, daemon=True).start()
    master, slave = pty.openpty()
    fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack('HHHH', 40, 200, 0, 0))
    config = Path(home, '.oven/config.toml')
    config.parent.mkdir()
    config.write_text(f"""[provider]
name="deepseek"
model="deepseek-v4-flash"
base_url="http://127.0.0.1:{server.server_port}"
api_key="fixture"
""")
    env = dict(HOME=home, TERM='xterm-256color', PATH=os.environ['PATH'], NO_PROXY='127.0.0.1')
    if options.takeover:
        host = subprocess.Popen([exe.with_name('oven-desktop'), '--oven-session-server'],
                                cwd=home, env=env, stdout=subprocess.PIPE)
        assert host.stdout.readline() == b'1\n'
    proc = subprocess.Popen([exe], cwd=home, stdin=slave, stdout=slave, stderr=slave, env=env)
    os.close(slave)
    output = b''
    sent = False
    joined = False
    end = clock() + 15
    try:
        required = 1 if options.grace else options.n
        while len(samples) < required and clock() < end:
            if not select.select([master], [], [], 1)[0]:
                continue
            output += os.read(master, 65536)
            stamp = clock()
            if not sent and b'\x1b[40;1H' in output:
                os.write(master, b'latency probe\r')
                sent = True
            plain = re.sub(rb'\x1b\[[0-9?;:]*[a-zA-Z]', b'', output)
            if options.takeover and not joined and b'Lat0000' in plain:
                other, slave = pty.openpty()
                fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack('HHHH', 40, 200, 0, 0))
                observer = subprocess.Popen([exe, '-c'], cwd=home, env=env,
                                            stdin=slave, stdout=slave, stderr=slave)
                os.close(slave)
                previous = b''
                while b'Lat0000' not in previous or b'Read-only' not in previous:
                    if not select.select([other], [], [], 3)[0] or clock() > end:
                        observer.kill()
                        observer.wait()
                        raise RuntimeError(('missing replay', previous[-400:]))
                    previous += os.read(other, 65536)
                proc.kill()
                proc.wait(timeout=3)
                os.close(master)
                master, proc, output = other, observer, previous
                joined = True
                release.set()
            for word in list(times):
                if word.encode() in plain:
                    samples.append((stamp-times.pop(word))*1000)
        if len(samples) != required:
            raise RuntimeError((len(samples), output[-500:]))
        if options.grace:
            run = Path(home, '.oven/run')
            with socket.socket(socket.AF_UNIX) as directory:
                directory.settimeout(70)
                directory.connect(str(run / 'sessions'))
                reader = directory.makefile('rb')

                def receive():
                    length, = struct.unpack('!I', reader.read(4))
                    return json.loads(reader.read(length))

                assert receive() == 1
                directory.sendall(struct.pack('!I', 11) + b'"Directory"')
                assert any(item['active'] for item in receive()['Directory'])
                start = clock()
                proc.kill()
                proc.wait(timeout=3)
                while receive()['Directory']:
                    pass
                elapsed = clock() - start
                print('crash_to_expiry_s', round(elapsed, 3), flush=True)
                assert 59.9 <= elapsed <= 65
                reader.close()
            deadline = clock() + 3
            while (run / 'pid').exists():
                assert clock() < deadline
                time.sleep(.01)
            print('directory_close_to_exit_ms', round(1000*(clock()-deadline+3), 2))
            raise SystemExit
        samples.sort()
        if options.takeover:
            assert joined
            print('Desktop host, TUI replay and takeover passed')
        else:
            print('stream_ms', len(samples), *[
                round(samples[math.ceil(len(samples)*q)-1], 2) for q in (.5, .95)])
    finally:
        release.set()
        server.shutdown()
        if proc.poll() is None:
            os.write(master, b'\x03')
        limit = clock() + 5
        while proc.poll() is None and clock() < limit:
            if select.select([master], [], [], .01)[0]:
                try:
                    os.read(master, 65536)
                except OSError:
                    break
        proc.wait(timeout=2)
        os.close(master)
        if options.takeover:
            assert host.wait(timeout=3) == 0
