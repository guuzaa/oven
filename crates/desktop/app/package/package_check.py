"""Exercise the CLI plugin fixture in a temporary home."""
import argparse
import json
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import threading
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile


PLUGINS = Path(__file__).resolve().parents[4] / "examples/plugins"
REVIEW_NOTE = "Check correctness and test coverage. Cite file and line numbers."


def review_fixture(project):
    path = project / ".oven" / "plugins" / "review.js"
    path.parent.mkdir(parents=True)
    source = PLUGINS / "review.js"
    path.write_bytes(source.read_bytes())
    return path


def check_cli(executable, home):
    project = home / "命令 插件"
    plugin = review_fixture(project)
    with ThreadingHTTPServer(("127.0.0.1", 0), Model) as server:
        server.turns = 0
        env = dict(os.environ, HOME=str(home), USERPROFILE=str(home),
                   NO_PROXY="127.0.0.1", no_proxy="127.0.0.1")
        (home / ".oven").mkdir(mode=0o700)
        env.pop("OVEN_NO_PLUGINS", None)
        env.pop("OVEN_SESSION", None)

        def query(text):
            return subprocess.check_output([executable, "-Q", text], cwd=project, env=env,
                                           timeout=30, encoding="utf-8").strip()

        if "Workspace" not in query("/permissions"):
            raise RuntimeError("Missing default Workspace protection")
        config = home / ".oven/config.toml"
        config.write_text(
            'active = "fixture"\n[providers.fixture]\nmodel = "second"\napi_key = "corrected"\n'
            f'base_url = "http://127.0.0.1:{server.server_port}/v1"\n'
            '[providers.fixture.models.second]\nmax_output_tokens = 8192\n', encoding="utf-8")

        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            def refused(command):
                result = subprocess.run([executable, "-Q", command], cwd=project, env=env,
                                        capture_output=True, encoding="utf-8", timeout=30)
                if not result.returncode or "headless" not in result.stderr:
                    raise RuntimeError(f"Unexpected headless result for {command}: {result}")

            for command in ("/plugins inspect review", "/usage week", "/permissions full-access"):
                refused(command)
            plugin.unlink()
            shutil.copytree(PLUGINS / "review", plugin.with_suffix(""))
            refused("/plugins reload")
            if "流式回复" not in query("首次对话测试") or server.turns != 1:
                raise RuntimeError("Expected one ordinary request with no plugin instructions")
        finally:
            server.shutdown()
            thread.join()


class Model(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        # A project plugin and its old grant cannot inject a system suffix.
        messages = body["messages"]
        users = [m for m in messages if m["role"] == "user"]
        if (self.path != "/v1/chat/completions" or body.get("model") != "second"
                or not body.get("stream") or self.headers.get("Authorization") != "Bearer corrected"
                or str(messages).count("首次对话测试") != 1
                or "/review 首次对话测试" in str(messages)
                or len(users) != 1 or "首次对话测试" not in str(users[0]["content"])
                or REVIEW_NOTE in str(messages)):
            return self.send_error(400)
        self.server.turns += 1
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        for part in ("流式", "回复", ""):
            choice = dict(index=0, delta={"content": part}, finish_reason=None if part else "stop")
            chunk = json.dumps(dict(id="reply", model="second", choices=[choice]))
            self.wfile.write(f"data: {chunk}\n\n".encode())
        self.wfile.write(b"data: [DONE]\n\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("release", type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="oven-package-") as tmp:
        binary = "oven.exe" if sys.platform == "win32" else "oven"
        check_cli(args.release.resolve() / binary, Path(tmp))
