"""Measure the real CLI on a disposable Actions checkout. Restore all inputs."""
import os
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
CLI = ROOT / "crates/oven-cli"
MANIFEST = CLI / "Cargo.toml"
MAIN = CLI / "src/main.rs"
LOCK = ROOT / "Cargo.lock"
EXE = ROOT / "target/release" / ("oven.exe" if os.name == "nt" else "oven")
PROBE = """
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--mxc-size-probe")) {
        let dir = std::env::current_dir().unwrap();
        let command = if cfg!(windows) { "cmd.exe /d /c echo ok" } else { "printf ok" };
        let req = adapter::request(&dir, command);
        let mut child = mxc_sdk::v1::spawn(req, Default::default()).unwrap();
        if std::env::args_os().nth(2).is_some() { child.kill().unwrap(); }
        let result = child.wait_with_output().unwrap();
        println!("{:?} {:?} {:?}", result.outcome, result.stdout, result.stderr);
        return ExitCode::SUCCESS;
    }
"""


def build(*args):
    subprocess.run(["cargo", "build", "--release", "-p", "oven-cli", "--bin", "oven", *args],
                   check=True, cwd=ROOT)
    return EXE.stat().st_size


def measure():
    original = {p: p.read_bytes() for p in [MANIFEST, MAIN, LOCK]}
    marker = "fn main() -> ExitCode {"
    source = MAIN.read_text()
    assert source.count(marker) == 1
    baseline = build("--locked")
    print(f"baseline={baseline}", flush=True)
    try:
        with MANIFEST.open("a") as f:
            f.write('\n[dependencies.mxc-sdk]\nversion = "=1.3.0"\n')
        adapter = Path(__file__).with_name("src").joinpath("adapter.rs").read_text()
        MAIN.write_text("mod adapter {\n" + adapter + "}\n" + source.replace(marker, marker + PROBE))
        linked = build()
    finally:
        for path, contents in original.items():
            path.write_bytes(contents)
    delta = linked - baseline
    line = (f"CLI size in bytes: baseline={baseline}, MXC={linked}, delta={delta} "
            f"({delta / 2**20:.3f} MiB, {delta / baseline:.2%})")
    print(line)
    if "GITHUB_STEP_SUMMARY" in os.environ:
        with open(os.environ["GITHUB_STEP_SUMMARY"], "a") as f:
            print(line, file=f)


if __name__ == "__main__":
    measure()
