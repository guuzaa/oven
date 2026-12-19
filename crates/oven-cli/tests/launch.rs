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
        &["tui"],
        &["tui", "-C", "."],
        &["--tui", "-c"],
        &["--session", "saved"],
        &["--amnesia"],
    ] {
        expect(
            oven(home.path()).args(args).output().unwrap(),
            2,
            "requires a terminal",
        );
    }
    let query = oven(home.path())
        .args(["-C", ".", "-Q", "/usage week"])
        .output()
        .unwrap();
    assert!(query.status.success(), "{query:?}");
    assert!(String::from_utf8_lossy(&query.stdout).contains("Last 7 days"));
}

#[test]
fn explicit_launch_errors_do_not_silently_change_modes() {
    let home = TempDir::new("oven").unwrap();
    for args in [&["desktop"][..], &["--desktop", "-C", "."]] {
        expect(
            oven(home.path()).args(args).output().unwrap(),
            1,
            "missing-desktop",
        );
    }
    for args in [
        &["-Q", "text", "desktop"][..],
        &["--amnesia", "desktop"],
        &["desktop", "-w"],
        &["desktop", "--wait"],
        &["tui", "--desktop"],
        &["-c", "tui", "-s", "saved"],
        &["desktop", "-C", "missing-project"],
        &["tui", "-C", "missing-project"],
    ] {
        expect(oven(home.path()).args(args).output().unwrap(), 2, "error:");
    }
}

#[cfg(unix)]
#[test]
fn desktop_reports_spawn_success_independently_of_the_child_exit_status() {
    let home = TempDir::new("oven").unwrap();
    let output = oven(home.path())
        .env("OVEN_DESKTOP", "/usr/bin/false")
        .arg("desktop")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
}

#[cfg(target_os = "linux")]
#[test]
fn linux_without_a_display_uses_the_terminal_even_with_desktop_installed() {
    let home = TempDir::new("oven").unwrap();
    let mut cmd = oven(home.path());
    cmd.env_remove("DISPLAY").env("WAYLAND_DISPLAY", "");
    expect(cmd.output().unwrap(), 2, "requires a terminal");
    let mut desktop = oven(home.path());
    desktop.env_remove("DISPLAY").env_remove("WAYLAND_DISPLAY");
    expect(
        desktop.arg("desktop").output().unwrap(),
        1,
        "graphical session",
    );
}
