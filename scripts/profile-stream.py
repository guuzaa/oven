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
                  help='Verify prompt cancellation when the last Workspace controller disconnects')
options = args.parse_args()
if options.n < 1:
    args.error('sample count must be positive')
cancelled = threading.Event()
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
        body = self.rfile.read(int(self.headers['Content-Length']))
        self.send_response(200)
        self.send_header('Content-Type', 'text/event-stream')
        self.end_headers()
        # A controller change cancels interactive Workspace work. Hold the
        # first request open until the runtime actually closes the stream.
        initial = options.grace or (options.takeover and b'promoted probe' not in body)
        for i in range(options.n):
            word = 'ReplayProbe' if initial else f'Lat{i:04}'
            chunk = {'id': 'response', 'model': 'local', 'choices': [
                {'index': 0, 'delta': {'content': word + ' '}, 'finish_reason': None}]}
            data = ('data: ' + json.dumps(chunk) + '\n\n').encode()
            times[word] = clock()
            self.wfile.write(data)
            if initial:
                self.connection.settimeout(10)
                try:
                    if not self.connection.recv(1):
                        cancelled.set()
                except ConnectionResetError:
                    cancelled.set()
                return
            # Space writes so a single render tick rarely spans two samples.
            time.sleep(.095)
        self.wfile.write(b'data: {"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}\n\ndata: [DONE]\n\n')


with tempfile.TemporaryDirectory(dir='/tmp') as home, http.server.ThreadingHTTPServer(('127.0.0.1', 0), Model) as server:
    threading.Thread(target=server.serve_forever, daemon=True).start()
    master, slave = pty.openpty()
    fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack('HHHH', 40, 200, 0, 0))
    config = Path(home, '.oven/config.toml')
    config.parent.mkdir(mode=0o700)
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
    chosen = False
    sent = False
    joined = False
    end = clock() + 15 + options.n * .095
    try:
        required = 1 if options.grace else options.n + int(options.takeover)
        while len(samples) < required and clock() < end:
            if not select.select([master], [], [], 1)[0]:
                continue
            output += os.read(master, 65536)
            if not chosen and b'Choose project environment' in output:
                assert b'1  Sandbox' in output
                os.write(master, b'1\r')
                chosen = True
            stamp = clock()
            if not sent and b'\x1b[40;1H' in output:
                os.write(master, b'latency probe\r')
                sent = True
            plain = re.sub(rb'\x1b\[[0-9?;:]*[a-zA-Z]', b'', output)
            if options.takeover and not joined and b'ReplayProbe' in plain:
                other, slave = pty.openpty()
                fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack('HHHH', 40, 200, 0, 0))
                observer = subprocess.Popen([exe, '-c'], cwd=home, env=env,
                                            stdin=slave, stdout=slave, stderr=slave)
                os.close(slave)
                previous = b''
                while b'ReplayProbe' not in previous or b'Read-only' not in previous:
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
                assert cancelled.wait(3), 'old stream still open after controller change'
                os.write(master, b'promoted probe\r')
            # The PTY inserts the transcript margin inside a wrapped marker.
            # Our synthetic markers never contain spaces.
            markers = plain.replace(b' ', b'')
            for word in list(times):
                if word.encode() in markers:
                    samples.append((stamp-times.pop(word))*1000)
        if len(samples) != required:
            raise RuntimeError((len(samples), list(times), output[-500:]))
        if options.grace:
            run, = (p.parent for p in Path(home, '.oven').glob('*/server.lock'))
            with socket.socket(socket.AF_UNIX) as directory:
                directory.settimeout(5)
                directory.connect(str(run / 'sessions'))
                reader = directory.makefile('rb')

                def receive():
                    length, = struct.unpack('!I', reader.read(4))
                    return json.loads(reader.read(length))

                assert receive() == 5
                directory.sendall(struct.pack('!I', 11) + b'"Directory"')
                assert any(item['active'] for item in receive()['Directory'])
                start = clock()
                proc.kill()
                proc.wait(timeout=3)
                while receive()['Directory']:
                    pass
                elapsed = clock() - start
                assert cancelled.wait(3), 'stream still open after disconnect'
                print('crash_to_removal_ms', round(elapsed * 1000, 2), flush=True)
                assert elapsed < 5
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
