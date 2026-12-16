"""Compare two macOS release directories containing oven, oven-desktop and the session benchmark."""
import functools
import gzip
import hashlib
import json
import os
from pathlib import Path
import statistics
import subprocess
import sys
import tempfile
import time


@functools.cache
def session_binary(folder):
    # Cargo uses hashed benchmark filenames. Pick the artifact from this build.
    manifest = folder / "profile_session.jsonl"
    if not manifest.exists():
        return folder / "examples/profile_session"  # Older release directories.
    with manifest.open() as messages:
        for line in messages:
            item = json.loads(line)
            if (item["reason"] == "compiler-artifact" and item["target"]["name"] == "profile_session"
                    and item.get("executable")):
                return Path(item["executable"])
    raise ValueError(f"Missing profile_session artifact in {manifest}")


def run(folder, home, expected, sessions=1):
    env = dict(PATH="/usr/bin:/bin", HOME=str(home), OVEN_PROFILE_HOLD="1", LANG="en_US.UTF-8")
    cmd = [folder / "oven", "--version"] if expected is None else [session_binary(folder), str(sessions)]
    start = time.perf_counter_ns()
    with subprocess.Popen(cmd, cwd=home, env=env, text=True, stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE) as child:
        info = child.stdout.readline()
        elapsed = (time.perf_counter_ns() - start) // 1000
        ready, rss = 0, 0
        try:
            if expected is not None:
                ready, review = info.split()
                assert review == expected, (review, expected)
                rss = int(subprocess.check_output(["ps", "-o", "rss=", "-p", str(child.pid)]))
        finally:
            child.stdin.close()
        _, status, usage = os.wait4(child.pid, 0)
        child.returncode = os.waitstatus_to_exitcode(status)
        assert child.returncode == 0
    return elapsed, int(ready), rss, usage.ru_maxrss // 1024


def seed(home, enabled, count=1):
    """Use an isolated, known fixture to avoid interacting with the user's grants."""
    dest = home / ".oven"
    (dest / "plugins").mkdir(parents=True)
    if enabled:
        (dest / "plugin-grants").mkdir()
    for index in range(count):
        name = f"review{index}" if index else "review"
        path = dest / "plugins" / f"{name}.lua"
        code = (f"-- @plugin {name}\n-- @api 1\n-- @capabilities command\n"
                f'oven.register_command({{name="{name}", run=function() return "review" end}})').encode()
        path.write_bytes(code)
        if enabled:
            digest = hashlib.sha256(os.fsencode(path) + b"\0" + code).hexdigest()
            (dest / "plugin-grants" / digest).write_text("approved\n")
    return home


def compare(base, current, home):
    for binary in ["oven", "oven-desktop"]:
        for folder in [base, current]:
            raw = (folder / binary).read_bytes()
            print(binary, folder, len(raw), len(gzip.compress(raw, 6, mtime=0)))
    normal = home / "clean"
    normal.mkdir()
    scenarios = [
        ("base-cli", base, normal, None),
        ("current-cli", current, normal, None),
        ("base", base, normal, "0"),
        ("current", current, normal, "0"),
        ("disabled", current, seed(home / "off", False), "0"),
        ("enabled", current, seed(home / "on", True), "1"),
        ("four-empty", current, normal, "0", 4),
        ("four-by-eight", current, seed(home / "many", True, 8), "8", 4),
    ]
    results = {}
    print("first sample, then 21 samples (p50, p95): process us, App us, ready KiB, peak KiB")
    for i in range(22):
        for name, *params in scenarios:
            row = run(*params)
            if i:
                results.setdefault(name, []).append(row)
            else:
                print("first", name, *row)
    for name, rows in results.items():
        print(name, [(statistics.median(col), sorted(col)[19]) for col in zip(*rows)])


if __name__ == "__main__":
    if sys.platform != "darwin" or len(sys.argv) != 3:
        sys.exit("macOS: python3 scripts/profile-plugins.py BASE_RELEASE CURRENT_RELEASE")
    with tempfile.TemporaryDirectory() as tmp:
        compare(Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve(), Path(tmp).resolve())
