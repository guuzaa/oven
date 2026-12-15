"""Exercise a development bundle in a temporary home on a disposable CI runner."""
import argparse
import hashlib
import json
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import threading
import time
import os
from pathlib import Path
import shutil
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


REVIEW_NOTE = "Check correctness and test coverage. Cite file and line numbers."


def review_fixture(project):
    path = project / ".oven" / "plugins" / "review.lua"
    path.parent.mkdir(parents=True)
    source = Path(__file__).resolve().parents[3] / "examples/plugins/review.lua"
    path.write_bytes(source.read_bytes())
    return path


def check_cli(executable, home):
    project = home / "命令 插件"
    plugin = review_fixture(project)
    with ThreadingHTTPServer(("127.0.0.1", 0), Model) as server:
        server.turns = 0
        env = dict(os.environ, HOME=str(home), USERPROFILE=str(home),
                   NO_PROXY="127.0.0.1", no_proxy="127.0.0.1")
        (home / ".oven").mkdir()
        (home / ".oven/config.toml").write_text(
            'active = "fixture"\n[providers.fixture]\nmodel = "second"\napi_key = "corrected"\n'
            f'base_url = "http://127.0.0.1:{server.server_port}/v1"\n'
            '[providers.fixture.models.second]\nmax_output_tokens = 8192\n', encoding="utf-8")
        env.pop("OVEN_NO_PLUGINS", None)
        env.pop("OVEN_SESSION", None)

        def query(text):
            return subprocess.check_output([executable, "-Q", text], cwd=project, env=env,
                                           timeout=30, encoding="utf-8").strip()

        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            review = query("/plugins inspect review")
            approval = review.splitlines()[-1]
            if REVIEW_NOTE not in review or not approval.startswith("/plugins enable review "):
                raise RuntimeError("Missing plugin review")
            if "review [enabled]" not in query(approval):
                raise RuntimeError("Failed to enable review")
            skipped = subprocess.run([executable, "-Q", "/plugins"], cwd=project,
                                     env=dict(env, OVEN_NO_PLUGINS="1"),
                                     capture_output=True, encoding="utf-8", timeout=30)
            if not skipped.returncode or "plugins disabled" not in skipped.stderr:
                raise RuntimeError("The safe startup switch did not skip plugins")
            if "流式回复" not in query("/review 首次对话测试") or server.turns != 1:
                raise RuntimeError("Review did not run exactly once")
            changed = home / "other project"
            review_fixture(changed)
            other = subprocess.check_output([executable, "-Q", "/plugins"], cwd=changed,
                                            env=env, timeout=30, encoding="utf-8")
            if "review [disabled]" not in other:
                raise RuntimeError("Approval escaped the reviewed project")
            original = plugin.read_bytes()
            plugin.write_bytes(original + b"\n-- edited\n")
            if "review [disabled]" not in query("/plugins"):
                raise RuntimeError("Changed plugin was started without approval")
            plugin.write_bytes(original)
            if "review [disabled]" not in query("/plugins disable review"):
                raise RuntimeError("Failed to disable review")
            if "review [disabled]" not in query("/plugins"):
                raise RuntimeError("Review unexpectedly reactivated")

            plugin.unlink()
            package = plugin.with_suffix("")
            shutil.copytree(Path(__file__).resolve().parents[3] / "examples/plugins/review", package)
            inspection = query("/plugins inspect review")
            action = inspection.splitlines()[-1]
            if not action.startswith("/plugins enable review ") or action == approval:
                raise RuntimeError("Directory package needs a separate approval")
            active = query(action)
            if not all(s in active for s in ("review [enabled]", "Tools: count_characters",
                                             "Hooks: session_start")):
                raise RuntimeError("Directory package registrations are incomplete")
            module = package / "lua/count.lua"
            original = module.read_bytes()
            module.write_bytes(original + b"\n-- changed dependency\n")
            if "review [disabled]" not in query("/plugins"):
                raise RuntimeError("Changed Lua module was trusted without review")
            module.write_bytes(original)
            if "review [disabled]" not in query("/plugins disable review") or server.turns != 1:
                raise RuntimeError("Package management failed or contacted the model")
        finally:
            server.shutdown()
            thread.join()


