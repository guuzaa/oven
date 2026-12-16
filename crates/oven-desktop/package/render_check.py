"""Measure GPUI redraws in the native window with a disposable project."""
import argparse
import json
import os
from pathlib import Path
import statistics
import subprocess
import sys
import tempfile

def seed_session(settings, project):
    # A format-2 conversation from before image attachments were introduced.
    root = str(project.resolve())
    if sys.platform == "win32":
        root = '\\\\?\\' + root
    records = [
        dict(type="session_meta", root=root, created_at=1, format_version=2),
        dict(type="message", role="user", timestamp=2,
             content=[dict(type="text", text="升级前的问题")]),
        dict(type="message", role="assistant", timestamp=3,
             content=[dict(type="text", text="保留的回答")]),
    ]
    path = settings / "sessions" / "upgrade-fixture.jsonl"
    path.parent.mkdir(exist_ok=True)
    data = "".join(json.dumps(row, ensure_ascii=False) + "\n" for row in records).encode()
    path.write_bytes(data)
    return path, data


TRANSITIONS = ("settings-enter", "intro", "mode-enter")


def measure(binary, language):
    with tempfile.TemporaryDirectory(prefix="oven-render-") as tmp:
        home = Path(tmp) / "home"
        project = Path(tmp) / "示例 项目"
        settings = home / ".oven"
        settings.mkdir(parents=True)
        (settings / "desktop-language").write_text(language, encoding="utf-8")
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
        phases = {}
        for line in run.stderr.splitlines():
            if line.startswith("render "):
                _, stage, micros = line.split()
                samples.setdefault(stage, []).append(int(micros) / 1000)
            elif line.startswith("phases "):
                _, stage, layout, paint = line.split()
                phases.setdefault(stage, []).append((int(layout) / 1000, int(paint) / 1000))
            elif line.startswith("launch "):
                names = ("setup", "platform", "preferences and bounds", "native window")
                values = [int(value) / 1000 for value in line.split()[1:]]
                print("  ".join(f"{name} {ms:.3f} ms" for name, ms in zip(names, values)))
            elif "maximum resident set size" in line:
                print(f"Peak RSS {int(line.split()[0]) / 2**20:.1f} MiB")
        if "startup" in samples and not {"project", "settings-enter"} <= samples.keys():
            raise RuntimeError("Incomplete startup or animation measurement")
        if "intro" in samples and not {"mode-enter", "reading", "stream", "stream-work", "stream-latency"} <= samples.keys():
            raise RuntimeError("Incomplete transitions or streaming measurement")
        for stage, times in samples.items():
            if stage == "notes-open":
                print(f"notes open to paint {times[0]:.3f} ms")
                continue
            if stage == "mode-change":
                print(f"mode command to paint {times[0]:.3f} ms")
                continue
            if stage in ("startup", "project"):
                label = "first paint" if stage == "startup" else "first project paint"
                print(f"main to {label} {times[0]:.3f} ms")
                continue
            if stage not in TRANSITIONS and len(times) < 20:
                raise RuntimeError(f"Incomplete {stage} measurement ({len(times)} frames)")
            if stage in phases:
                rows = phases[stage]
                if len(rows) != len(times):
                    raise RuntimeError(f"Incomplete phase timings for {stage}")
                first_layout, first_paint = rows[0]
                layout, paint = zip(*(rows if stage in TRANSITIONS else rows[2:]))
                print(f"{stage}  first layout {first_layout:.3f} ms  paint {first_paint:.3f} ms"
                      f"  median layout {statistics.median(layout):.3f} ms  paint {statistics.median(paint):.3f} ms")
            if stage in TRANSITIONS:
                print(f"{stage}  {len(times)} frames  first {times[0]:.3f} ms  median {statistics.median(times):.3f} ms"
                      f"  total {sum(times):.3f} ms")
                continue
            if stage.startswith("stream") and len(times) != 24:
                raise RuntimeError(f"Expected 24 updates for {stage}, got {len(times)}")
            warm = times[2:]
            print(f"{stage}  {len(times)} frames  median {statistics.median(warm):.3f} ms"
                  f"  p95 {statistics.quantiles(warm, n=20)[18]:.3f} ms"
                  f"  total {sum(times):.3f} ms")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path, nargs="+")
    parser.add_argument("--language", choices=("zh-CN", "en", "ja", "ko"), default="zh-CN")
    args = parser.parse_args()
    for executable in args.binary:
        print(executable, args.language, flush=True)
        measure(executable, args.language)
