"""Exercise the CLI plugin fixture in a temporary home."""
import argparse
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


REVIEW_NOTE = "Check correctness and test coverage. Cite file and line numbers."


def review_fixture(project):
    path = project / ".oven" / "plugins" / "review.js"
    path.parent.mkdir(parents=True)
    source = Path(__file__).resolve().parents[3] / "examples/plugins/review.js"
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
        env.pop("OVEN_NO_PLUGINS", None)
        env.pop("OVEN_SESSION", None)

        def query(text):
            return subprocess.check_output([executable, "-Q", text], cwd=project, env=env,
                                           timeout=30, encoding="utf-8").strip()

        if REVIEW_NOTE not in query("/plugins inspect review") or "Last 7 days" not in query("/usage week"):
            raise RuntimeError("Local commands should work before provider setup")
        config = home / ".oven/config.toml"
        config.write_text(
            'active = "fixture"\n[providers.fixture]\nmodel = "second"\napi_key = "corrected"\n'
            f'base_url = "http://127.0.0.1:{server.server_port}/v1"\n'
            '[providers.fixture.models.second]\nmax_output_tokens = 8192\n', encoding="utf-8")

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
            plugin.write_bytes(original + b"\n// edited\n")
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
            module = package / "js/count.js"
            original = module.read_bytes()
            module.write_bytes(original + b"\n// changed dependency\n")
            if "review [disabled]" not in query("/plugins"):
                raise RuntimeError("Changed QuickJS module was trusted without review")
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


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("release", type=Path)
    parser.add_argument("--cli-only", action="store_true", required=True)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="oven-package-") as tmp:
        binary = "oven.exe" if sys.platform == "win32" else "oven"
        check_cli(args.release.resolve() / binary, Path(tmp))