class Model(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        if self.path != "/v1/models":
            return self.send_error(404)
        if self.headers.get("Authorization") != "Bearer corrected":
            self.server.rejected += 1
            return self.send_error(401)
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.end_headers()
        self.wfile.write(b'{"data":[{"id":"first"},{"id":"second"}]}')

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        # Per-turn instructions follow the user message as a system suffix.
        messages = body["messages"]
        users = [m for m in messages if m["role"] == "user"]
        if (self.path != "/v1/chat/completions" or body.get("model") != "second"
                or not body.get("stream") or self.headers.get("Authorization") != "Bearer corrected"
                or str(messages).count("首次对话测试") != 1
                or "/review 首次对话测试" in str(messages)
                or len(users) != 1 or "首次对话测试" not in str(users[0]["content"])
                or str(messages).count(REVIEW_NOTE) != 1
                or messages[-1]["role"] != "system"
                or REVIEW_NOTE not in str(messages[-1]["content"])):
            return self.send_error(400)
        self.server.turns += 1
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        for part in ("流式", "回复", ""):
            choice = dict(index=0, delta={"content": part}, finish_reason=None if part else "stop")
            chunk = json.dumps(dict(id="reply", model="second", choices=[choice]))
            self.wfile.write(f"data: {chunk}\n\n".encode())
            if part == "流式":
                time.sleep(0.8)
        self.wfile.write(b"data: [DONE]\n\n")


def check_first_chat(executable, env):
    with tempfile.TemporaryDirectory(prefix="oven-chat-") as folder:
        home = Path(folder)
        (home / ".package-test").touch()
        project = home / "首次 对话"
        project.mkdir()
        # Preapprove only the captured example in this disposable home.
        plugin = review_fixture(project)
        origin = str(plugin.resolve())
        if sys.platform == "win32":
            origin = "\\\\?\\" + origin
        digest = hashlib.sha256(origin.encode() + b"\0" + plugin.read_bytes()).hexdigest()
        grants = home / ".oven" / "plugin-grants"
        grants.mkdir(parents=True)
        (grants / digest).write_text("approved\n", encoding="utf-8")
        with ThreadingHTTPServer(("127.0.0.1", 0), Model) as server:
            server.rejected = server.turns = 0
            thread = threading.Thread(target=server.serve_forever, daemon=True)
            thread.start()
            try:
                isolated = dict(env, HOME=folder, USERPROFILE=folder, NO_PROXY="127.0.0.1",
                                no_proxy="127.0.0.1", OVEN_TEST_PORT=str(server.server_port))
                isolated.pop("OVEN_NO_PLUGINS", None)
                subprocess.run([executable, "--window-check", project, "--first-chat"],
                               env=isolated, cwd=project, check=True, timeout=40)
            finally:
                server.shutdown()
                thread.join()
            if (server.rejected, server.turns) != (1, 1):
                raise RuntimeError("Expected one rejected configuration and one message")
        sessions = list((home / ".oven" / "sessions").glob("*.jsonl"))
        records = [f.read_text(encoding="utf-8") for f in sessions]
        if any(REVIEW_NOTE in data or "/review 首次对话测试" in data for data in records):
            raise RuntimeError("Temporary plugin instructions leaked into history")
        if not any("流式回复" in data and "首次对话测试" in data for data in records):
            raise RuntimeError("First reply was not saved")


def check_window(executable, home, project, upgrade=False):
    env = dict(os.environ, HOME=str(home), USERPROFILE=str(home))
    for name in ("OVEN_API_KEY", "OVEN_BASE_URL", "OVEN_MODEL"):
        env.pop(name, None)
    if upgrade:
        check_first_chat(executable, env)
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
    mode.add_argument("--cli-only", action="store_true")
    mode.add_argument("--binary-only", action="store_true")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="oven-package-") as tmp:
        if args.cli_only:
            binary = "oven.exe" if sys.platform == "win32" else "oven"
            check_cli(args.release.resolve() / binary, Path(tmp))
        else:
            check_package(args.release.resolve(), Path(tmp), args.windows_install, args.binary_only)
