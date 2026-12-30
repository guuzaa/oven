"""Time a complete native --window-check cycle with a private HOME."""
import argparse
import os
from pathlib import Path
import statistics
import subprocess
import tempfile
import time

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument('directories', type=Path, nargs='+')
parser.add_argument('-n', type=int, default=5)
args = parser.parse_args()
for directory in args.directories:
    binary = (directory / 'oven-desktop').resolve()
    times = []
    for i in range(args.n + 1):
        with tempfile.TemporaryDirectory(dir='/tmp') as home:
            env = dict(HOME=home, PATH=os.environ['PATH'], OVEN_API_KEY='fixture',
                       OVEN_BASE_URL='http://127.0.0.1:1')
            start = time.monotonic()
            subprocess.run([binary, '--window-check', home], env=env, cwd=home,
                           timeout=30, check=True)
            elapsed = (time.monotonic() - start) * 1000
            if i:
                times.append(round(elapsed, 2))
            deadline = time.monotonic() + 5
            while any(Path(home, '.oven', channel, 'pid').exists() for channel in ('run', 'dev')):
                if time.monotonic() > deadline:
                    raise RuntimeError('server still running')
                time.sleep(.01)
    print(directory, 'window_check_ms', statistics.median(times), times)
