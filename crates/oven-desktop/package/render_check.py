"""Measure GPUI redraws in the native window with a disposable project."""
import argparse
import os
from pathlib import Path
import statistics
import subprocess
import sys
import tempfile

from package_check import seed_session


def measure(binary):
    with tempfile.TemporaryDirectory(prefix="oven-render-") as tmp:
        home = Path(tmp) / "home"
        project = Path(tmp) / "示例 项目"
        settings = home / ".oven"
        settings.mkdir(parents=True)
        (settings / "desktop-language").write_text("zh-CN", encoding="utf-8")
        notes = project / ".oven" / "memory"
        notes.mkdir(parents=True)
        for i in range(1000):
            (notes / f"note-{i:04}.md").write_text(
                f"---\nkind: fact\ndescription: 项目约定 {i}\nsource: fixture\n---\n\n保留项目知识\n",
                encoding="utf-8",
            )
        seed_session(settings, project)
        env = dict(os.environ, HOME=str(home), USERPROFILE=str(home))
        for key in ("OVEN_API_KEY", "OVEN_BASE_URL", "OVEN_MODEL"):
            env.pop(key, None)
        cmd = [binary.resolve(), "--window-check", project, "--check-upgrade", "--measure-render"]
        if sys.platform == "darwin":
            cmd = ["/usr/bin/time", "-l", *cmd]
        run = subprocess.run(cmd, cwd=project, env=env, timeout=45,
                             stderr=subprocess.PIPE, encoding="utf-8")
        if run.returncode:
            raise RuntimeError(run.stderr)
        samples = {"chat": [], "notes": []}
        for line in run.stderr.splitlines():
            if line.startswith("render "):
                _, stage, micros = line.split()
                samples[stage].append(int(micros) / 1000)
            elif "maximum resident set size" in line:
                print(f"Peak RSS {int(line.split()[0]) / 2**20:.1f} MiB")
        for stage, times in samples.items():
            if len(times) < 20:
                raise RuntimeError(f"Incomplete {stage} measurement ({len(times)} frames)")
            warm = times[2:]
            print(f"{stage}  {len(times)} frames  median {statistics.median(warm):.3f} ms"
                  f"  p95 {statistics.quantiles(warm, n=20)[18]:.3f} ms"
                  f"  total {sum(times):.3f} ms")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path, nargs="+")
    for executable in parser.parse_args().binary:
        print(executable, flush=True)
        measure(executable)
