"""Select Rust jobs for the checked-out PR merge commit."""

import json
import os
import re
import subprocess
import sys

WINDOWS = "windows-latest"
MAC = "macos-latest"
CLI = ["ubuntu-latest", WINDOWS, "windows-11-arm", MAC]
DESKTOP = ["ubuntu-24.04", WINDOWS, MAC]
FULL = {"cli": CLI, "desktop": DESKTOP, "bench": True}
LAYOUT = (
    "crates/desktop/ui/",
    "crates/desktop/app/src/ui/",
    "crates/desktop/app/src/desktop/view/",
    "crates/desktop/app/src/desktop/gpui_tests",
    "crates/desktop/app/tests/scenarios/",
)


def platforms(runners, windows, mac):
    return [
        runner
        for runner in runners
        if runner.startswith("ubuntu")
        or (runner.startswith("windows") and windows)
        or (runner == MAC and mac)
    ]


def plan(paths, patch=""):
    cli = desktop = bench = layout = False
    # Exclude Rust slice.windows(n) calls.
    windows = bool(
        re.search(
            r"\b(windows(?!\()|windows_sys|win32|webview2_com|msvc)\b",
            patch,
            re.IGNORECASE,
        )
    )
    mac = bool(
        re.search(
            r'\b(macos|darwin|objc2\w*|WKWebView|target_vendor\s*=\s*"apple")',
            patch,
            re.IGNORECASE,
        )
    )
    for path in paths:
        if path.startswith(("docs/", "web/", "scripts/")) or (
            "/" not in path and path.endswith(".md")
        ):
            continue
        if path.split("/")[-1] in ("Cargo.toml", "Cargo.lock", "build.rs"):
            return FULL
        if path.startswith(
            ("crates/oven-cli/", "crates/oven-tui/", "examples/js-tests/")
        ):
            cli = True
        elif path == "crates/desktop/app/package/package_check.py":
            cli = desktop = True
        elif path.startswith("crates/desktop/"):
            desktop = True
            layout |= path.startswith(LAYOUT)
            bench |= path.startswith("crates/desktop/app/benches/")
        elif path.startswith(("crates/oven-", "runtime/", "examples/")):
            cli = desktop = True
        else:
            # Includes toolchain, CI, Cargo configuration and unfamiliar paths.
            return FULL
        name = path.lower()
        windows |= "windows" in name or name.endswith((".ps1", ".rc", ".iss", ".ico"))
        mac |= "macos" in name or name.endswith((".plist", ".swift", ".icns"))

    return {
        "cli": platforms(CLI, windows, mac) if cli else [],
        "desktop": platforms(DESKTOP, windows or layout, mac) if desktop else [],
        "bench": bench,
    }


def select(base):
    if not base:
        return FULL
    # Report both sides of moves. NUL delimiters preserve unusual filenames.
    diff = [
        "git",
        "diff",
        "--no-renames",
        "--no-ext-diff",
        "--no-textconv",
        base,
        "HEAD",
    ]
    try:
        names = subprocess.check_output([*diff, "--name-only", "-z"])
        patch = subprocess.check_output([*diff, "-U0", "--", "*.rs"])
    except subprocess.CalledProcessError:
        print("Cannot compare PR base. Running the full matrix.", file=sys.stderr)
        return FULL
    changes = b"\n".join(
        line for line in patch.splitlines() if line.startswith((b"+", b"-"))
    )
    return plan(os.fsdecode(names).split("\0")[:-1], changes.decode(errors="replace"))


if __name__ == "__main__":
    for key, value in select(os.getenv("BASE_SHA")).items():
        print(f"{key}={json.dumps(value, separators=(',', ':'))}")
