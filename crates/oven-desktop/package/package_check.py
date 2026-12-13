"""Exercise a development bundle in a temporary home on a disposable CI runner."""
import argparse
import json
import os
from pathlib import Path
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


def check_window(executable, home, project, upgrade=False):
    env = dict(os.environ, HOME=str(home), USERPROFILE=str(home))
    for name in ("OVEN_API_KEY", "OVEN_BASE_URL", "OVEN_MODEL"):
        env.pop(name, None)
    args = [executable, "--window-check", project]
    if upgrade:
        args.append("--check-upgrade")
    subprocess.run(args, cwd=project, env=env,
                   check=True, timeout=40)
    # A broken project must report failure even when the native event loop
    # terminates the process before returning to main.
    broken = project.parent / "broken"
    broken.mkdir(exist_ok=True)
    (broken / ".oven.toml").write_text("[broken", encoding="utf-8")
    failure = subprocess.run([executable, "--window-check", broken], cwd=broken,
                             env=env, timeout=40)
    if failure.returncode != 1:
        raise RuntimeError(f"Expected project load failure, got {failure.returncode}")
    index = home / ".oven" / "desktop-projects.json"
    paths = json.loads(index.read_text(encoding="utf-8"))
    if not paths or not Path(paths[0]).samefile(project):
        raise RuntimeError("Project was not persisted on exit")
    traces = list((project / ".oven" / "trace").glob("*.jsonl"))
    if not traces or not any(path.stat().st_size for path in traces):
        raise RuntimeError("Expected nonempty workspace trace")
    for trace in traces:
        for line in trace.read_text(encoding="utf-8").splitlines():
            json.loads(line)


def check_launch_services(bundle, root):
    # Launch Services does not propagate the app's exit status through open.
    # Require the completion marker emitted after the workers shut down.
    home = root / "启动 用户"
    project = root / "启动 项目"
    home.mkdir()
    project.mkdir()
    output = root / "launch.log"
    output.touch()
    subprocess.run([
        "/usr/bin/open", "-n", "-W", "--stdout", output,
        "--env", f"HOME={home}", "--env", f"USERPROFILE={home}",
        "--env", "PATH=/usr/bin:/bin:/usr/sbin:/sbin",
        bundle, "--args", "--window-check", project,
    ], check=True, timeout=45)
    if "mode update and conversation verified" not in output.read_text(encoding="utf-8"):
        raise RuntimeError("Launch Services did not complete the native window check")
    index = home / ".oven" / "desktop-projects.json"
    paths = json.loads(index.read_text(encoding="utf-8"))
    if not paths or not Path(paths[0]).samefile(project):
        raise RuntimeError("Launch Services did not reopen the requested project")


def check_package(release, root, windows_install, binary_only=False):
    project = root / "示例 项目"
    project.mkdir()
    home = root / "test home"
    settings = home / ".oven"
    settings.mkdir(parents=True)
    language = settings / "desktop-language"
    language.write_text("zh-CN", encoding="utf-8")
    note = project / ".oven" / "memory" / "upgrade.md"
    note.parent.mkdir(parents=True)
    note.write_text("---\nkind: fact\ndescription: 项目约定\nsource: fixture\n---\n\n保留项目知识\n", encoding="utf-8")
    session, original = seed_session(settings, project)
    if binary_only:
        suffix = ".exe" if sys.platform == "win32" else ""
        check_window(release / ("oven-desktop" + suffix), home, project, upgrade=True)
    elif sys.platform == "darwin":
        subprocess.run(["ditto", "-x", "-k", release / "Oven-macOS.zip", root],
                       check=True, timeout=60)
        bundle = root / "Oven.app"
        subprocess.run(["codesign", "--verify", "--strict", bundle], check=True)
        check_launch_services(bundle, root)
        check_window(bundle / "Contents" / "MacOS" / "Oven", home, project, upgrade=True)
    elif sys.platform == "win32" and windows_install:
        # Inno also registers an uninstaller for the current Windows user.
        # Exercise it only on disposable hosted runners.
        if os.environ.get("RUNNER_ENVIRONMENT") != "github-hosted":
            raise RuntimeError("Windows install test requires a disposable GitHub runner")
        dest = root / "Oven install"
        installer = release / "Oven-Windows-x64.exe"
        flags = ["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"]
        exe = dest / "Oven.exe"
        for attempt in range(2):
            subprocess.run([installer, *flags, "/NOICONS", f"/DIR={dest}"],
                           check=True, timeout=120)
            check_window(exe, home, project, upgrade=attempt == 1)
        uninstaller, = dest.glob("unins*.exe")
        subprocess.run([uninstaller, *flags], check=True, timeout=120)
        if exe.exists():
            raise RuntimeError("Uninstaller left the executable in place")
    else:
        raise RuntimeError("Use macOS or --windows-install on a hosted Windows runner")
    if session.read_bytes() != original:
        raise RuntimeError("Existing session changed during package checks")
    if language.read_text(encoding="utf-8") != "zh-CN":
        raise RuntimeError("Desktop preference changed")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("release", type=Path)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--windows-install", action="store_true")
    mode.add_argument("--binary-only", action="store_true")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="oven-package-") as tmp:
        check_package(args.release.resolve(), Path(tmp), args.windows_install, args.binary_only)
