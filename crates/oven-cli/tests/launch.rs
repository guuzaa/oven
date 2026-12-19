use std::path::Path;
use std::process::{Command, Output};
use tempdir::TempDir;

const CLI: &str = env!("CARGO_BIN_EXE_oven");

fn oven(home: &Path) -> Command {
    let mut cmd = Command::new(CLI);
    cmd.current_dir(home)
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env_remove("OVEN_SESSION")
        .env_remove("GPUI_HEADLESS")
        .env("DISPLAY", ":99")
        .env("OVEN_DESKTOP", home.join("missing-desktop"));
    cmd
}

fn expect(output: Output, status: i32, error: &str) {
    assert_eq!(output.status.code(), Some(status), "{output:?}");
    assert!(
        String::from_utf8_lossy(&output.stderr).contains(error),
        "{output:?}"
    );
}

#[test]
fn terminal_modes_do_not_attempt_desktop_discovery() {
    let home = TempDir::new("oven").unwrap();
    for args in [
        &[][..],
        &["-C", "."],
        &["tui", "."],
        &["--tui", "-c"],
        &["--session", "saved", "."],
        &["--amnesia", "."],
    ] {
        expect(
            oven(home.path()).args(args).output().unwrap(),
            2,
            "requires a terminal",
        );
    }
    let query = oven(home.path())
        .args([".", "-Q", "/usage week"])
        .output()
        .unwrap();
    assert!(query.status.success(), "{query:?}");
    assert!(String::from_utf8_lossy(&query.stdout).contains("Last 7 days"));
}

#[test]
fn explicit_launch_errors_do_not_silently_change_modes() {
    let home = TempDir::new("oven").unwrap();
    for args in [&["."][..], &["desktop"], &["--desktop", "."]] {
        expect(
            oven(home.path()).args(args).output().unwrap(),
            1,
            "missing-desktop",
        );
    }
    for args in [
        &["-Q", "text", "desktop"][..],
        &["--amnesia", "desktop"],
        &["tui", "--desktop"],
        &["-c", "tui", "-s", "saved"],
        &["desktop", "missing-project"],
        &["tui", "missing-project"],
    ] {
        expect(oven(home.path()).args(args).output().unwrap(), 2, "error:");
    }
}

#[cfg(unix)]
#[test]
fn desktop_receives_one_absolute_directory_and_wait_observes_failure() {
    let home = TempDir::new("oven").unwrap();
    let project = "项目 with space";
    std::fs::create_dir(home.path().join(project)).unwrap();
    let output = oven(home.path())
        .env("OVEN_DESKTOP", "/bin/echo")
        .args(["-C", ".", "desktop", "--wait", project])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let received = String::from_utf8(output.stdout).unwrap();
    assert_eq!(
        Path::new(received.trim_end()),
        home.path().canonicalize().unwrap().join(project)
    );
    let failed = oven(home.path())
        .env("OVEN_DESKTOP", "/usr/bin/false")
        .args(["--desktop", "-w", "."])
        .output()
        .unwrap();
    assert_eq!(failed.status.code(), Some(1));
}

#[cfg(target_os = "linux")]
#[test]
fn linux_without_a_display_uses_the_terminal_even_with_desktop_installed() {
    let home = TempDir::new("oven").unwrap();
    let mut cmd = oven(home.path());
    cmd.env_remove("DISPLAY").env("WAYLAND_DISPLAY", "");
    expect(cmd.output().unwrap(), 2, "requires a terminal");
    expect(cmd.arg(".").output().unwrap(), 2, "requires a terminal");
    let mut desktop = oven(home.path());
    desktop.env_remove("DISPLAY").env_remove("WAYLAND_DISPLAY");
    expect(
        desktop.arg("desktop").output().unwrap(),
        1,
        "graphical session",
    );
}
