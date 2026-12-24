import subprocess
import tempfile
import unittest
from contextlib import chdir
from pathlib import Path

from plan import CLI, DESKTOP, FULL, MAC, plan, select


class PlanTest(unittest.TestCase):
    def test_master_and_manual(self):
        self.assertEqual(select(""), FULL)

    def test_build_inputs_and_unknown_paths(self):
        for path in (
            "Cargo.toml",
            "Cargo.lock",
            "crates/desktop/app/build.rs",
            "crates/oven-cli/Cargo.toml",
            "rust-toolchain.toml",
            ".cargo/config.toml",
            ".github/workflows/ci.yml",
            ".github/ci/plan.py",
            "new/path",
        ):
            with self.subTest(path=path):
                self.assertEqual(plan([path]), FULL)

    def test_docs_only(self):
        self.assertEqual(
            plan(["docs/ci.md", "README.md", "web/src/index.ts"]),
            {"cli": [], "desktop": [], "bench": False},
        )

    def test_cli_only(self):
        for path in (
            "crates/oven-cli/src/main.rs",
            "crates/oven-tui/src/lib.rs",
            "examples/js-tests/commands.json",
        ):
            self.assertEqual(
                plan([path]), {"cli": CLI[:1], "desktop": [], "bench": False}
            )

    def test_editor(self):
        self.assertEqual(
            plan(["crates/desktop/editor/src/block.rs"], "buf.windows(2)"),
            {"cli": [], "desktop": DESKTOP[:1], "bench": False},
        )

    def test_shared_runtime(self):
        for path in (
            "runtime/prompts/core.md",
            "examples/plugins/review.js",
            "crates/oven-llm/src/lib.rs",
            "crates/desktop/app/package/package_check.py",
        ):
            self.assertEqual(
                plan([path]), {"cli": CLI[:1], "desktop": DESKTOP[:1], "bench": False}
            )

    def test_windows_layout_regression(self):
        for path in (
            "app/src/desktop/gpui_tests/questions.rs",
            "app/src/desktop/view/sidebar.rs",
            "app/src/ui/input.rs",
            "ui/src/lib.rs",
            "app/tests/scenarios/first_session.rs",
        ):
            self.assertEqual(
                plan(["crates/desktop/" + path]),
                {"cli": [], "desktop": DESKTOP[:2], "bench": False},
            )

    def test_platforms(self):
        self.assertEqual(
            plan(["crates/desktop/app/package/macos.sh"])["desktop"],
            ["ubuntu-24.04", "macos-latest"],
        )
        self.assertEqual(
            plan(["crates/desktop/app/package/windows.ps1"])["desktop"], DESKTOP[:2]
        )
        apple = '#[cfg(target_vendor = "apple")]'
        self.assertIn(MAC, plan(["crates/desktop/app/src/launch.rs"], apple)["desktop"])
        both = '-#[cfg(windows)]\n+#[cfg(target_os = "macos")]'
        self.assertEqual(
            plan(["crates/oven-host/src/lib.rs"], both),
            {"cli": CLI, "desktop": DESKTOP, "bench": False},
        )

    def test_benchmark_and_cli_in_same_pr(self):
        paths = ["crates/desktop/app/benches/render.rs", "crates/oven-cli/src/main.rs"]
        self.assertEqual(
            plan(paths), {"cli": CLI[:1], "desktop": DESKTOP[:1], "bench": True}
        )

    def test_git_diff(self):
        with tempfile.TemporaryDirectory() as repo, chdir(repo):

            def git(*args):
                subprocess.run(
                    [
                        "git",
                        "-c",
                        "user.name=CI",
                        "-c",
                        "user.email=ci@example.org",
                        "-c",
                        "commit.gpgSign=false",
                        *args,
                    ],
                    check=True,
                )

            git("init", "-q")
            src = Path("crates/oven-cli/src/old name.rs")
            src.parent.mkdir(parents=True)
            src.write_text('#[cfg(target_os = "macos")]\nfn example() {}\n')
            git("add", ".")
            git("commit", "-qm", "base")
            src.write_text('#[cfg(target_os = "macos")]\nfn updated() {}\n')
            git("commit", "-qam", "unmodified platform marker")
            self.assertEqual(select("HEAD^")["cli"], CLI[:1])

            dest = Path("crates/desktop/editor/src/line\nbreak.rs")
            dest.parent.mkdir(parents=True)
            src.rename(dest)
            git("add", "-A")
            git("commit", "-qm", "move between components")
            result = select("HEAD^")
            self.assertEqual(result["cli"], ["ubuntu-latest", MAC])
            self.assertEqual(result["desktop"], ["ubuntu-24.04", MAC])
